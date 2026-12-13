# Installation failures

- On Windows, if Claude desktop or uv reports
  `Missing expected target directory for Python minor version link`, set the environment variables
  `UV_PYTHON_INSTALL_DIR` and `UV_TOOL_DIR` to absolute folders in the user's home folder, such as
  `.uv\python` and `.uv\tools`, in the shell that runs uv. Then retry. Set them again for later uv
  calls if uv cannot find the installed tool; golf itself needs neither.
- If uv is missing, ask the user to install it.
- If golf is not on `PATH` after installation, run `uv tool update-shell` or add the tools folder uv
  printed to `PATH`, and tell the user.
