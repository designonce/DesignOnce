# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from golf_py import VolatileRecordKey

box = Part.cuboid(10, 10, 10)
face = box.debug_face_by_record_key(VolatileRecordKey.parse("Face(999v1)"))
show(box)
