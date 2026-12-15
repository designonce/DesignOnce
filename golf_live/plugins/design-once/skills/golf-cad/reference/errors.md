# Errors

Check the CLI exit status. A failed build or analysis writes its diagnostic to standard error. A
failed rebuild leaves the previous saved model available. Use `golf context` to see which model
fingerprints and reports the project contains.

Worker commands such as `golf compare-assemblies` can return a JSON error. Read its `kind` and
`message`. When available, `phase` identifies the operation and `traceback` gives the worker stack.

| Kind                      | Action                                                                                                              |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `bad_request`             | Check the command arguments and input paths.                                                                        |
| `not_found`               | Check the selected model and part name. For a feature link, run `golf features` on that model again.                |
| `golf`                    | Read the kernel error kind, operation and entity IDs. Check the geometry used by that operation.                    |
| `render`                  | Check the selected parts, view and renderer.                                                                        |
| `timeout`                 | Read the phase and time limit. Repeat the command with the phase option named in the message if it needs more time. |
| `out_of_memory`           | Check the memory limit and input sizes before retrying.                                                             |
| `crashed`, `kernel_panic` | Check the worker log and traceback. The next comparison starts a new worker.                                        |
| `io`                      | Check the path, permissions and free space.                                                                         |
| `cancelled`               | Repeat the command if the result is still needed.                                                                   |
| `outcome_unknown`         | Check live activity and saved outputs before repeating the command.                                                 |

Golf kernel errors include `InvalidArgument` for invalid values, `WrongPart` for an entity from
another part, and `NotFound` for an unknown ID. `Unsupported` identifies an operation the kernel
does not implement. For `Failed`, inspect touching or tangent faces and the operation's dimensions.
For `Opened`, Python can catch `OpenedError` and read its `part` to inspect the resulting sheets.
For `FeatureUnavailable`, Python can catch `FeatureUnavailableError`. Read `skipped()` for an
inconclusive hole ray. For a region check, read `occlusion_status()` and enable region occlusion on
the relevant definition if disabled. See [feature coverage](api.md#features).

For `AlignmentError`, check the part pair and coordinate frames. Supply a known `Location` to
`compare_entities` if available. For `IncompleteMatchError`, inspect `matches.issues()` and report
the uncertain entities. A failed lookup cannot establish that a feature disappeared.
