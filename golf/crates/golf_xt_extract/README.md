# golf_xt_extract

Reading the containers SolidWorks writes (`.sldprt`, `.sldasm`) and finding the Parasolid XT
transmit streams inside them, and those in Solid Edge and NX parts, with no proprietary library.
Every other section of the container is kept too, decoded, for readers of the feature tree and the
assembly structure.

`sniff` names a file's format from its first bytes. `extract` reads the container and returns its
sections and XT streams; `Extracted::main_stream` names the stream that holds the part as the user
last saw it. The example `xt-extract` lists a file's sections and streams and writes them to a
folder.

`golf_xt_extract` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. To
read these files into golf parts, use `golf::xt_io`; this crate reads the containers themselves. API
documentation: [docs.rs/golf_xt_extract](https://docs.rs/golf_xt_extract).

## Example

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("bracket.sldprt")?;
    let extracted = golf_xt_extract::extract(&bytes)?;
    for stream in extracted.main_streams() {
        println!("{}: {} bytes", stream.name, stream.size);
    }
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## The 2015 container

SolidWorks 2015 and later write a ZIP archive with changed signatures. All numbers are
little-endian.

- Bytes 0 to 7: four bytes that differ per file, then `00 00 00 04`. Offsets in the central
  directory count from byte 8.

- Each section is a ZIP local file header with its own signature, then the name, then the data:

  | Offset | Size | Field                                                                    |
  | ------ | ---- | ------------------------------------------------------------------------ |
  | 0      | 4    | signature: the same for every section of a file, different between files |
  | 4      | 2    | version needed, 20 (`14 00`)                                             |
  | 6      | 2    | flags, 6                                                                 |
  | 8      | 2    | method, 8 (deflate)                                                      |
  | 10     | 4    | DOS time and date                                                        |
  | 14     | 4    | CRC-32 of the decoded data                                               |
  | 18     | 4    | stored (deflated) size                                                   |
  | 22     | 4    | decoded size                                                             |
  | 26     | 2    | name length                                                              |
  | 28     | 2    | extra length, 0                                                          |
  | 30     |      | the name, then the data: raw deflate, no zlib header                     |

- The name is ASCII with each byte's two 4-bit halves swapped (`0x34` is `C`): `34 f6 e6 47` is
  `Cont`. Names are paths such as `Contents/Config-0-Partition`; there is no `__ZLB` suffix except
  on a few add-in sections, which still hold a SolidWorks zlib block.

- Between sections are records with the same six bytes `14 00 06 00 08 00`, a real section's name,
  and sizes in a fixed pattern (the "CRC" is four times and the decoded size twice the stored size),
  whose data does not inflate. 12 to 21 per file were seen. No central directory entry points to
  them.

- The central directory follows the last section: ZIP central directory entries (signature, version
  made by 0, the local header's fields, then comment length, disk, internal and external attributes,
  and the offset from byte 8), one per section, then more entries in the same pattern as the unused
  records. After it, a record holds the section count, the directory's size and its offset; many
  copies of that record with other values fill the rest of the file. No fixed end-of-directory
  signature was found.

The reader uses neither the signatures nor the central directory: signatures change per file, the
unused records repeat real names, and the directory is surrounded by records that look like it. It
scans for version 20 with method 8 (or 0), and accepts a record only when its data inflates to the
stated size with the stated CRC-32. After an accepted record the scan resumes past its data, so
bytes inside compressed data are never read as a header. On every file checked this gave exactly the
set of sections the directory lists. The scan checks at most 8 times the file's size plus 1 MiB of
stored data, so a file of many overlapping records cannot make it slow. The meaning of the first
four bytes of the file is not known.

## The OLE container

SolidWorks 2014 and earlier write an OLE2 compound file (Microsoft [MS-CFB], version 3 with 512-byte
sectors in every file seen). The streams have the same names as the 2015 sections, except that a
stream whose content is one SolidWorks zlib block is named with `__ZLB` (for example
`Contents/DisplayLists__ZLB`, `swXmlContents/KeyWords__ZLB`), and the document and custom properties
are OLE property sets (`\u{5}SummaryInformation`, `Config-<n>-Properties`) instead of `docProps/`
XML. The other streams have the same layout in both containers. NX parts in OLE files use version 4,
with 4096-byte sectors. The OLE reader is part of this crate.

## SolidWorks zlib blocks

A block is the 16-byte identifier `23 1d d5 71 da 81 48 a2 a8 58 98 b2 1b 89 ef 99`, then one or
more chunks, then a closing chunk of 8 zero bytes. A chunk is its decoded size (u32), its deflated
size (u32) and that many bytes of zlib data (`78 01`), a zlib stream of its own. A chunk decodes to
at most 1 MiB, so larger data takes several, and the block's data is the chunks' data joined. Inside
a section a block is framed by a u32 before it holding its length from the identifier to the end of
the closing chunk; a `__ZLB` stream is one block without the frame. A partition section holds two
framed blocks, the partition and then its deltas; `ResolvedFeatures`, `Config-<n>` and `MatesList`
hold framed blocks among other records. The XT inside is always neutral binary (`PS`): the guise
line `: TRANSMIT FILE (partition) created by modeller version 2800209` (or `(deltas)`, or none for a
part), then the schema name, such as `SCH_2800209_28002_13006`.

Some XT is stored without a block: in `ThirdPty/WELDMENT_STORAGE` (each stream after its u32
length), and in other programs' files (below).

## Which stream to convert

The part as the user last saw it is the partition in `Contents/Config-<n>-Partition` (its first
stream) for the active configuration. The deltas after it let Parasolid move the partition to other
states; the partition itself is the current state: its WORLD node's `current_id` is the pmark the
first record of the deltas starts from. Each configuration whose geometry was saved has its own
partition. `GhostPartition` holds a small partition, under 4 KB in most files. Feature bodies in
`ResolvedFeatures` are bodies some features keep (tools, seeds, deleted bodies), not the result,
except in one case: when a part's bodies are all imported (the `Imported` feature and its
translations, `Surface-Imported`, `Multi_CAD_Imported`), the partition holds only its WORLD node,
and the bodies are the feature body streams, in `Config-<n>-FeatureBodies/LocalBodies` or
`ResolvedFeatures`. Such a part's feature tree lists one `Imported` feature per body. Since no
deltas section adds a body, no other state of the partition held one either.

