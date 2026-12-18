# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The worker golf-live starts: reads one JSON request per line and writes progress lines and one
reply per request.

    python -m golf_live_worker --traceback FILE

Nothing a script or native code reads or prints reaches the protocol: the protocol uses copies of
the standard input and output made at start, file descriptor 0 is then /dev/null and 1 is the
standard error.
"""

import argparse
import faulthandler
import json
import os
import re
import sys
import threading
from pathlib import Path

PHASES = ("prepare", "script", "validate", "measure", "mesh", "step", "render", "export", "compare")


def read_build_id(package):
    """The id in `build-id` of the distribution whose `python/golf_live_worker` folder is `package`.
    None when `package` is not in a `python` folder, or the file is missing or holds no id."""
    python = package.parent
    if python.name != "python":
        return None
    try:
        data = (python.parent / "build-id").read_bytes()
    except OSError:
        return None
    match = re.fullmatch(rb"([0-9a-f]{32})\s*", data)
    return match[1].decode() if match else None


def loaded_build_id(package, load):
    """The build id of what `load` imports: `load` imports golf_py and the worker's modules, and
    gives golf_py's file. None unless golf_py's file is in the `python` folder beside `package`,
    and `build-id` gives the same id before and after the import."""
    before = read_build_id(package)
    extension = Path(load()).resolve()
    if read_build_id(package) != before:
        return None
    if extension.parent != package.parent or not extension.name.startswith("golf_py."):
        return None
    return before


def load_modules():
    """Imports golf_py and the worker's modules; gives golf_py's file. Sets the build golf_py
    makes parts in from GOLF_PART_BUILD before anything can make a part."""
    import golf_py

    from golf_live_worker.part_build import install_part_build

    install_part_build()
    from golf_live_worker import artifact, golf_errors  # noqa: F401 - import before checking the build ID again

    return golf_py.__file__


class Worker:
    def __init__(self, reader, writer, traceback_file, renderer, build):
        import golf_py

        self.golf = golf_py
        self.project_root = Path.cwd().resolve(strict=True)
        self.reader = reader
        self.writer = writer
        self.traceback_file = traceback_file
        self.renderer = renderer
        self.build = build
        self.limits = {}
        self.id = None
        # Whether to stop after this reply, so the server starts a new worker.
        self.restart = False

    def send(self, message):
        try:
            text = json.dumps({"id": self.id, **message}, allow_nan=False)
        except ValueError:
            # A number JSON cannot hold, such as a parameter of 1e999.
            reply = self.error("script", "the reply holds a number that is not finite, such as a parameter of 1e999")
            text = json.dumps({"id": self.id, **reply})
        self.writer.write(text.encode() + b"\n")
        self.writer.flush()

    def progress(self, phase):
        """Starts a phase: a progress line, and the timer that writes the traceback when the
        phase's limit passes."""
        limit = self.limits.get(phase)
        if limit:
            faulthandler.dump_traceback_later(limit, file=self.traceback_file)
        self.send({"progress": phase})
        # Only the end-to-end tests set this directory. The file is created just before the
        # request to hold a specific phase after progress, without relying on meshing speed.
        stall_dir = os.environ.get("GOLF_LIVE_TEST_PHASE_STALL_DIR")
        if stall_dir and (Path(stall_dir) / phase).exists():
            faulthandler.dump_traceback(file=self.traceback_file)
            threading.Event().wait(600)

    def error(self, kind, message, **extra):
        return {"error": {"kind": kind, "message": message, **extra}}

    def write_outputs(self, reply, folder):
        """Writes the reply's files into `folder`, and adds their paths to its `ok` as `paths`, by
        the names the reply gives them."""
        value = json.loads(reply.json())
        outputs = reply.outputs()
        if "ok" in value and outputs:
            files = {}
            for output in outputs:
                name = output.name()
                path = Path(folder) / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(output.bytes())
                files[name] = str(path)
            value["ok"]["paths"] = files
        return value

    def handle(self, method, params):
        if method == "configure":
            self.limits = {k: v for k, v in params.get("limits", {}).items() if k in PHASES}
            limit = params.get("memory_limit")
            if limit and sys.platform == "linux":
                import resource

                # Stops the worker if the server cannot poll in time: twice the limit, as the data
                # limit counts every private writable mapping, thread stacks and allocator pools
                # included.
                _, hard = resource.getrlimit(resource.RLIMIT_DATA)
                soft = 2 * limit if hard == resource.RLIM_INFINITY else min(2 * limit, hard)
                try:
                    resource.setrlimit(resource.RLIMIT_DATA, (soft, hard))
                except (ValueError, OSError):
                    pass
            return {"ok": {"renderer": json.loads(self.renderer.describe()), "build": self.build}}
        if method == "render_model":
            from golf_live_worker.artifact import read_geometry_frame

            frame, fingerprint = read_geometry_frame(Path(params["model"]))
            if params["render"].get("selection_fingerprint", fingerprint) != fingerprint:
                return self.error(
                    "bad_request", "The saved model changed after its selections were read. Run golf render again."
                )
            session = self.golf._session_from_snapshot(frame, int(fingerprint[:8], 16))
            render = dict(params["render"], version=int(fingerprint[:8], 16))
            reply = session.handle(json.dumps({"method": "render", "params": render}), self.renderer, self.progress)
            value = self.write_outputs(reply, render["folder"])
            if "ok" in value:
                value["ok"]["model_fingerprint"] = fingerprint
            return value
        if method == "render_still":
            from golf_live_worker.artifact import read_geometry_frame

            source = Path(params["source"])
            if params["overlay"]:
                assembly = self.golf.import_transfer(source.read_bytes()).assembly
                frame = self.golf._pickle_assembly([(assembly, None)], [])
            else:
                frame, fingerprint = read_geometry_frame(source)
                if fingerprint != params["fingerprint"]:
                    return self.error("bad_request", "saved model fingerprint changed during still rendering")
            session = self.golf._session_from_snapshot(frame, int(params["fingerprint"][:8], 16))
            image = Path(params["image"])
            image.parent.mkdir(parents=True, exist_ok=True)
            request = {
                "method": "render",
                "params": {"folder": str(image.parent), "views": ["iso"], "size": [800, 600]},
            }
            reply = session.handle(json.dumps(request), self.golf.Renderer.cpu(), self.progress)
            result = self.write_outputs(reply, str(image.parent))
            if "ok" not in result:
                return result
            paths = list(result["ok"].get("paths", {}).values())
            if len(paths) != 1:
                return self.error("io", "still render did not return one image")
            Path(paths[0]).replace(image)
            return {"ok": {"image": str(image)}}
        if method == "compare_assemblies":
            self.progress("compare")
            paths = [Path(params[name]) for name in ("old", "new")]
            if not all(path.is_absolute() for path in paths):
                return self.error("bad_request", "comparison worker inputs must be absolute")
            paths = [path.resolve(strict=True) for path in paths]
            if not all(path.is_relative_to(self.project_root) for path in paths):
                return self.error("bad_request", "comparison inputs must be inside the project")

            def expand_hashes(value):
                # Undo the report's compact_hashes for snapshot IDs, including those in entity refs.
                if isinstance(value, dict):
                    return {
                        key: list(bytes.fromhex(item))
                        if key == "sha256" and isinstance(item, str)
                        else expand_hashes(item)
                        for key, item in value.items()
                    }
                if isinstance(value, list):
                    return [expand_hashes(item) for item in value]
                return value

            try:
                corrections = None if "corrections" not in params else json.dumps(expand_hashes(params["corrections"]))
                report = json.loads(
                    self.golf.compare_assemblies_json(
                        paths[0].read_bytes(),
                        paths[1].read_bytes(),
                        corrections,
                        None if "options" not in params else json.dumps(params["options"]),
                    )
                )
            except self.golf.GolfError as error:
                from golf_live_worker import golf_errors

                kind = "bad_request" if isinstance(error, self.golf.InvalidArgumentError) else "golf"
                return self.error(kind, str(error), golf=golf_errors.detail(error))
            except ValueError as error:
                return self.error("bad_request", str(error))

            schema_version = report.get("schema_version") if isinstance(report, dict) else None
            if schema_version != 2:
                if schema_version == 1:
                    return self.error(
                        "golf",
                        "compare-assemblies report schema version 1 is no longer supported; expected version 2",
                    )
                return self.error(
                    "golf",
                    f"unknown compare-assemblies report schema version {schema_version!r}; expected version 2",
                )

            def compact_hashes(value):
                if isinstance(value, dict):
                    return {
                        key: bytes(item).hex() if key == "sha256" and isinstance(item, list) else compact_hashes(item)
                        for key, item in value.items()
                    }
                if isinstance(value, list):
                    return [compact_hashes(item) for item in value]
                return value

            return {"ok": compact_hashes(report)}
        return self.error("bad_request", f"the worker has no method {method!r}")

    def serve(self):
        for line in self.reader:
            self.restart = False
            try:
                request = json.loads(line)
                self.id = request.get("id")
                method = request.get("method")
                params = request.get("params") or {}
            except (ValueError, AttributeError) as e:
                self.id = None
                self.send(self.error("bad_request", f"the request is not JSON: {e}"))
                continue
            try:
                reply = self.handle(method, params)
            except OSError as e:
                reply = self.error("io", f"{type(e).__name__}: {e}")
            except MemoryError:
                reply = self.error("out_of_memory", "the worker ran out of memory")
                self.restart = True
            except Exception as e:
                reply = self.error("bad_request", f"{type(e).__name__}: {e}")
            except (SystemExit, KeyboardInterrupt):
                raise
            except BaseException as e:
                # A panic in golf's Rust code arrives as pyo3's PanicException.
                if type(e).__name__ == "PanicException":
                    reply = self.error("kernel_panic", f"the kernel failed: {e}")
                    self.restart = True
                else:
                    reply = self.error("bad_request", f"{type(e).__name__}: {e}")
            finally:
                faulthandler.cancel_dump_traceback_later()
            if self.restart:
                # golf panicked or memory ran out; the server stops this worker
                # after the reply and starts a new one.
                reply = {**reply, "restart": True}
            self.send(reply)
            if self.restart:
                return


