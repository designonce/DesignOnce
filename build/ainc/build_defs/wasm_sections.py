# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# WebAssembly u32 LEB128 values use at most five bytes; the fifth carries at most four bits.
MAX_U32_LEB_BYTES = 5


def _u32(data, pos, end):
    value = 0
    for index in range(MAX_U32_LEB_BYTES):
        if pos >= end:
            raise ValueError("truncated WebAssembly length")
        byte = data[pos]
        pos += 1
        if index == MAX_U32_LEB_BYTES - 1 and byte > 0x0F:
            raise ValueError("invalid WebAssembly u32 length")
        value |= (byte & 0x7F) << (7 * index)
        if not byte & 0x80:
            return value, pos
    raise ValueError("invalid WebAssembly u32 length")


def stripped_wasm(data, forbid_debug):
    if data[:8] != b"\0asm\x01\0\0\0":
        raise ValueError("invalid WebAssembly header")
    result = bytearray(data[:8])
    pos = 8
    while pos < len(data):
        start = pos
        section = data[pos]
        pos += 1
        length, pos = _u32(data, pos, len(data))
        end = pos + length
        if end > len(data):
            raise ValueError("truncated WebAssembly section")
        if section == 0:
            name_length, pos = _u32(data, pos, end)
            if pos + name_length > end:
                raise ValueError("truncated WebAssembly custom section name")
            name = data[pos : pos + name_length]
            if forbid_debug and (name == b"name" or name.startswith(b".debug_")):
                raise ValueError(f"release wasm contains forbidden custom section: {name!r}")
        else:
            result.extend(data[start:end])
        pos = end
    return bytes(result)
