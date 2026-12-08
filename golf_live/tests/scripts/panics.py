# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Raises an exception of the name pyo3 gives a panic in golf's Rust code."""


class PanicException(BaseException):
    pass


box = Part.cuboid(1, 2, 3)
raise PanicException("index out of bounds")
show(box)
