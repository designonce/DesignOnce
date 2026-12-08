# golf_cadmpeg_io contract

- `decode` gives cadmpeg's document and report of a file, reading the files an assembly names beside
  it.
- `Records::body` builds one body as a part in its own coordinates, one solid for each shell, with
  the file's body and face colours. A face that cannot be made is left out and listed in
  `BodyPart::left_out`; the part keeps the rest. `BodyPart::faces` gives the file's face for each
  face of the part.
- `assembly` places each body as the document's product structure places it: each definition no
  occurrence places, then the definitions its visible, unsuppressed occurrences place. A document
  with no product structure gives each body where it is. A body placed several times is one part.
- An occurrence or body whose placement scales or mirrors is left out with a warning.
- `read_path` is `decode` then `assembly`, with cadmpeg's decode losses first among the warnings.
- cadmpeg's unit cube reads as one solid of six faces, twelve edges and eight vertices.
