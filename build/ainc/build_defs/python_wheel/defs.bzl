# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Python wheels of native code, one wheel per platform.

`binary_wheels` builds `binary` once for each target in `platforms`. Each is a `wheel_platform`:
a transition that replaces the OS, CPU and ABI of the target's own configuration, so modifiers such
as `oss//build/ainc/mode:release` apply, plus the wheel tag and environment marker for that
platform. The platform's name is its target name. `oss//build/ainc/build_defs/python_wheel/platforms`
holds the common ones.
It writes:

- `<distribution>-<platform>`: a wheel tagged for that platform, holding the executable at
  `bin/<command>` in its package, plus the files of `data`.
- `<distribution>`: a py3-none-any wheel with a console script named `command`. It lists every
  platform wheel as `Requires-Dist: <name> @ <release asset URL> ; <marker>`. pip and uv
  evaluate the marker before they fetch, so an install downloads only the wheel for its own
  platform. By default, the PyPI launcher, `[pypi]`, has the same file name and lists them as
  `<name>==<version> ; <marker>`, for an index that has every platform wheel. The console script calls `main` in the launcher package, which runs the executable
  unless `srcs` supply the package. `<package>._platform.find()` returns the installed platform
  package's directory and the executable's path.

With `single_project = True`, it also writes one self-contained wheel per platform under the
base distribution name, tagged with `python` and `abi`. Each contains its own launcher from
`single_srcs` (or a generated launcher), executable and data, without platform-project dependencies.
`[single]` and `[pypi]` are this set; `[split]` is the unchanged GitHub launcher and platform set.
`[single-<platform>]` gives one self-contained wheel. The default and `[publish]` contain both sets;
`[serve]` still serves only the split set. Native inputs are shared by both layouts.

Outputs: the default output is a directory of every wheel, the assets of the GitHub Release
`release_tag` in `release_repo`. The sub-target `[launcher]` and one sub-target per platform name
give single wheels.

- `buck2 run :<name>[serve]` serves the same platform wheels on 127.0.0.1 with a launcher whose
  URLs point there, for installing a build before it is released.
- With `single_project = True`, `buck2 run :<name>[publish-pypi]` uploads the two
  self-contained wheels in `[pypi]` in one `uvx twine upload` call. Arguments after `--` go to twine. It refuses a
  candidate version: candidates are published to GitHub only.
- `buck2 run :<name>[publish]` creates the Release with `gh`, which must be on PATH and logged in
  (or given GH_TOKEN). It refuses a Release that exists. With `-- --force` it uploads only the
  wheels the Release lacks, and fails if a wheel it has differs from this build. `-- --note TEXT`
  adds a line to a new Release's notes. With `latest_tag` set, publishing then updates `latest.json`
  in the release named by `latest_tag` to point to versioned wheel URLs, and `latest.txt` to the
  launcher's URL. It creates that release
  as a prerelease when absent. The index refuses an older version or inconsistent destinations
  for the same version; identical contents are idempotent. Serialize publication with one owner.

Licences: `license_expression` and `license_files` give the project's own licence to every wheel,
as `License-Expression` and `License-File` metadata (version 2.4) with the files in
`.dist-info/licenses/`. `third_party_licenses` goes there too, as `THIRD_PARTY_LICENSES.txt`, in
each wheel that holds the executable or package; the launcher wheel of `binary_wheels` holds neither.

`library_wheels` builds `package` once for each platform the same way, and writes one wheel per
platform that holds its files under `path`, such as an extension module at `foo/bar`. pip and uv
choose the wheel by its tag, `<python>-<abi>-<platform>`. The default output is a directory of every
wheel, usable with `pip install --find-links`; one sub-target per platform name gives a single wheel.

- `buck2 test :<name>` runs `uvx twine check --strict` on every wheel.
- `buck2 run :<name>[publish-pypi]` uploads every wheel with `uvx twine upload` to production PyPI.
  It refuses Twine repository options because it checks production PyPI before uploading.
