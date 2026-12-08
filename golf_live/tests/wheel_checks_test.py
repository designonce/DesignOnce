# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from wheel_checks import MAX_WHEEL_BYTES, check_wheel_size


class WheelChecksTest(unittest.TestCase):
    def test_compressed_size_limit_is_decimal_95_mb(self):
        self.assertEqual(MAX_WHEEL_BYTES, 95_000_000)
        path = Path("design_once-0.2.0-cp311-abi3-manylinux_2_34_x86_64.whl")
        with patch.object(Path, "stat", return_value=SimpleNamespace(st_size=95_000_000)):
            check_wheel_size(path)

    def test_size_error_names_the_wheel_and_limit(self):
        path = Path("design_once-0.2.0-cp311-abi3-manylinux_2_34_x86_64.whl")
        with patch.object(Path, "stat", return_value=SimpleNamespace(st_size=95_000_001)):
            with self.assertRaisesRegex(AssertionError, rf"{path.name}.*95_000_001.*95_000_000"):
                check_wheel_size(path)


if __name__ == "__main__":
    unittest.main()
