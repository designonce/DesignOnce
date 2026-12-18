#!/usr/bin/env bash
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Prints the [kmart_apple_sdk] section for a build on a Mac, naming the macOS SDK of the installed
# Xcode or Command Line Tools. Apple's agreement allows the SDK only with Xcode on a Mac running macOS.
set -euo pipefail
sdk_root=$(xcrun --sdk macosx --show-sdk-path)
version=$(xcrun --sdk macosx --show-sdk-version)
developer_dir=$(xcode-select --print-path)
printf '\n[kmart_apple_sdk]\ndeveloper_dir = %s\nsdk_root = %s\nversion = %s\n' "$developer_dir" "$sdk_root" "$version"