"""

load("@prelude//cfg/modifier:name.bzl", "cfg_name")

WheelPlatformInfo = provider(fields = {
    "tag": provider_field(str),
    "marker": provider_field(str),
    "exe_suffix": provider_field(str),
})

def _wheel_platform_impl(ctx: AnalysisContext) -> list[Provider]:
    replaced = [setting[ConstraintSettingInfo].label for setting in ctx.attrs.settings]
    values = [value[ConstraintValueInfo] for value in ctx.attrs.values]

    def transition(platform: PlatformInfo) -> PlatformInfo:
        """The incoming configuration, with `settings` removed and `values` added."""
        constraints = {
            setting: value
            for setting, value in platform.configuration.constraints.items()
            if setting not in replaced
        }
        for value in values:
            constraints[value.setting.label] = value
        configuration = ConfigurationInfo(constraints = constraints, values = platform.configuration.values)
        return PlatformInfo(label = cfg_name(configuration), configuration = configuration)

    return [
        DefaultInfo(),
        TransitionInfo(impl = transition),
        WheelPlatformInfo(tag = ctx.attrs.tag, marker = ctx.attrs.marker, exe_suffix = ctx.attrs.exe_suffix),
    ]

wheel_platform = rule(
    impl = _wheel_platform_impl,
    attrs = {
        "exe_suffix": attrs.string(default = "", doc = "Suffix of the executable's file name, such as `.exe`."),
        "marker": attrs.string(doc = "Environment marker that selects this platform's wheel."),
        "settings": attrs.list(
            attrs.dep(providers = [ConstraintSettingInfo]),
            default = [
                "config//abi/constraints:abi",
                "config//cpu/constraints:cpu",
                "config//os/constraints:os",
            ],
            doc = "Constraint settings removed from the incoming configuration.",
        ),
        "tag": attrs.string(doc = "Wheel platform tag. `{glibc}` is replaced by the `glibc` attribute of `binary_wheels`."),
        "values": attrs.list(attrs.dep(providers = [ConstraintValueInfo]), doc = "Constraint values then added."),
    },
    is_configuration_rule = True,
)

_PRERELEASE = {"alpha": "a", "beta": "b", "rc": "rc"}

def pep440_version(semver: str) -> str:
    """Convert semver prereleases; PEP 440 versions like `1.2.3.dev20261126091213` pass through."""
    base, _, pre = semver.partition("-")
    if not pre:
        return base
    kind, _, number = pre.partition(".")
    if kind not in _PRERELEASE or not number.isdigit():
        fail("{}: only -alpha.N, -beta.N and -rc.N prereleases have a Python equivalent".format(semver))
    return base + _PRERELEASE[kind] + number

def _normalize(name: str) -> str:
    """The distribution name as it appears in wheel file names and import paths."""
    return name.lower().replace("-", "_").replace(".", "_")

def _common_args(ctx: AnalysisContext, name: str, out: Artifact) -> cmd_args:
    norm = _normalize(name)
    return cmd_args(
        "--name",
        name,
        "--version",
        ctx.attrs.version,
        "--summary",
        ctx.attrs.summary,
        "--module",
        norm,
        "--dist-info",
        "{}-{}.dist-info".format(norm, ctx.attrs.version),
        "--out",
        out.as_output(),
        ["--license-expression", ctx.attrs.license_expression] if ctx.attrs.license_expression else [],
        [cmd_args("--license-file", cmd_args(name, "=", path, delimiter = "")) for name, path in ctx.attrs.license_files.items()],
    )

def _third_party_args(ctx: AnalysisContext) -> list:
    """The third-party notices, for the wheels that hold the binary or package."""
    if not ctx.attrs.third_party_licenses:
        return []
    return [cmd_args("--license-file", cmd_args("THIRD_PARTY_LICENSES.txt=", ctx.attrs.third_party_licenses, delimiter = ""))]

def _binary_wheels_impl(ctx: AnalysisContext) -> list[Provider]:
    version = ctx.attrs.version
    if "-" in version:
        fail("version {} contains '-', which a wheel file name cannot hold".format(version))

    wheels = {}
    single_wheels = {}
    sub_targets = {}
    deps = []
    data = ctx.attrs.data or [None] * len(ctx.attrs.platforms)
    for platform_dep, binary, platform_data in zip(ctx.attrs.platforms, ctx.attrs.binary, data):
        platform = platform_dep.label.name
        spec = platform_dep[WheelPlatformInfo]
        if platform in sub_targets:
            fail("two platforms are named {}".format(platform))
        if "{glibc}" in spec.tag and not ctx.attrs.glibc:
            fail("{} needs the `glibc` attribute: the oldest glibc the binary runs on, such as \"2_34\"".format(platform))
        tag = spec.tag.format(glibc = ctx.attrs.glibc)
        name = "{}-{}".format(ctx.attrs.distribution, platform)
        filename = "{}-{}-py3-none-{}.whl".format(_normalize(name), version, tag)
        exe_filename = ctx.attrs.command + spec.exe_suffix

        out = ctx.actions.declare_output(platform, filename)
        ctx.actions.run(
            cmd_args(
                ctx.attrs._wheel[RunInfo],
                "platform",
                _common_args(ctx, name, out),
                _third_party_args(ctx),
                "--tag",
                tag,
                "--binary",
                binary[DefaultInfo].default_outputs[0],
                "--filename",
                exe_filename,
                "--requires-python",
                ctx.attrs.requires_python,
                ["--data", platform_data[DefaultInfo].default_outputs[0]] if platform_data else [],
                ["--python-path", ctx.attrs.python_path] if ctx.attrs.python_path else [],
            ),
            category = "python_wheel",
            identifier = platform,
        )
        wheels[filename] = out
        sub_targets[platform] = [DefaultInfo(out)]
        if ctx.attrs.single_project:
            single_tag = "{}-{}-{}".format(ctx.attrs.python, ctx.attrs.abi, tag)
            single_filename = "{}-{}-{}.whl".format(_normalize(ctx.attrs.distribution), version, single_tag)
            if single_filename in single_wheels:
                fail("two platforms produce {}".format(single_filename))
            single_name = "single-" + platform
            single_out = ctx.actions.declare_output(single_name, single_filename)
            ctx.actions.run(
                cmd_args(
                    ctx.attrs._wheel[RunInfo],
                    "single",
                    _common_args(ctx, ctx.attrs.distribution, single_out),
                    ["--readme", ctx.attrs.single_readme] if ctx.attrs.single_readme else [],
                    [cmd_args("--project-url", label + ", " + url) for label, url in ctx.attrs.single_project_urls.items()],
                    _third_party_args(ctx),
                    "--tag",
                    single_tag,
                    "--binary",
                    binary[DefaultInfo].default_outputs[0],
                    "--filename",
                    exe_filename,
                    "--requires-python",
                    ctx.attrs.requires_python,
                    ["--extra-entry-points", ctx.attrs.extra_entry_points] if ctx.attrs.extra_entry_points else [],
                    "--command",
                    ctx.attrs.command,
                    ["--data", platform_data[DefaultInfo].default_outputs[0]] if platform_data else [],
                    ["--python-path", ctx.attrs.python_path] if ctx.attrs.python_path else [],
                    [cmd_args("--src", cmd_args(dest, "=", src, delimiter = "")) for dest, src in ctx.attrs.single_srcs.items()],
                ),
                category = "python_wheel",
                identifier = single_name,
            )
            single_wheels[single_filename] = single_out
            sub_targets[single_name] = [DefaultInfo(single_out)]
        deps.append(struct(
            wheel = filename,
            filename = exe_filename,
            marker = spec.marker,
            module = _normalize(name),
            name = name,
        ))

    launcher_filename = "{}-{}-py3-none-any.whl".format(_normalize(ctx.attrs.distribution), version)

    def launcher(dir, url_prefix):
        out = ctx.actions.declare_output(dir, launcher_filename)
        ctx.actions.run(
            cmd_args(
                ctx.attrs._wheel[RunInfo],
                "launcher",
                _common_args(ctx, ctx.attrs.distribution, out),
                ["--extra-entry-points", ctx.attrs.extra_entry_points] if ctx.attrs.extra_entry_points else [],
                "--command",
                ctx.attrs.command,
                "--requires-python",
                ctx.attrs.requires_python,
                [cmd_args("--dep", json.encode({
                    "filename": d.filename,
                    "marker": d.marker,
                    "module": d.module,
                    "name": d.name,
                    "url": url_prefix + d.wheel if url_prefix else None,
                })) for d in deps],
                [cmd_args("--src", cmd_args(dest, "=", src, delimiter = "")) for dest, src in ctx.attrs.srcs.items()],
            ),
            category = "python_wheel",
            identifier = dir,
        )
        return out

    url_prefix = "https://github.com/{}/releases/download/{}/".format(ctx.attrs.release_repo, ctx.attrs.release_tag)
    release = launcher("launcher", url_prefix)
    sub_targets["launcher"] = [DefaultInfo(release)]
    split_wheels = wheels | {launcher_filename: release}
    release_wheels = split_wheels | single_wheels
    release_dir = ctx.actions.copied_dir("wheels", release_wheels)
    sub_targets["split"] = [DefaultInfo(ctx.actions.copied_dir("split", split_wheels))]

    if ctx.attrs.single_project:
        pypi_wheels = single_wheels
        pypi_dir = ctx.actions.copied_dir("single", single_wheels)
        sub_targets["single"] = [DefaultInfo(pypi_dir)]
    else:
        # For a package index: the platform wheels, and a launcher that requires them by name.
        pypi_wheels = wheels | {launcher_filename: launcher("pypi_launcher", None)}
        pypi_dir = ctx.actions.copied_dir("pypi", pypi_wheels)
    sub_targets["pypi"] = [DefaultInfo(pypi_dir)]

    # The same platform wheels, beside a launcher whose URLs point at a local server.
    local_url = "http://127.0.0.1:{}/".format(ctx.attrs.serve_port)
    served_wheels = wheels | {launcher_filename: launcher("serve_launcher", local_url)}
    local_dir = ctx.actions.copied_dir("serve", served_wheels)

    # Linux tests read several layouts at once. Link the same wheel files into each
    # layout while keeping standalone copies for publishing and Windows staging.
    for layout, files in {
        "all": release_wheels,
        "split": split_wheels,
        "pypi": pypi_wheels,
        "serve": served_wheels,
    }.items():
        name = "test-" + layout
        sub_targets[name] = [DefaultInfo(ctx.actions.symlinked_dir(name, files))]

    sub_targets["serve"] = [
        DefaultInfo(local_dir),
        RunInfo(args = cmd_args(
            ctx.attrs._wheel[RunInfo],
            "serve",
            "--directory",
            local_dir,
            "--port",
            str(ctx.attrs.serve_port),
            "--launcher",
            launcher_filename,
            "--command",
            ctx.attrs.command,
        )),
    ]

    if ctx.attrs.publish_refusal:
        publish = cmd_args("sh", "-c", 'echo "$1" >&2; exit 1', "refuse", "{}: {}".format(ctx.label.name, ctx.attrs.publish_refusal))
        publish_pypi = publish
    else:
        publish_pypi = cmd_args(
            ctx.attrs._wheel[RunInfo],
            "publish-pypi",
            "--project",
            ctx.attrs.distribution,
            "--directory",
            pypi_dir,
            "--version",
            version,
            [cmd_args("--expected-wheel", filename) for filename in sorted(pypi_wheels.keys())],
        )
        publish = cmd_args(
            ctx.attrs._wheel[RunInfo],
            "publish",
            "--directory",
            release_dir,
            "--repo",
            ctx.attrs.release_repo,
            "--tag",
            ctx.attrs.release_tag,
            "--title",
            "{} {}".format(ctx.attrs.distribution, version),
            "--version",
            version,
            "--launcher",
            launcher_filename,
            "--command",
            ctx.attrs.command,
        )
        publish.add([cmd_args("--expected-wheel", filename) for filename in sorted(release_wheels.keys())])
        if ctx.attrs.pages_branch:
            publish.add("--pages-branch", ctx.attrs.pages_branch)
        if ctx.attrs.index_base_url:
            publish.add("--index-base-url", ctx.attrs.index_base_url)
        if ctx.attrs.index_channel:
            publish.add("--index-channel", ctx.attrs.index_channel)
        if ctx.attrs.latest_tag and not (ctx.attrs.release_tag == "beta" or ctx.attrs.release_tag.startswith("branch-")):
            publish.add("--latest-tag", ctx.attrs.latest_tag)
    if ctx.attrs.github_publish_refusal:
        publish = cmd_args("sh", "-c", 'echo "$1" >&2; exit 1', "refuse", ctx.attrs.github_publish_refusal)
    sub_targets["publish"] = [DefaultInfo(release_dir), RunInfo(args = publish)]
    sub_targets["publish-pypi"] = [DefaultInfo(pypi_dir), RunInfo(args = publish_pypi)]

    return [DefaultInfo(
        default_output = release_dir,
        sub_targets = sub_targets,
    )]

_binary_wheels = rule(
    impl = _binary_wheels_impl,
    attrs = {
        "abi": attrs.string(default = "none", doc = "ABI tag of self-contained wheels, such as `abi3`."),
        "python": attrs.string(default = "py3", doc = "Python tag of self-contained wheels, such as `cp311`."),
        "python_path": attrs.option(attrs.string(), default = None, doc = "Importable directory relative to the installed platform package."),
        "extra_entry_points": attrs.string(default = "", doc = "Additional entry point groups in INI format."),
        "single_project": attrs.bool(default = False, doc = "Also build self-contained wheels under one project name and use them for PyPI."),
        "single_srcs": attrs.dict(
            attrs.string(),
            attrs.source(),
            default = {},
            doc = "Self-contained launcher sources, keyed by path inside the package; `__init__.py` defines `main`.",
        ),
        "binary": attrs.list(
            attrs.transition_dep(providers = [DefaultInfo]),
            doc = "`(binary, platform)` for each entry of `platforms`, in the same order.",
        ),
        "data": attrs.option(
            attrs.list(attrs.transition_dep(providers = [DefaultInfo])),
            default = None,
            doc = "`(data, platform)` for each entry of `platforms`, in the same order.",
        ),
        "command": attrs.string(doc = "Name of the console script, and of the executable inside each platform wheel."),
        "distribution": attrs.string(doc = "Distribution name of the launcher wheel, such as `aperture`."),
        "platforms": attrs.list(attrs.dep(providers = [WheelPlatformInfo]), doc = "`wheel_platform` targets."),
        "glibc": attrs.option(attrs.string(), default = None, doc = "Oldest glibc the Linux binaries run on, as `<major>_<minor>`."),
        "latest_tag": attrs.option(attrs.string(), default = None, doc = "Release whose latest.json publishing updates to name the versioned wheels."),
        "pages_branch": attrs.option(attrs.string(), default = None, doc = "Branch for the channel's simple index."),
        "index_base_url": attrs.option(attrs.string(), default = None, doc = "Public base URL of the Pages site."),
        "index_channel": attrs.option(attrs.string(), default = None, doc = "Channel whose index is updated before its pointer."),
        "publish_refusal": attrs.option(attrs.string(), default = None, doc = "When set, both publish commands fail, such as for debug builds."),
        "github_publish_refusal": attrs.option(attrs.string(), default = None, doc = "When set, `[publish]` fails but `[publish-pypi]` remains available."),
        "release_repo": attrs.string(doc = "GitHub repository whose Release holds the wheels, as `owner/name`."),
        "release_tag": attrs.string(doc = "Tag of that Release."),
        "requires_python": attrs.string(default = ">=3.8", doc = "`Requires-Python` of every wheel, such as `>=3.11` when the data holds an abi3 extension."),
        "serve_port": attrs.int(default = 8765, doc = "Port that `[serve]` listens on, and that its launcher's URLs name."),
        "srcs": attrs.dict(
            attrs.string(),
            attrs.source(),
            default = {},
            doc = "The launcher package's files, keyed by path inside the package. `__init__.py` must define `main`. Without srcs, `main` runs the executable.",
        ),
        "license_expression": attrs.option(attrs.string(), default = None, doc = "SPDX expression of the project's own licence, such as `MIT OR Apache-2.0`."),
        "license_files": attrs.dict(
            attrs.string(),
            attrs.source(),
            default = {},
            doc = "The project's licence files, keyed by name, put in every wheel's `.dist-info/licenses/`.",
        ),
        "third_party_licenses": attrs.option(
            attrs.source(),
            default = None,
            doc = "Licences of the third-party code in the binary or package, as `.dist-info/licenses/THIRD_PARTY_LICENSES.txt` of each wheel that holds it.",
        ),
        "single_readme": attrs.option(attrs.source(), default = None, doc = "Long description for the self-contained wheels on PyPI."),
        "single_project_urls": attrs.dict(attrs.string(), attrs.string(), default = {}, doc = "Project links by label for the self-contained wheels."),
        "summary": attrs.string(default = ""),
        "version": attrs.string(),
        "_wheel": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/ainc/build_defs/python_wheel:wheel")),
    },
)

def binary_wheels(name: str, binary: str, platforms: list[str], data: str | None = None, **kwargs):
    """`binary` and `data` are built once for each `wheel_platform` in `platforms`, in its
    configuration. `data` is an optional directory whose files are added to each platform's package."""
    _binary_wheels(
        name = name,
        platforms = platforms,
        binary = [(binary, platform) for platform in platforms],
        data = [(data, platform) for platform in platforms] if data else None,
        **kwargs
    )

