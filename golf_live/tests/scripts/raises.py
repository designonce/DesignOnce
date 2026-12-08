# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0


def outer():
    return inner()


def inner():
    raise ValueError("a value the script does not accept")


box = Part.cuboid(1, 2, 3)
print("before the error")
outer()
show(box)
