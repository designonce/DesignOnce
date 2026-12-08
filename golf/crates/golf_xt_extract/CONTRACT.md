# golf_xt_extract contract

- `sniff` returns `Ole` for bytes that start with the OLE2 signature, `SolidWorks2015` for bytes
  whose bytes 4 to 7 are `00 00 00 04` and that have a section header in their first 512 bytes,
  `Splmsstr` for bytes that start with `SPLMSSTR`, `XtText` or `XtBinary` for a Parasolid transmit
  file (after an optional text preamble), and `Unknown` otherwise. It reads only the start.
- `extract` fails only when the format is `Unknown`, when the OLE header or directory cannot be
  used, or when a 2015-format file has no valid section. Anything else that cannot be read is listed
  in `issues`, and the rest is kept.
- `Extracted::is_solidworks_assembly` identifies assemblies from the component tree section or
  SolidWorks document metadata.
- Sections. In a 2015-format file, a section is each record whose data inflates to exactly its
  stated size with its stated CRC-32; records that do not are counted in one `UnusedRecords` issue.
  In an OLE file, a section is each stream, named by its storage path with `/`. A section named
  `...__ZLB` holding one SolidWorks zlib block is decoded (its chunks joined) and loses the suffix.
  Each section has its kind (from its name), its configuration id (from `Config-<n>` in its name),
  its stored and decoded sizes, and its decoded bytes.
- Streams. Every SolidWorks zlib block in any section's data whose content starts with an XT header
  is a stream, holding its chunks' data joined; a block whose chunks do not reach its closing chunk
  gives a stream with `data: None` and a `Damaged` issue. So is every XT stream stored uncompressed
  in a section, and every text preamble followed by zlib data that starts with an XT header. A
  stream has the bytes Parasolid wrote, the header (encoding, guise, modeller version, schema), its
  section and offset, and a kind from its section and guise. Streams are listed in section order,
  then by offset; a section holding more than one names them `<section>#1`, `#2`, ... An
  uncompressed stream has `length_known` false when no length is stored before it; it then runs to
  the next stream or the end of its section.
- A plain XT file is one section, `file`, holding one stream of kind `File`. An `SPLMSSTR` file is
  one section, `file`, whose streams are its zlib streams that start with an XT header.
- `Extracted::part` names the streams that hold the part as the user last saw it (`main_streams`;
  `main_stream` is the first), its `source`, the configuration and how it was picked, and every
  stream but deltas as a candidate with its bodies: each BODY node's `body_type` and the faces whose
  shell belongs to it, read with `golf_xt` (`None` when the stream has no data or is not XT it can
  read). The choice:
  - A plain XT file: the file (`File`).
  - A SolidWorks file: the active configuration when it has a partition or feature bodies, else the
    lowest id with a partition. Its `Partition` stream when that has a face or cannot be read
    (`Partition`). Otherwise, in a part, every feature body stream of the configuration that has a
    face (`FeatureBodies`), the way SolidWorks saves a part made of imported bodies; with none,
    `NoBody`. An assembly (`swDocType="ASSEMBLY"` in `swXmlContents/Features`, or a `moAssembly_c`
    record) takes only a partition with a face, and is otherwise `NoPart`, as is a file with no
    partition.
  - A Solid Edge or NX file: the first partition with a face, other than Solid Edge's sketch and
    design region partitions (`Partition`); else the first whole-model stream with a face, Solid
    Edge's `STREAM<n>.X_B` or an NX stream written as one part (`Model`); in each group a stream
    that cannot be read is taken when none has a face. With other streams but none of these,
    `NoBody`; with no stream, `NoPart`.
- The active configuration is the one `swXmlContents/Features` lists with
  `swMostRecentConfiguration="YES"`. When that section says nothing, it is the only configuration
  whose record in `Contents/CMgrHdr2` has the flag 1. Otherwise there is none.
- `solidworks_release` is `2007 + version / 1000` for a document version (`_MO_VERSION_<n>`) of 5000
  or more that is a multiple of 1000, and `None` otherwise.
- Limits. A section or stream larger than `max_stream_bytes`, or past `max_total_bytes` in all, is
  listed with `data: None` and an `OverLimit` issue; a 2015-format record over a limit is listed
  when its data starts as valid deflate, since its CRC-32 is not checked. No allocation is sized by
  a length from the file beyond these limits, and no stated size is allocated before the data has
  given it.
- Damaged input never panics. A FAT, mini FAT or DIFAT chain that loops or leaves the file stops
  where it does, with a `Structure` issue, and the stream keeps what was read. A directory entry
  reached twice is skipped.