- Each WORLD node of a SolidWorks partition has a `highest_id` and a `current_id`. In 199 of 362
  partitions `highest_id` is the larger: pmarks later than the current one exist, so the deltas can
  move the partition both ways, and the partition is the state to convert. The layout of a deltas
  stream is in [`golf_xt`](../golf_xt/README.md).
- Feature bodies are taken only when the partition has no face. A feature body can have more faces
  than the partition (in one corpus part it is the body a `Body-Delete` feature removed), and so can
  the ghost partition (in one swept part).
- Another configuration can have more faces than the active one: the active one is still taken.

How the corpus's files are chosen:

| Files                | Count | `Partition` | `FeatureBodies` | `Model` | `NoBody` | `NoPart` |
| -------------------- | ----- | ----------- | --------------- | ------- | -------- | -------- |
| SolidWorks `.sldprt` | 313   | 231         | 75              |         | 7        |          |
| SolidWorks `.sldasm` | 32    |             |                 |         |          | 32       |
| Solid Edge `.par`    | 21    | 12          |                 | 6       | 2        | 1        |
| NX `.prt`            | 15    | 12          |                 | 3       |          |          |

The 7 SolidWorks parts with `NoBody` hold no B-rep at all: sketches only, a sketch picture, a mesh
import (`Graphic Bodies`), or no features. The Solid Edge parts with `NoBody` hold only sketches.

### The active configuration

- `swXmlContents/Features` is the authority. 200 of the corpus's 242 SolidWorks files have it.
- In `Contents/CMgrHdr2`, a `dmConfigMgrHeader_c` record and a u16 count come before the
  configurations' `dmConfigHeader_c` records. In every file that also has the XML, the flag was 1
  for the XML's active configuration and 0 for the others. Only one corpus file has more than one
  configuration, so the flag is used only when the XML says nothing and exactly one record has it.
- The other u32 in each header record equals the first u32 of that configuration's `LWDATA` section.
  Its meaning is not known.
- Configuration ids are not always 0: parts from one supplier's catalogue use ids such as 809 and
  2446\.

## Sections

What each section appears to hold. "Sure" means its content was read and matches; "likely" means its
class names and strings point to it; "guess" means only its name does. Tagged records are MFC
`CArchive` objects: a new class is `ff ff`, a schema number (u16), the name length (u16) and the
ASCII class name; a class already seen is a u16 with the top bit set (`0x8000 | index`). Strings are
MFC Unicode `CString`s: `ff fe ff`, a length in UTF-16 units (one byte; `ff` then u16; `ffff` then
u32), then UTF-16LE.

