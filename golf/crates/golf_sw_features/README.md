# golf_sw_features

Reading the feature tree (the operation history) of SolidWorks part and assembly files into data:
each feature's class, name, id and order, its parameters, the points, lines and arcs of its
sketches, the faces it names, and an assembly's components. It is for tools that rebuild a part as
an editable script. The format has no published description; everything here was read from files and
checked against the other sources of truth each file holds. This README says how sure each part is.

`read` takes a file's bytes; `from_extracted` takes what `golf_xt_extract::extract` read. Both
return a `Document`. `check` compares the decoded data with the file's own other sources and returns
counts. `to_json` writes everything as JSON. The example `sw-features` prints a file's tree, its
JSON (`--json`), or one line of checks per file (`--summary`, with `--files LIST` for a corpus).

`golf_sw_features` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
To read the shape of a SolidWorks part into golf parts, use `golf::xt_io`; this crate reads its
feature tree. API documentation: [docs.rs/golf_sw_features](https://docs.rs/golf_sw_features).

## Example

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("bracket.sldprt")?;
    let document = golf_sw_features::read(&bytes)?;
    for tree in document.trees.iter().filter(|tree| tree.active) {
        for record in tree.records.iter().filter(|record| record.id.is_some()) {
            println!("{} ({:?})", record.name, record.class_name);
        }
    }
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## The archive

`Contents/Config-<n>` and `Contents/Config-<n>-ResolvedFeatures` are one MFC `CArchive`
serialization split over two sections.

- A new class is `ff ff`, a u16 schema, a u16 name length and the ASCII name; an object of it
  follows. A class already seen is a u16 `0x8000 | index`, then a new object of that class. `00 00`
  is a null object. A field that points to an object already written holds its index as a u16 with
  bit 15 clear.
- Classes and objects share one map: index 0 is null, a new class takes the next index and its
  object the one after, and each old-class tag takes one index for its object. Settled on the start
  of polycarb's `Config-0` (`05 80` is `su_CStringArray` at 5, the log's `0a 80` and `0c 80` are
  `moLogs_c` at 10 and `moStamp_c` at 12) and on `Header2`, which holds the same header from index
  1\.
- `ResolvedFeatures` continues `Config-<n>`'s map. In 2015-and-later files it starts with a u32, the
  index its first new class takes (one more than the count after `Config-<n>`), and a u16;
  compound-file (2014 and earlier) files have only the u16. Classes defined in `Config-<n>` are
  instantiated in `ResolvedFeatures` by their `Config-<n>` index.
- When the part's header is in its own section (`Config-<n>-ModelHeader`, 2018 and later) the map
  has an entry with no tag after the part object. The reader adds one when the second class of
  `Config-<n>` is not `moHeader_c`. Older files have other untagged entries before `moNodeName_c`;
  the reader takes `moNodeName_c`'s index from the references to it (the commonest top-bit u16
  between a new-class tag and a `CString`) and adds hidden entries before its declaration to give it
  that index.
- Unicode strings are `ff fe ff`, a length in UTF-16 units (one byte; `ff` then u16; `ffff` then
  u32) and UTF-16LE.
- Feature bodies are SolidWorks zlib blocks framed by their length, as `golf_xt_extract` reads them.

Object boundaries. A body has no length and its layout belongs to its class, so the reader finds
objects by their tags. New-class tags are certain. An old-class tag is any u16 with bit 15 set whose
index the counted map holds as a class, except one whose low byte ends a plausible double (magnitude
1e-7 to 1e7, high byte `3e`-`41` or `be`-`c1`), one inside the time stamp that follows `ff ff ff ff`
in feature headers, and the document class (index 1, which has one object). One wrong tag shifts
every later index, and later tags of shifted classes are then missed. The name objects anchor the
records whatever the count: when the two bytes before a name tag are a top-bit u16 the count did not
take, they are taken as the owner's tag and their index is made a class ("pinned"). The count is
checked where the file allows: the count after `Config-<n>` must be the u32 at the start of
`ResolvedFeatures` minus one.

