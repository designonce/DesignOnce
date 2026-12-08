# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import sys

import pytest


@pytest.fixture(scope="session")
def _golf_model_snapshots():
    return {}


@pytest.fixture
def model(request, _golf_model_snapshots):
    """Load an independent model instance for a test in this project."""
    from .project import Project

    project = Project(request.path.parent)
    paths = [str(project.src), str(project.root)]
    sys.path[:0] = paths
    try:
        if project.root not in _golf_model_snapshots:
            _golf_model_snapshots[project.root] = project.load_model(project.models[project.default])
        yield _golf_model_snapshots[project.root].load()
    finally:
        for path in paths:
            sys.path.remove(path)