| Section                                               | Kind                   | Holds                                                                                                                                                                                                                         | Sure   | Encoding                                        |
| ----------------------------------------------------- | ---------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ | ----------------------------------------------- |
| `Contents/Config-<n>-Partition`                       | `Partition`            | the configuration's Parasolid partition and its deltas                                                                                                                                                                        | sure   | two framed zlib blocks                          |
| `Contents/Config-<n>-GhostPartition`                  | `GhostPartition`       | a small Parasolid partition (2 files also had deltas)                                                                                                                                                                         | sure   | framed zlib blocks                              |
| `Contents/Config-<n>-ResolvedFeatures`                | `ResolvedFeatures`     | the feature tree: folders (`moHistoryFolder_c`), features (`moExtrusion_c`, `moCut_c`, `moRevolution_c`, `Fillet_c`, `moHoleWzd_c`, ...), sketches (`moProfileFeature_c`, `sgSketch`, `sgLineHandle`), dimensions, parameters | likely | tagged records, `CString`s, feature bodies (XT) |
| `Contents/Config-<n>`                                 | `Configuration`        | the part or assembly object (`moPart_c`, `moAssembly_c`): log, units, materials, reference planes, relations; in assemblies the components (`moReference_c`) and their placements; feature bodies in pre-2010 files           | likely | tagged records                                  |
| `Contents/Config-<n>-LWDATA`                          | `LightweightData`      | lightweight copies of planes and materials                                                                                                                                                                                    | likely | tagged records                                  |
| `Contents/Config-<n>-MatesList`                       | `MatesList`            | an assembly's mates (`moMateCoincident`, `moMateConcentric`, ...) with the faces they use, and small XT bodies                                                                                                                | likely | tagged records, framed zlib blocks              |
| `Config-<n>-FeatureBodies/LocalBodies`                | `FeatureBodies`        | bodies kept as XT, in OLE and 2015-format files                                                                                                                                                                               | sure   | framed zlib blocks                              |
| `Contents/CMgr`                                       | `ConfigurationManager` | configurations (`moPartConfiguration_c`), custom properties (`moCustomPropertyList`: name, type, value, value)                                                                                                                | likely | tagged records, `CString`s                      |
| `Contents/CMgrHdr2`                                   | `ConfigurationHeaders` | per configuration (`dmConfigHeader_c`): a u32 flag (1 for the active one), name, id, another u32, name                                                                                                                        | likely | tagged records                                  |
| `Contents/CnfgObjs`                                   | `ConfigurationObjects` | per-configuration objects (`moPartConfigObject_c`)                                                                                                                                                                            | guess  | tagged records                                  |
| `Contents/Definition`                                 | `Definition`           | line styles, layers, BOM settings, journal (`uoJournal_c`)                                                                                                                                                                    | likely | tagged records                                  |
| `Contents/DisplayLists`                               | `DisplayLists`         | tessellation for display (`uoTempBodyTessData_c`, `uoTempFaceTessData_c`)                                                                                                                                                     | likely | tagged records, floats                          |
| `Header2`, `Contents/Config-<n>-ModelHeader`          | `Header`, `Other`      | author and a log of each item's `Created`/`Modified` events by name (`moHeader_c`, `moLogs_c`)                                                                                                                                | likely | tagged records, `CString`s                      |
| `_MO_VERSION_<n>/History`                             | `VersionHistory`       | the document versions the file was saved in (`moVersionHistory_c`, `moDateCodeHistory_c`)                                                                                                                                     | likely | tagged records, u32s                            |
| `_MO_VERSION_<n>/Biography`                           | `Biography`            | save history: service packs, folders, templates (`moBiography_c`)                                                                                                                                                             | likely | tagged records, `CString`s                      |
| `SWIFT/Config<n>-Schema<m>`                           | `Annotations`          | GD&T and DimXpert annotations with the faces and edges they refer to                                                                                                                                                          | likely | tagged records                                  |
| `ThirdPtyStore/VisualStates`                          | `DisplayStates`        | display states: colours and textures per face, by face id                                                                                                                                                                     | likely | tagged records                                  |
| `swXmlContents/KeyWords`                              | `FeatureList`          | every feature's id, name, type and dimension values, and the configurations                                                                                                                                                   | sure   | XML (UTF-8, sometimes after one byte)           |
| `swXmlContents/Features`                              | `ConfigurationList`    | the configurations, the active one, the document version                                                                                                                                                                      | sure   | XML                                             |
| `swXmlContents/COMPINSTANCETREE`                      | `Xml`                  | an assembly's referenced files (`swFile swPath`) and models                                                                                                                                                                   | sure   | XML                                             |
| `swXmlContents/Tables`, `MATERIALTREE`                | `Xml`                  | tables; the material tree                                                                                                                                                                                                     | sure   | XML (MATERIALTREE is UTF-16)                    |
| `docProps/*.xml`, OLE property sets                   | `Properties`           | document and custom properties, per configuration too                                                                                                                                                                         | sure   | XML / OLE property sets                         |
| `Contents/CusProps`                                   | `Other`                | custom property containers (2018 and later)                                                                                                                                                                                   | guess  | tagged records                                  |
| `Contents/3DExperienceExchange*`, `PMISemanticDataDB` | `Other`                | UnQLite databases (2022 and later)                                                                                                                                                                                            | sure   | UnQLite                                         |
| `Preview`, `PreviewPNG`, `ModelBasedImages/*`         | `Image`                | previews (a DIB; PNG)                                                                                                                                                                                                         | sure   | image                                           |
| `ThirdPty/*`, `ThirdPtyStore/*`                       | `ThirdParty`           | add-in data (motion studies, CAM, weldments)                                                                                                                                                                                  | guess  | various                                         |
| `[Content_Types].xml`, `_rels/.rels`                  | `Package`              | the OPC package parts list                                                                                                                                                                                                    | sure   | XML                                             |
| `ModelStamps`, `_DL_VERSION_<n>/DLUpdateStamp`        | `Stamp`                | 6 to 12 byte stamps                                                                                                                                                                                                           | guess  | binary                                          |