Named objects. After the name string: seven zero bytes, a flag byte (`0x40` or `0xc0`), the i32 id,
a u32, and from document version 10000 (2017) a `CString`. Ids are the `KeyWords` ids and the ids in
the header's log. A feature's block then starts with u32 0, a u16, a u16 count and that many input
pointers; an extrusion's one input is the sketch it extrudes.

Parameters (`moLengthParameter_c`, `moAngleParameter_c`): after the id, in 2011 and 2012 a u16 and
the f64 value; from 2013 to 2016 six bytes and the value; from 2017 a u16, a u16, a `CString`, a u16
and the value. A sketch dimension appears twice under one name; the second value is the one shown.

Sketches (`sgSketch`, 2015 and later): a u32 point count, six bytes, then records. Each record is an
i32 id and a 64-byte head: `ff ff 1f 00 03`, eight `ff`, f32 -1, ..., state u16 at +29, an object
pointer at +35 (an `sgExtEnt_c` for a projected record), selector u16 at +37, f64 1.0 at +48, and
eight zero bytes from document version 11000. A point then has u16 flags (`1e`, `1f`, `0e`), f64 x
and y, a count and that many `sgLineHandle`/`sgArcHandle` objects (the curves through it). A curve
has two u16 end point indices, a u32 (1 for curves of the profile), f64 -1, and a u16 type: 0 a
line; 1 or `ffff` an arc, whose type and the u16 after it are its sense, then its centre index and
four i32 -2. Before 2015 the layout differs and is not decoded.

Face references. A face is named by an `...IdRep_c` object (`moEndFaceSurfIdRep_c` for end faces,
`moFromSktEntSurfIdRep_c` for faces swept from a sketch entity, `moFilletSurfIdRep_c`, ...) and the
`moFR_c` objects after it: u16 `0x010e`, the feature id, a time stamp, the entity id. On the
partition each face's `FACE_ID_2001` holds a kind (40, 74), the same feature id, the same time
stamp, 0 and the entity id.

## Choices and what was ruled out

- `partition` reads only the part's main stream (`golf_xt_extract`'s `main_stream`). A part whose
  bodies are in several feature body streams gets the attributes of the first only.
- Field references to earlier objects (u16 indices with bit 15 clear) are not followed: resolving
  them needs an exact count, which only some sections give.
- Rejecting every old-class candidate that some plausible double covers, not only those whose low
  byte ends one, loses so many real tags that almost no section keeps an exact count.
- An input pointer names a sketch only when it points to a record written before the feature: once
  the count drifts, an index can reach a later record.
- The i32 before each 64-byte sketch record head is the id of the record after it. Read as the
  previous record's trailing id, the points' line-handle lists and the entity ids of the faces swept
  from the sketch's lines no longer match.
- Of a sketch dimension's two values, the first is not the one shown; it may be the value when the
  dimension was placed.
- `check` finds the displayed length unit by trying each unit against the `KeyWords` text: the first
  u32 of `moLengthUserUnits_c` in `Config-<n>` is not SolidWorks' length unit enumeration. A
  parameter of unknown kind is compared both as a length and as an angle.

## SolidWorks attributes on the partition

SolidWorks keeps its own attribute definitions in the partition, read by `golf_xt` as any other.
Fields of pointer type are always empty, as the reference says of attributes. Those seen, with the
owners they are on:

