#!/bin/sh
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs Node from the [cinema] config with the arguments given; BUCK sets CINEMA_NODE.
exec "$CINEMA_NODE" "$@"