### The feature tree

- `swXmlContents/KeyWords` is the quickest index: an element per feature, named by its type
  (`<Extrusion id="33" Name="5mm, Plate, Base" Type="Boss-Extrude">`, `<HoleWizard ...>`,
  `<Feature ... Type="Chamfer">`), with `<Dimension Name="D1">5</Dimension>` children holding values
  as displayed. It does not hold sketch geometry or the order of features.
- `ResolvedFeatures` holds the tree itself as tagged records. A feature record is its class tag,
  then a u16, then its name as a `CString` (`moExtrusion_c`, `d3 83`, `"5mm, Plate, Base"`), then
  its fields. Feature classes seen across 230 files include `moExtrusion_c`, `moCut_c`,
  `moRevolution_c`, `moRevCut_c`, `moSweepCut_c`, `moBoss_c`, `Fillet_c`, `Chamfer_c`,
  `moHoleWzd_c`, `moCirPattern_c`, `moLPattern_c`, `moMirrorPattern_c`, `moHelix_c`,
  `moCombineBodies_c`, `moCosmeticThread_c`, `moRefPlane_c`, `moRefAxis_c`, `moCoordSys_c`; sketches
  are `moProfileFeature_c` (and `mo3DProfileFeature_c`) with `sgSketch`, `sgPointHandle`,
  `sgLineHandle`, `sgArcHandle`, `sgSplineHandle` and dimensions `sgPntPntDist`, `sgLLDist`,
  `sgAnglDim`, `sgCircleDim`; end conditions are `moEndSpec_c` and `moFromEndSpec_c`; parameters are
  `moLengthParameter_c`, `moAngleParameter_c`, `moIntegerParameter_c`.
- References to topology are records such as `moFaceRef_c`, `moEdgeRef_c`, `moVertexRef_c` with
  `...SurfIdRep_c` and `...EdgeIdRep_c` records (`moFromSktEntSurfIdRep_c`, `moEndFaceSurfIdRep_c`,
  `moFilletSurfIdRep_c`, `moWzdHoleSurfIdRep_c`): a face named by the feature and sketch entity that
  made it.
- On the Parasolid side, partitions carry attribute definitions that tie topology to features:
  `FACE_ID_2001`, `ATOM_ID_2001`, `ATOM_FACE_ID_2001`, `ENT_TIME_STAMP_2001`,
  `LAST_BODY_MODIFYING_FEATURE_ID`, `BODY_RECIPE_2001`, `SW_INTERNAL_BODY_NAME`,
  `EDGE_PERM_ID_2001`, `FACE_AUTOMATION_2_2001`, and colours `SDL/TYSA_COLOUR`. Their values are in
  the XT, for the XT parser to read.

### Assemblies