def _library_wheels_impl(ctx: AnalysisContext) -> list[Provider]:
    version = ctx.attrs.version
    if "-" in version:
        fail("version {} contains '-', which a wheel file name cannot hold".format(version))
    norm = _normalize(ctx.attrs.distribution)

    wheels = {}
    sub_targets = {}
    for platform_dep, package in zip(ctx.attrs.platforms, ctx.attrs.package):
        platform = platform_dep.label.name
        spec = platform_dep[WheelPlatformInfo]
        if platform in sub_targets:
            fail("two platforms are named {}".format(platform))
        if "{glibc}" in spec.tag and not ctx.attrs.glibc:
            fail("{} needs the `glibc` attribute: the oldest glibc the package loads on, such as \"2_34\"".format(platform))
        tag = "{}-{}-{}".format(ctx.attrs.python, ctx.attrs.abi, spec.tag.format(glibc = ctx.attrs.glibc))
        filename = "{}-{}-{}.whl".format(norm, version, tag)

        out = ctx.actions.declare_output(platform, filename)
        ctx.actions.run(
            cmd_args(
                ctx.attrs._wheel[RunInfo],
                "library",
                _common_args(ctx, ctx.attrs.distribution, out),
                _third_party_args(ctx),
                "--requires-python",
                ctx.attrs.requires_python,
                "--tag",
                tag,
                "--package",
                cmd_args(ctx.attrs.path, "=", package[DefaultInfo].default_outputs[0], delimiter = ""),
                ["--readme", ctx.attrs.readme] if ctx.attrs.readme else [],
            ),
            category = "python_wheel",
            identifier = platform,
        )
        wheels[filename] = out
        sub_targets[platform] = [DefaultInfo(out)]

    # The dev shell's PYTHONPATH holds Nix site-packages, which break twine's own dependencies.
    twine = cmd_args("env", "-u", "PYTHONPATH", "uvx", "twine")
    sub_targets["publish-pypi"] = [
        DefaultInfo(),
        RunInfo(args = cmd_args(twine, "upload", wheels.values())),
    ]

    return [
        DefaultInfo(
            default_output = ctx.actions.copied_dir("wheels", wheels),
            sub_targets = sub_targets,
        ),
        ExternalRunnerTestInfo(
            type = "custom",
            command = [cmd_args(twine, "check", "--strict", wheels.values())],
            labels = ctx.attrs.labels,
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

_library_wheels = rule(
    impl = _library_wheels_impl,
    attrs = {
        "abi": attrs.string(doc = "ABI tag, such as `abi3` or `cp313`."),
        "distribution": attrs.string(doc = "Distribution name, such as `mymodule`."),
        "glibc": attrs.option(attrs.string(), default = None, doc = "Oldest glibc the Linux package loads on, as `<major>_<minor>`."),
        "labels": attrs.list(attrs.string(), default = []),
        "package": attrs.list(
            attrs.transition_dep(providers = [DefaultInfo]),
            doc = "`(package, platform)` for each entry of `platforms`, in the same order.",
        ),
        "path": attrs.string(doc = "Directory in the wheel that holds the package's file, or the files of its directory, such as `foo/bar`."),
        "platforms": attrs.list(attrs.dep(providers = [WheelPlatformInfo]), doc = "`wheel_platform` targets."),
        "python": attrs.string(doc = "Python tag, such as `cp313`."),
        "readme": attrs.option(attrs.source(), default = None, doc = "Long description shown on PyPI: `.md`, `.rst` or plain text."),
        "requires_python": attrs.string(doc = "`Requires-Python` of the wheels, such as `>=3.13`."),
        "license_expression": attrs.option(attrs.string(), default = None, doc = "SPDX expression of the project's own licence, such as `MIT OR Apache-2.0`."),
        "license_files": attrs.dict(
            attrs.string(),
            attrs.source(),
            default = {},
            doc = "The project's licence files, keyed by name, put in every wheel's `.dist-info/licenses/`.",
        ),
        "third_party_licenses": attrs.option(
            attrs.source(),
            default = None,
            doc = "Licences of the third-party code in the binary or package, as `.dist-info/licenses/THIRD_PARTY_LICENSES.txt` of each wheel that holds it.",
        ),
        "summary": attrs.string(default = ""),
        "version": attrs.string(),
        "_wheel": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/ainc/build_defs/python_wheel:wheel")),
    },
)

def library_wheels(name: str, package: str, platforms: list[str], **kwargs):
    """`package` is built once for each `wheel_platform` in `platforms`, in its configuration. It is
    a file, such as an extension module, or a directory of files."""
    _library_wheels(
        name = name,
        platforms = platforms,
        package = [(package, platform) for platform in platforms],
        **kwargs
    )
