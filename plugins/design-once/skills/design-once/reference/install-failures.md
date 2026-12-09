# Installation failures

- On Windows, if Claude desktop or uv reports
  `Missing expected target directory for Python minor version link`, set `UV_PYTHON_INSTALL_DIR` and
  `UV_TOOL_DIR` to absolute paths in the user's home in the shell running uv, then retry. In
  PowerShell set `$env:UV_PYTHON_INSTALL_DIR = "$env:USERPROFILE\.uv\python"` and
  `$env:UV_TOOL_DIR = "$env:USERPROFILE\.uv\tools"`. In sh use paths for that shell, not
  `$USERPROFILE`. Set them again for later uv calls if uv cannot find the installed tool; golf
  itself needs neither variable.
- If uv is missing, ask the user to install it. Only if uv cannot be used, try `pip install --user`
  with the same package/URL; externally managed Python may reject it and its scripts may not be on
  `PATH`.
- If golf is not on `PATH` after installation, run `uv tool update-shell` or add uv's printed tools
  directory to `PATH` and tell the user. `uvx` does not put golf on `PATH`.