def stop_with_parent():
    """On Linux and macOS, stops the worker when golf-live stops, however it stops, so a script that
    never ends does not outlive it. On macOS a call that holds the GIL finishes first."""
    parent = os.getppid()
    if sys.platform == "linux":
        import ctypes
        import signal

        ctypes.CDLL(None, use_errno=True).prctl(PR_SET_PDEATHSIG, signal.SIGKILL)
    elif sys.platform == "darwin":
        import select
        import threading

        # macOS has no PR_SET_PDEATHSIG; a kqueue reports when another process exits.
        queue = select.kqueue()
        try:
            queue.control([select.kevent(parent, select.KQ_FILTER_PROC, select.KQ_EV_ADD, select.KQ_NOTE_EXIT)], 0)
        except ProcessLookupError:
            os._exit(1)

        def wait():
            queue.control(None, 1)
            os._exit(1)

        threading.Thread(target=wait, name="golf-parent", daemon=True).start()
    else:
        return
    # golf-live may have stopped before the request was made.
    if os.getppid() != parent:
        os._exit(1)


# prctl's option to signal the process when its parent stops.
PR_SET_PDEATHSIG = 1


def main():
    parser = argparse.ArgumentParser(prog="golf_live_worker")
    parser.add_argument("--traceback", required=True, help="the file Python's tracebacks are written to")
    args = parser.parse_args()
    stop_with_parent()
    # Under `python -m`, the folder the worker started in is first on the path; scripts import from
    # their own folders instead.
    try:
        start = os.getcwd()
    except OSError:
        # The folder it started in was removed.
        start = None
    if sys.path and sys.path[0] == start:
        del sys.path[0]
    reader = os.fdopen(os.dup(0), "rb")
    writer = os.fdopen(os.dup(1), "wb")
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    os.dup2(2, 1)
    traceback_file = open(args.traceback, "w")  # noqa: SIM115 - open for the life of the process
    faulthandler.enable(file=traceback_file, all_threads=True)
    # Read around the imports, so a rebuild during them does not give the new build's id.
    build = loaded_build_id(Path(__file__).resolve().parent, load_modules)
    import golf_py

    # The CPU renderer, or none. An unknown name stops the worker with its reason. golf-live puts
    # the reason, the log line that starts "golf-live worker: ", in its error's message.
    choice = os.environ.get("GOLF_LIVE_RENDERER", "cpu")
    renderers = {"cpu": golf_py.Renderer.cpu, "none": golf_py.Renderer.unavailable}
    if choice not in renderers:
        sys.exit(f"golf-live worker: the renderer {choice!r} is not one of {', '.join(renderers)}")
    renderer = renderers[choice]()
    golf_py.set_default_renderer(renderer)
    Worker(reader, writer, traceback_file, renderer, build).serve()


if __name__ == "__main__":
    main()
