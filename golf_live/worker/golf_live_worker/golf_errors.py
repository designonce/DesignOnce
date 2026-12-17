# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The structured detail of a golf error, as golf-live replies and prints it."""


def detail(error):
    """The error's kind, operation and aligned entity slots: each entity's stable ID or None where
    its history is not known, its exact record key, and its zero-based operand or None."""
    keys = list(error.debug_record_keys)
    entities = list(error.entities)
    operands = list(error.operand_indices)
    return {
        "kind": error.kind,
        "operation": error.operation,
        "entities": [
            None if slot >= len(entities) or entities[slot] is None else entities[slot].stable_id()
            for slot in range(len(keys))
        ],
        "debug_record_keys": [key.text() for key in keys],
        "operand_indices": [operands[slot] if slot < len(operands) else None for slot in range(len(keys))],
    }


def is_golf_error(error):
    return all(
        hasattr(error, field) for field in ("kind", "operation", "entities", "debug_record_keys", "operand_indices")
    )
