# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Keep a project interpreter within the lifetime of the Golf CLI that started it."""

import os
import sys


def bind_to_parent():
    parent = os.environ.pop("GOLF_PROJECT_PARENT_PID", None)
    if not parent:
        return
    if sys.platform in ("darwin", "linux"):
        from .__main__ import stop_with_parent

        stop_with_parent()
        if os.getppid() != int(parent):
            sys.exit("Golf CLI stopped before the project interpreter was ready")
    elif sys.platform == "win32":
        _join_parent_job(int(parent))


def _join_parent_job(parent_pid):
    import ctypes as c
    from ctypes import wintypes as w

    class BasicLimits(c.Structure):
        _fields_ = [
            ("process_time", c.c_int64),
            ("job_time", c.c_int64),
            ("flags", w.DWORD),
            ("minimum_working_set", c.c_size_t),
            ("maximum_working_set", c.c_size_t),
            ("active_process_limit", w.DWORD),
            ("affinity", c.c_size_t),
            ("priority_class", w.DWORD),
            ("scheduling_class", w.DWORD),
        ]

    class ExtendedLimits(c.Structure):
        _fields_ = [
            ("basic", BasicLimits),
            ("io_counters", c.c_uint64 * 6),
            ("process_memory", c.c_size_t),
            ("job_memory", c.c_size_t),
            ("peak_process_memory", c.c_size_t),
            ("peak_job_memory", c.c_size_t),
        ]

    kernel = c.WinDLL("kernel32", use_last_error=True)

    def api(name, result, *arguments):
        function = getattr(kernel, name)
        function.restype = result
        function.argtypes = arguments
        return function

    def checked(value):
        if not value:
            raise c.WinError(c.get_last_error())
        return value

    create = api("CreateJobObjectW", w.HANDLE, c.c_void_p, w.LPCWSTR)
    configure = api("SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD)
    assign = api("AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
    open_process = api("OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
    current = api("GetCurrentProcess", w.HANDLE)()
    duplicate = api(
        "DuplicateHandle", w.BOOL, w.HANDLE, w.HANDLE, w.HANDLE, c.POINTER(w.HANDLE), w.DWORD, w.BOOL, w.DWORD
    )
    close = api("CloseHandle", w.BOOL, w.HANDLE)

    # The CLI holds the last handle. Windows closes it even if the CLI is terminated.
    parent = checked(open_process(0x0040, False, parent_pid))  # PROCESS_DUP_HANDLE
    try:
        job = checked(create(None, None))
        try:
            limits = ExtendedLimits()
            limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            checked(configure(job, 9, c.byref(limits), c.sizeof(limits)))
            remote = w.HANDLE()
            checked(duplicate(current, job, parent, c.byref(remote), 0, False, 2))
            checked(assign(job, current))
        finally:
            close(job)
    finally:
        close(parent)
