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
- `decode` reads the file's features, and `assembly` records on each part the threads of its
  unsuppressed cosmetic thread and threaded hole features that are not modelled in the geometry:
  - A cosmetic thread lies on the faces it names, or, where it names only a face of a hole feature,
    on the narrowest bores on the axes of that hole's placements. A threaded hole lies on the
    narrowest bores on its placements' axes. A face that already has a thread gets no other.
  - Its spec is the designation the feature gives, read alone or with the standard, or else the
    listed parallel thread whose basic major diameter and pitch are the feature's within 0.01 mm. It
    becomes a thread note on each cylinder among its faces, from the cylinder's open end, as deep as
    the feature's length or the whole cylinder, as golf's STEP reader records a callout's.
  - A thread with no pitch or designation golf reads gets no thread note: a `Callout` face note on
    its faces gives what the feature says, such as
    `cosmetic thread Ø6, through, in M6x1.0 Tapped Hole1`. Lengths in the text are the file's, which
    may be in the document's display unit. A note with the same text on all the same faces is not
    repeated.
  - A thread that cannot be recorded on its faces is a warning, and a face note keeps what the
    feature says: among them, one whose spec does not fit its bore's diameter, as `add_threads`
    checks it (M6x0.75 in M6's 5 mm tap drill hole). A thread on no face of a part read is a warning
    naming the feature.
- `read_path` is `decode` then `assembly`, with cadmpeg's decode losses first among the warnings.
- cadmpeg's unit cube reads as one solid of six faces, twelve edges and eight vertices.
