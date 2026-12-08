# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load(":config.bzl", "read_toolchain")

kmart_wasm = struct(
    wasm_bindgen = read_toolchain("kmart_wasm", "wasm_bindgen"),
    wasm_opt = read_toolchain("kmart_wasm", "wasm_opt"),
    wasmtime = read_toolchain("kmart_wasm", "wasmtime"),
)