An assembly's geometry is in its part files. Some assemblies keep a partition with no face and a
feature body in `ResolvedFeatures`; that body is never the part.

- `swXmlContents/COMPINSTANCETREE` is the component tree: for each configuration, the components
  with their instance names, the referenced file's saved path, the configuration each uses, the
  suppressed, hidden, virtual and BOM flags, and a transform. Each row of the transform's rotation
  is a local axis, and the last row is the origin in metres. `golf_sw_features` reads the tree, and
  `golf_xt_step` converts an assembly from it.
- Saved paths are the paths on the machine that saved the file, which can be absolute Windows paths,
  so a reader finds components by their relative path or their file name.
- A virtual component (one saved inside the assembly) is a whole SolidWorks container in the section
  `VirtualComp/<name>`, named by the part of the instance name before `^`.
- `Contents/Config-<n>` holds the components as tagged records too: records after the
  `moReference_c` tag name each instance (`nist_mtc_crada_box_rev-D-1`), and records after
  `moExtFeature_c` appear to hold placements as 13 doubles: a 3 by 3 rotation (9 doubles), a
  translation in metres and a scale of 1. The standard views' orientations under `moView_c` have the
  same form. `moCompXform_c` and `moCompXFormWrapper_c` records also exist. These records are not
  read; the XML tree gives the same components.
- `Config-<n>-MatesList` holds the mates, with small XT bodies. They are not read.

## Versions

| Document version | Release | Parasolid in its XT | Container |
| ---------------- | ------- | ------------------- | --------- |
| 3100             | 2006    | 16                  | OLE       |
| 3400             | 2007    | 17                  | OLE       |
| 4100             | 2009    | 19                  | OLE       |
| 4400             | 2010    | 21                  | OLE       |
| 4700             | 2011    | 22                  | OLE       |
| 5000             | 2012    | 24                  | OLE       |
| 6000             | 2013    | 24                  | OLE       |
| 7000             | 2014    | 25                  | OLE       |
| 8000             | 2015    | 27                  | 2015      |
| 9000             | 2016    | 28                  | 2015      |
| 10000            | 2017    | 29                  | 2015      |
| 11000            | 2018    | 30                  | 2015      |
| 12000            | 2019    | 31                  | 2015      |
| 13000            | 2020    | 31                  | 2015      |
| 14000            | 2021    | 32                  | 2015      |
| 15000            | 2022    | 33                  | 2015      |
| 16000            | 2023    | 34                  | 2015      |
| 17000            | 2024    | 35                  | 2015      |
| 18000            | 2025    | 36                  | 2015      |

The releases before 2012 come from the Parasolid version alone, matched against SolidWorks XT
exports that state both; `solidworks_release` does not give them. The 2016 and 2018 rows agree with
what the NIST data packages say they were made with.

## Other formats

- Solid Edge parts (`.par`, OLE) keep their Parasolid data uncompressed, each stream a whole
  transmit file with a text preamble, in the `PARASOLID` storage: `STREAM<n>.P_B` (the model's
  partition), `STREAM<n>.D_B` (its deltas), `SKETCH.P_B` (the sketches, as a partition),
  `DESIGNREGIONS.P_B`, or `STREAM<n>.X_B` (the model as one part, in some files instead of `.P_B`).
  The rest (`PSMcluster0`, `JSitesList`, property sets) is Solid Edge's own object store, not read.
- NX parts in OLE files (NX 8.5 to 11) keep XT in `UG_PART/UG_PART`: uncompressed in older ones, as
  a text preamble followed by zlib data in NX 11.
- NX parts that start with `SPLMSSTR` (NX 12 and later) are a container of named chunks (`HEADER`
  after a few bytes of counts and sizes) that this crate does not read. Their XT streams are zlib
  data (`78 01`/`78 9c`/`78 da`) among other zlib chunks, and `extract` finds them by trying each
  zlib header in the file.

## Not examined

- What `GhostPartition` is for.
- The meaning of the unused records in the 2015 container, and of its first four bytes.
- The container of `SPLMSSTR` files beyond its XT streams, and Solid Edge's own object store.
- Whether the `CMgrHdr2` flag marks the active configuration in files with several configurations.

## Fuzzing

[golf_fuzz](../golf_fuzz/README.md)'s `sldprt` target reads changed corpus files with this crate and
fails on a panic or a read that does not finish:

```sh
buck2 run -m test oss//golf/crates/golf_fuzz:fuzz -- sldprt --seconds 120 --jobs 8
```