| Definition                                                                                                                                          | Fields                     | Owners      | What is known                                          |
| --------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------- | ----------- | ------------------------------------------------------ |
| `FACE_ID_2001`                                                                                                                                      | pointer, pointer, int, int | FACE        | kind, feature id, time stamp, 0, entity id (above)     |
| `ATOM_ID_2001`                                                                                                                                      |                            | BODY        | the body identity `moCompSolidBody_c` colours refer to |
| `LAST_BODY_MODIFYING_FEATURE_ID`                                                                                                                    | pointer, int               | BODY        | a feature id                                           |
| `SWIMPLICITBODYNAME_ID_U`                                                                                                                           | unicode                    |             | a feature name such as `Boss-Extrude2`                 |
| `SW_INTERNAL_BODY_NAME`                                                                                                                             | char, char                 | BODY, FACE  | a GUID                                                 |
| `SWEntUnchanged`                                                                                                                                    | int                        | FACE        |                                                        |
| `BODY_MATCH`                                                                                                                                        | int                        | BODY        |                                                        |
| `BODY_SCALING_FACTOR`                                                                                                                               | 5 reals                    | BODY        |                                                        |
| `DOWNSTREAM_FACE_ID`                                                                                                                                | int, int, int              |             |                                                        |
| `FILLET_CORNER_FACE`, `FILLET_MUTUAL_FACE`                                                                                                          | int                        |             |                                                        |
| `ATOM_FACE_ID_2001`, `FACE_ID_2_2001`, `EDGE_PERM_ID_2001`, `EDGE_PERM_ID_2_2003`                                                                   | int arrays (11 or 3)       |             |                                                        |
| `BODY_`, `EDGE_`, `FACE_`, `VERTEX_AUTOMATION_2_2001`; `SURFACE_AUTOMATION_2001`                                                                    | pointer, int               | their types | usually empty                                          |
| `TexSplitFace`                                                                                                                                      | 3 vectors                  |             |                                                        |
| `BODY_RECIPE_2001`, `BODY_IN_LIGHTWEIGHT_PERM`, `ENT_TIME_STAMP_2001`, `GHOST_REF_BODY_ID_2001`, `SILHOUETTE_DATA_2001`, `SILHOUETTE_VTX_DATA_2001` |                            |             |                                                        |

Parasolid's system attributes appear too: colour (`SDL/TYSA_COLOUR`, `_COLOUR_2`), translucency,
density, name and `_BLEND_ID` (char and real, on B-surfaces).

## Other public descriptions of the format

KenM76/swformat (`docs/CARCHIVE.md`) describes the shared class and object map and the sketch
records of drawings (`Contents/Definition`), and warns that class tags are over-matched.

## Results on the corpus

Over the 313 `.sldprt` files of the corpus (`sw-features --summary`), November 2026:

| Check                                                                       | Result           |
| --------------------------------------------------------------------------- | ---------------- |
| Files read, files with a tree                                               | 313, 313         |
| Count after `Config-<n>` equal to `ResolvedFeatures`' u32 - 1               | 94 of 199        |
| `KeyWords` features with an id found in the tree                            | 10189 of 10568   |
| `KeyWords` dimensions shown by a parameter of the feature's record          | 4784 of 5801     |
| The same, by a parameter of that name anywhere in the tree                  | 5717 of 5801     |
| Sketches decoded (2015 and later have the layout)                           | 301 of 1179      |
| Profile lines whose length a straight partition edge has                    | 792 of 1266      |
| Profile arcs whose radius a partition circle has                            | 800 of 1328      |
| `moFR_c` feature ids that are ids of the tree                               | 114315 of 117117 |
| Partition faces whose `FACE_ID_2001` feature id is a tree id                | 18568 of 18568   |
| Faces whose (feature, stamp, entity) a `moFR_c` of the tree holds           | 8832 of 18568    |
| Records with a class name                                                   | 27630 of 44903   |
| Bytes of `ResolvedFeatures` in tags, names, headers, blocks, decoded fields | 14%              |

Releases 2006 and 2007 have no `KeyWords`; their trees come from `Config-<n>` alone. Not every
profile line or arc is an edge of the final body (later features cut them), so the edge checks are
lower bounds. On the 32 `.sldasm` files, 489 components were read, all with a rigid transform.

## Not decoded

Sketches before 2015 and splines and ellipses after; sketch relations; sketch planes; end
conditions, directions and flags of extrusions and cuts; fillet, chamfer, pattern, mirror, shell,
draft, sweep and loft parameters other than their named dimensions; hole wizard data; equations
(`moRelValue_c` text in `Config-<n>`); suppression; folder membership. Their bytes are kept in each
record's `raw` with its offset.

## Fuzzing

[golf_fuzz](../golf_fuzz/README.md)'s `sldprt` target reads changed corpus files with this crate and
fails on a panic or a read that does not finish:

```sh
buck2 run -m test oss//golf/crates/golf_fuzz:fuzz -- sldprt --seconds 120 --jobs 8
```
