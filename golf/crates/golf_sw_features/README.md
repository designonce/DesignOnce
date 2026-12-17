# golf_sw_features

Reading the feature tree (the operation history) of SolidWorks part and assembly files into data:
each feature's class, name, id and order, its parameters, the points, lines and arcs of its
sketches, the faces it names, the standard, size and thread of its Hole Wizard holes, its cosmetic
threads, and an assembly's components. It is for tools that rebuild a part as an editable script.
The format has no published description; everything here was read from files and checked against the
other sources of truth each file holds. This README says how sure each part is.

`read` takes a file's bytes; `from_extracted` takes what `golf_xt_extract::extract` read. Both
return a `Document`. `threads` gives only the threads of the active configuration's tapped holes and
cosmetic threads; `golf_xt_step` writes them on the part's faces. `check` compares the decoded data
with the file's own other sources and returns counts. `to_json` writes everything as JSON. The
example `sw-features` prints a file's tree, its JSON (`--json`), or one line of checks per file
(`--summary`, with `--files LIST` for a corpus). Use [the operation listing](#operation-listings) to
reconstruct a part. [Results by operation](#results-by-operation) include checks against its faces.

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

## Operation listings

Run the example on one part or give it a text file with one path per line.

```sh
buck2 run oss//golf/crates/golf_sw_features:example-sw-features -- --operations bracket.sldprt
buck2 run oss//golf/crates/golf_sw_features:example-sw-features -- --operation-summary --files parts.txt
```

In Rust, pass the result of `golf_xt_extract::extract` to `golf_sw_features::operation_listing`. The
returned `OperationListing` contains the listing in `text` and the per-operation totals in `counts`.
It uses the active configuration or the first available tree. An unreadable XT stream still permits
a listing from the archive. A tree without recognised operations gives an empty listing.

The initial `#` lines explain the conventions. Each subsequent line binds a sketch (`sk1`, ...) or a
modelling operation (`b1`, ...). The comment gives the original feature name. Body operations keep
their order in the feature stream. A sketch appears before its first use, even when the archive
stores it inside the feature that uses it. A shared sketch has one binding. `after` identifies the
preceding operation in the sequence. It does not specify which bodies to merge in a part with
several bodies.

Lengths are in millimetres and angles in degrees. Sketch coordinates are local to the frame. The
model position of `(u, v)` is `origin + u*x + v*y`. The normal `n` sets the positive extrusion
direction. Hole locations, axes and planes use model coordinates. The curve list can contain several
contours. Use the endpoints to connect the curves. For an arc, pass its center, start point and
signed `sweep` to `SketchCurve.arc`. A positive sweep goes counterclockwise. Sketch points and
sweeps keep ten decimal places so that the ends of adjacent curves meet.

- A value with no mark is decoded from the archive, `KeyWords` or an XT attribute. This includes
  fields whose layout the reader recognises by a signature. Some interpretations are still
  provisional.
- `[inferred from order]` marks a dependency from the sequence of records.
- `[inferred from faces]` marks a geometric estimate. `F29` is XT node 29 in the main stream.
  `b1.F29` refers to that face on the earlier operation `b1`. `faces=[]` means the reader found no
  matching faces. `faces=TODO` means it could not read the partition.
- `[faces suggest ...]` follows a decoded value and gives the face measurement when they disagree.
  Later operations can trim a face or remove part of a hole.
- `TODO` marks a missing value. Check these arguments and the disagreements before rewriting the
  sequence as a script.

### How to use the bindings in Golf

- Build the sketch from `profile`. For solid extrusions, `open_lines` lists loose lines that leave
  closed contours when you remove them. A literal `text` run gives the string, font, height and
  local anchor. When the sketch stores only outlines, use those curves for the engraving.
- Keep the end condition and its `limit`. For an earlier face, `limit_surface` gives its geometry
  where available. For a parallel plane, `limit_travel` measures from the start to the target. Use
  `signed_along_sketch_n` for a normal extrusion. For a selected axis, use `distance` in the
  direction that `along` specifies. A sloping target gives `travel_at_origin_only`. The distance
  varies across the profile. The unsigned `extent` measures the faces that remain.
- For a draft, select the wall with `before_normal` and `fixed_point`, or use the axis and radius in
  `before_cylinder`. The neutral plane stays fixed. Its normal defines `pull_dir`. Use
  `signed_angle` in Golf. A positive angle moves the wall into the material along the pull. A
  negative angle moves it out. For planes, `lean_dir` gives the lateral direction of this motion.
- A Hole Wizard binding has entry points in `at` and a drill direction in `dir`. Its second sketch
  uses radius and depth along that direction. For a blind hole, revolve the section about the depth
  axis and cut at each entry. Measure `depth_to_cylinder_end` and `depth_to_point` from the entry
  along `dir`. The included angle spans both sides of the tip. Only `tip_depth_beyond_cylinder`
  starts at the end of the cylinder. For other end conditions, apply the specified limit to the
  tool.
- Use the saved bore dimensions even if a standard fastener has different dimensions. For tapped
  holes, select the cylinder from each cut's `tool_faces()`. Opposite holes can share an axis. Use
  `part.thread` on each bore wall with the entry rim as the start. This keeps the drill diameter,
  point and thread depth.
- For feature mirrors and patterns, `repeat` gives the seed operations in order. Transform a copy of
  each cut tool before the Boolean cut. Keep its Boolean result under the name in `result`. A mirror
  gives the reflected drill entries and direction. Use the original drill section and thread.
- `edge_groups` groups the face pairs in `support_pairs` by their Golf selectors. For
  `shared(part, a, b, count=k)`, resolve both face sets with `part.resolve`. Select edges with one
  adjacent face in each set. Check the count against `k`. If more edges qualify, use the individual
  face pairs and their `support_surfaces` to narrow the selection. A later cut can split one
  original edge into several pieces.
- `face_colour` gives the default RGB values for the listed faces, from 0 to 1. `face_colours` lists
  exceptions or individual colours when only some faces have a colour.

The examples omit the initial key.

### A boss and a through cut

`R2BallBearing.SLDPRT`

```text
sk1 = sketch(plane=frame(origin=(0, 0, 0), x=(1, 0, 0), y=(0, 1, 0), n=(0, 0, 1)), profile=[circle((0, 0), r=4.7625)])  # "Sketch1"
b1 = extrude(sketch=sk1, end=blind, dir=+n, depth=3.96875, faces=[F29, F47, F56], face_colour=(0.780392, 0.376471, 0))  # "Extrude1"
sk2 = sketch(plane=frame(origin=(0, 0, 3.96875), x=(1, 0, 0), y=(0, 1, 0), n=(0, 0, 1)), profile=[circle((0, 0), r=1.5875)])  # "Sketch2"
b2 = cut(after=b1 [inferred from order], sketch=sk2, end=through_all, dir=-n, flip_side=false, extent=3.96875 [inferred from faces], faces=[F50], face_colour=(0.780392, 0.376471, 0))  # "Extrude2"
```

### A pin with both ends rounded

`Pin.SLDPRT`

```text
sk1 = sketch(plane=frame(origin=(0, 0, 0), x=(1, 0, 0), y=(0, 0, -1), n=(0, 1, 0)), profile=[circle((0, 0), r=10)])  # "Çizim1"
b1 = extrude(sketch=sk1, end=blind, dir=+n, depth=33, faces=[F30, F58, F61], face_colour=(0.792157, 0.819608, 0.933333))  # "Yükseklik-Ekstrüzyon1"
b2 = fillet(after=b1 [inferred from order], support_pair_count=2 [inferred from faces], edge_groups=shared(part, b1.end_faces(), b1.walls(), count=1) + shared(part, b1.start_faces(), b1.walls(), count=1) [inferred from faces], radius=1, support_pairs=[edge(b1.F30, b1.F58), edge(b1.F30, b1.F61)] [inferred from faces], support_surfaces=[b1.F30=cylinder(axis(point=(0, 33, 0), dir=(0, -1, 0)), radius=10), b1.F58=plane(point=(0, 0, 0), n=(0, 1, 0)), b1.F61=plane(point=(0, 33, 0), n=(0, 1, 0))] [inferred from faces], faces=[F32, F54], face_colour=(0.792157, 0.819608, 0.933333))  # "Radyus1"
```

### A revolution and a circular pattern

`Sfere Piccole.SLDPRT`

```text
sk1 = sketch(plane=frame(origin=(0, 0, 0), x=(1, 0, 0), y=(0, 1, 0), n=(0, 0, 1)), profile=[line((-14, -3.064192159), (-14, -7.064192159)), arc((-14, -7.064192159), (-14, -3.064192159), center=(-14, -5.064192159), sweep=180)])  # "Schizzo1"
b1 = revolve(sketch=sk1, axis=axis(point=(-14, -3.064192, 0), dir=(0, -1, 0)), end=blind, angle=360, faces=[F262], face_colour=(0.647059, 0.619608, 0.588235))  # "Rivoluzione3"
b2 = circular_pattern(after=b1 [inferred from order], seeds=[b1], count=14, axis=axis(point=(0, -7.814192, 0), dir=(0, 1, 0)), reverse=false, span=360, step=25.714286, repeat=[add_tool(b1)] [inferred from seeds], faces=[F35, F53, F71, F89, F107, F125, F143, F161, F179, F197, F215, F233, F250], face_colour=(0.647059, 0.619608, 0.588235))  # "RipetizioneCircolare1"
```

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
- When the part's header is in its own section (`Config-<n>-ModelHeader`, document version 11000,
  2018, and later) the part takes map entries with no tag (`CArchive::MapObject`): one for the
  header, and one for each object of the header's `moExtObjectList_c`, whose u16 count starts its
  body. Without the document version, the scanner adds one entry when the second class of
  `Config-<n>` is not `moHeader_c`. Older files have other untagged entries before `moNodeName_c`;
  the scanner takes `moNodeName_c`'s index from the references to it (the commonest top-bit u16
  between a new-class tag and a `CString`) and adds hidden entries before its declaration to give it
  that index.
- Once the map passes index `0x7ffe`, a tag is `ff 7f` and a u32: a class's with bit 31 set, else an
  object's. A count (`WriteCount`) is a u16; `ffff` then a u32; `ffffffff` then a u64.
- Strings are `ff fe ff`, a length in UTF-16 units (one byte; `ff` then u16; `ffff` then u32) and
  UTF-16LE. MFC's one-byte form is never written; the reader refuses it, so that a description does
  not read other bytes as text.
- Feature bodies are SolidWorks zlib blocks framed by their length, as `golf_xt_extract` reads them.

Exact reading. The `classes` module describes the fields of a class, in the order the class writes
them, with the `sw_class!` macro: a field's type, the document versions that write it, or a function
that reads it. With the writer's document version, `Config-<n>` and then `ResolvedFeatures` are read
with these descriptions as MFC reads them: each pointer field reads a tag, a new object is read by
its class's description, and the map grows as MFC's does. A partial description keeps the entries of
all fields it read. If a description fails, the reader drops the object's children and restarts at
its first field. The scanner continues with the resulting map.

The descriptions cover these parts of the archive.

- The part header, its external document references, appearances, units, component and display
  settings. The two section sizes check the field boundaries. The reader never skips a section to
  reach the next one.
- The part's body table, drawing standard, dimension and annotation styles, environment, views,
  marks and exploded view manager. The manager tells the reader whether a final word follows the
  top-level objects in `ResolvedFeatures`.
- Feature headers and folders, including the detail cabinet and history items. The reader also
  follows reference planes, the origin sketch, profile points and their handles, imported bodies,
  component references and persistent marks.

Object boundaries. A body has no length and its layout belongs to its class, so the scanner finds
objects by their tags. New-class tags are certain. An old-class tag is any u16 with bit 15 set whose
index the counted map holds as a class, with exceptions for the document class, feature time stamps
and doubles. For example, `62 80` in the double 0.008 in Telescopic Profile looks like a string
handle tag. The scanner checks both the last byte and the two bytes before it in plausible doubles.
A name tag followed by a UTF-16 string takes priority over an overlapping candidate. One wrong tag
shifts every later index, and later tags of shifted classes are then missed. The name objects anchor
the records whatever the count: when the two bytes before a name tag are a top-bit u16 the count did
not take, they are taken as the owner's tag and their index is made a class ("pinned"). The count is
checked where the file allows: the count after `Config-<n>` must be the u32 at the start of
`ResolvedFeatures` minus one.

Named objects. Seven bytes follow the name string. In `moICE_c`, the u16 at offset four often
identifies a boss (320) or a cut (458). The next fields are a flag byte, an i32 id and a u32. The id
also appears in `KeyWords` and the header log. From version 10000, a second `CString` follows. A
feature has a u16 and, from version 6000, a u32 before the input count. The u16 count precedes that
many object pointers. A pointer can introduce a sketch or refer to an earlier one.

Parameters (`moLengthParameter_c`, `moAngleParameter_c`): after the id, in 2011 and 2012 a u16 and
the f64 value; from 2013 to 2016 six bytes and the value; from 2017 a u16, a u16, a `CString`, a u16
and the value. A sketch dimension appears twice under one name; the second value is the one shown.

Sketches (`sgSketch`). The exact reader takes a u32 point count and reads each point's fields in
order. The projection pointer can introduce an external entity before the coordinates. Handles for
adjacent curves can take map indices before the curves themselves. The origin sketch has a separate
layout with one point and empty entity lists.

The sketch decoder searches for entity signatures, including those of older sketches, and the nearby
double 1.0. A curve has two endpoint indices, a profile flag, the double -1 and a type. Type 0
identifies a line. An arc also gives its sense and centre index. The listing recognises some
ellipses where four point indices replace the arc's -2 sentinels. It checks both diameters, their
perpendicularity and both curve endpoints. The document still lists these records in
`other_entities`. In a Hole Wizard position sketch, the first short after the coordinates
distinguishes drill locations (1) from reference points.

Face references. A face is named by an `...IdRep_c` object (`moEndFaceSurfIdRep_c` for end faces,
`moFromSktEntSurfIdRep_c` for faces swept from a sketch entity, `moFilletSurfIdRep_c`, ...) and the
`moFR_c` objects after it: u16 `0x010e`, the feature id, a time stamp, the entity id. On the
partition each face's `FACE_ID_2001` holds a kind (40, 74), the same feature id, the same time
stamp, 0 and the entity id.

Hole Wizard features (`moHoleWzd_c`). The feature's own data comes after its position and profile
sketches and its cosmetic threads (`moCosmeticThread_c`, named `Hole Thread<n>`), before the next
feature. The reader starts at a scanned solid body or component tag. It reads the selected bodies,
the optional `moPMarkRecord_c` id, counted lists of marks, the end condition and a double. Where the
scanner lost a surface class, the reader tries the possible numbers of surface indices. It requires
a unique boundary at the next field. It then reads `HoleWizardData` once at the resulting position.
A simple hole (Insert > Features > Hole > Simple, named `Hole<n>`) has the same block with family 5,
hole type 0 and empty standard, fastener, size and description; its diameter and depth are the
sketch's `Diameter` and `Depth` dimensions.

| Field                                        | Example                              | How sure                                                                                                                    |
| -------------------------------------------- | ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------- |
| `CString` diameter and depth dimension names | `Tap Drill Dia.`, `Tap Drill Depth`  | Sure: the names of the profile sketch's dimensions in `KeyWords`                                                            |
| u32 hole type                                | 243 blind tapped, 254 tapped through | Likely: 243 and 254 only with family 3 and `Tap Drill` or `Thru Tap Drill` names; 220, 230 plain, 200 to 212 cbore, 234 csk |
| u32 family                                   | 0 plain, 1 cbore, 2 csk, 3 tapped    | Likely: follows the fastener type and the feature's default name                                                            |
| u32                                          | 3 for inch standards, 0 for metric   | Guess: a standard index or unit system                                                                                      |
| `CString` standard, fastener type, size      | `ANSI Inch`, `Tapped hole`, `3/8-16` | Sure: SolidWorks' own names; the size starts the description and the default feature name                                   |
| f64 0                                        | 1 through, 0 blind                   | Likely: 1 on the one tapped hole through the part, and on drills                                                            |
| f64 1                                        | 0.3125                               | Sure: the tap drill diameter, in the standard's unit; equal to the sketch's diameter dimension on 20 of 20 tapped holes     |
| f64 2                                        | 0, 1 or 2                            | Guess: the cosmetic thread option; 0 only on the one tapped hole without cosmetic threads                                   |
| f64 3                                        | 0.0254                               | Likely: the thread depth in metres when the hole was made; the cosmetic threads' `D1` on 70 of 103 (below)                  |
| f64 4, `CString`, two u32                    | 0, empty                             |                                                                                                                             |
| `CString` description                        | `3/8-16 Tapped Hole`                 | Sure: the feature's default name without its number                                                                         |
| `CString` thread                             | `3/8-16 UNC`, `4-40 UNC`, `M6x1.0`   | Sure on tapped holes: its major diameter is the cosmetic threads' `D2` on 69 of 73; other holes keep the last thread chosen |

A numbered size keeps its `#` (`#4-40`) and its thread does not (`4-40 UNC`);
`HoleWizard::designation` gives it back. cadmpeg (`cadmpeg-codec-sldprt` 0.6.12, `holewzd`) reads
the same fields in the same order. It keeps the standard, type, size and description and the f64
before the block, and skips the dimension names, the three u32, the five f64 and the thread.

The block keeps the thread depth the hole was made with. A cosmetic thread edited later changes its
own data and `D1`, not the block. Of the 103 cosmetic threads of blind tapped holes with a `D1`, the
block's depth differs on 33, in 7 files. In each the bore says the cosmetic thread is the one the
model has:

| Hole                | Block    | Cosmetic threads     | Bore (XT)  |
| ------------------- | -------- | -------------------- | ---------- |
| `#8-32`, 4 threads  | 0.4 in   | 0.24754 in           | 0.37254 in |
| `M16`, 6 threads    | 32 mm    | 27 mm                | 27 mm      |
| `M8x1.25`, 2        | 16.75 mm | 18 mm                | 18 mm      |
| `M16`, 1            | 18 mm    | 20 mm                | 20 mm      |
| `M6`, 3             | 14 mm    | 15 mm                | 15 mm      |
| `M10`, 1            | 7.5 mm   | 8.5 mm               | 9 mm       |
| `M4x0.7`, 12 (NIST) | 6 mm     | `through`, or 0 long | 6 mm       |

Two blocks are deeper than their bores, so they cannot be what SolidWorks builds; no cosmetic thread
is longer than its bore. `HoleThread::length` is therefore the length the hole's cosmetic threads
give when those that have one agree (`HoleWizard::modelled_thread_length`), else the block's. A
blind cosmetic thread of length 0 has no length: in the `#2-56` hole of the first file its four
threads are blind with length 0 and no description, and the block's 0.25 in fits its 0.31 in bore.
cadmpeg takes `through` where `D1` is absent or 0, so it gives that hole a thread through the part.

## Cosmetic threads

A cosmetic thread feature (`moCosmeticThread_c`; `moDerivedCosmeticThread_c` for a pattern's or
mirror's copy; `moCThreadInstanceId_c` in 2014 files) owns a `moCThreadData_c` object, the first
between the feature and the next record with an id whose tag names that class and whose fields read.
Where the map's count is wrong, no tag names it, and the fields are read after each byte with bit 7
set or after the class's name. The description is `ThreadData`:

| Field                                 | Example                | How sure                                                                                   |
| ------------------------------------- | ---------------------- | ------------------------------------------------------------------------------------------ |
| u32 1, u32 0 or 1, u32 0              |                        |                                                                                            |
| u8 end                                | 0 blind, 1 through     | Sure: blind exactly when `KeyWords` has a length dimension, on 340 of 340; 2 is up to next |
| f64 thread depth                      | 0.00079375             | Sure: with the radius, gives the `<MOD-DIAM>` dimension on 329 of 340 (below)              |
| f64 length                            | 0.0254                 | Sure: shown by the length dimension on 141 of 151 blind threads; 0 when not blind          |
| f64                                   | 0.006                  |                                                                                            |
| u8 side, 3 bytes                      | 1 internal, 0 external | Sure: a shaft's thread shows its minor diameter, a hole's its major                        |
| f64 face length; 2 points             |                        | Likely: the cylinder's length, and points on its start edge and at its other end           |
| point start, the same point again     | `[0.008, 0, 0]`        | Likely: on the cylinder's axis, at the end the thread starts from                          |
| unit vector direction                 | `[-1, 0, 0]`           | Likely: along the axis, the way the thread runs                                            |
| f64 radius                            | 0.002                  | Sure: the cylinder's radius on the XT faces it is placed on                                |
| `CString`s standard, type, size, text | `ISO`, `M12`           | Sure: SolidWorks' names, an i32 between each two; may be empty                             |

The strings follow the radius, twelve bytes, four bytes of type code, five f64 and a u32 count of
instances, then a u32 (two more f64 follow when it is 1), an f64, and a flag byte followed by four
f64 when it is 1, else one. Where the count is not 0 the instances' data follows, which is not
described, and the strings are left empty. Files of document version 12000 (2019) and later write a
`CString` between the size's i32 and the description, 14000 (2021) and later 32 bytes after it, and
15000 (2022) and later a u32 after those. Among the descriptions after these is
`M1.6 Filetages mécaniques` in the five configurations of `CHC.SLDPRT` that have streams.

The `<MOD-DIAM>` dimension is the major diameter (twice the radius and the thread depth) of a hole's
thread and the minor diameter of a shaft's. The 11 threads whose dimensions differ from the data are
all in Toolbox fasteners (`ThreadCosmetic`), whose data still holds the template's size: `bhcs-M3`
has a radius of 8 mm and a length of 28 mm. Their radius matches no face, so `golf_xt_step` leaves
them unplaced. `CosmeticThread::designation` is the size when there is a standard. A thread with no
standard gets the designation of the tapped hole whose faces it names (a pattern's copy) or, when
its major diameter is a whole tenth of a millimetre and its thread depth is the ISO 68-1 depth of an
ISO 261 pitch to three decimals, `M<d>x<p>` (`metric_designation`, a guess). On the corpus that
guess names one thread: the 2025 `Thread1` of a MISUMI catalogue part in NIST's task board CAD
(`RSCB4-8`), 4 mm external with a minor diameter of 3.242 mm, `M4x0.7`, 8 mm long, which the XT
shaft (4 mm, 8 mm long) confirms. cadmpeg reads cosmetic threads only from `D1` and `D2`, with no
side, standard or size.

## Choices and what was ruled out

- `partition` reads only the part's main stream (`golf_xt_extract`'s `main_stream`). A part whose
  bodies are in several feature body streams gets the attributes of the first only.
- Field references to earlier objects (u16 indices with bit 15 clear) are followed only by the exact
  reader, in described objects. The scanner cannot tell them from other u16s.
- Only the configurations `KeyWords` lists are read. `CHC.SLDPRT` has streams for 84 configuration
  ids and lists 208, five of which have streams; the others are left by earlier saves.
- Rejecting every old-class candidate that some plausible double covers, not only those whose low
  byte ends one, loses so many real tags that almost no section keeps an exact count.
- For a reference to an existing object, the reader accepts only an earlier sketch. A shifted map
  can otherwise select a later record. The listing also recognises a new object that starts inside
  an unfinished input list.
- The i32 before each 64-byte sketch record head is the id of the record after it. Read as the
  previous record's trailing id, the points' line-handle lists and the entity ids of the faces swept
  from the sketch's lines no longer match.
- Of a sketch dimension's two values, the first is not the one shown; it may be the value when the
  dimension was placed.
- A counted class is dropped where the records with new-class tags give the record's `KeyWords`
  element and type only other classes; `Keywords` then names it when they give one. The count can
  drift inside `ResolvedFeatures` even where it is confirmed at the section's start: in
  `CHC.SLDPRT`'s first configuration, the hexagon sketch's `sgLineHandle` tags hold index 642, where
  the count has 624, and the extrusion `HAUTEUR_6PANS`'s tag holds 550, which the count gives
  `moCosmeticThread_c`. Over the 1320 files, the rule cuts the records whose counted class differs
  from another's of the same element and type from 595 to 233; 239 more records are sketches, 122
  more sketches decode and 135 more profile lines lie on edges.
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

In December 2026, `sw-features --summary` checked 1320 part files. Each row below counts one
configuration per file, the active one or the first available. A stream counts as complete only if
the descriptions read every byte. The two streams can finish independently.

| Release | Files | Config complete | ResolvedFeatures complete | Map matches | Maps checked |
| ------- | ----: | --------------: | ------------------------: | ----------: | -----------: |
| Unknown |    26 |               0 |                         0 |           0 |            0 |
| 2006    |     3 |               0 |                         0 |           0 |            0 |
| 2007    |     2 |               0 |                         0 |           0 |            0 |
| 2009    |     8 |               0 |                         0 |           0 |            0 |
| 2010    |     8 |               0 |                         0 |           0 |            0 |
| 2011    |    28 |              21 |                        15 |           0 |            0 |
| 2012    |    57 |              14 |                         1 |           0 |            0 |
| 2013    |   179 |              97 |                         9 |           0 |            0 |
| 2014    |    87 |              33 |                         8 |           0 |            0 |
| 2015    |    81 |              26 |                        21 |          75 |           81 |
| 2016    |   154 |              72 |                        16 |         121 |          154 |
| 2017    |   257 |             103 |                        80 |         250 |          257 |
| 2018    |   164 |              72 |                         5 |         117 |          164 |
| 2019    |   137 |              74 |                        26 |          91 |          137 |
| 2020    |     6 |               4 |                         0 |           5 |            6 |
| 2021    |    62 |              21 |                         4 |          45 |           62 |
| 2022    |     5 |               0 |                         0 |           2 |            5 |
| 2023    |    32 |               0 |                         0 |          15 |           32 |
| 2024    |     5 |               0 |                         1 |           4 |            4 |
| 2025    |    19 |               0 |                         6 |          16 |           19 |
| Total   |  1320 |             537 |                       192 |         741 |          921 |

The map check includes the null entry at index zero. It compares the next index after `Config-<n>`
with the leading u32 of `ResolvedFeatures`. The previous reader matched 420 files. The scanner still
contributes to this count when the exact reader stops early. All 372 complete configurations with a
leading index in the next stream match it. Both streams read to the end in 44 files. Of the 1320
files, 1272 have a readable `ResolvedFeatures` header.

Compared with the previous reader, 322 files gained a map match and one lost it
(`BRAKE SHOE.SLDPRT`). In Telescopic Profile, the next index is now 209, as the file specifies. The
check for dimensions on their owning features gives 14 more matches. The check for the same name
anywhere in the tree gives seven fewer.

| Independent check                                  | Matches | Checked |
| -------------------------------------------------- | ------: | ------: |
| Feature ids in `KeyWords`                          |   59713 |   61566 |
| Dimensions on their owning feature                 |   26901 |   34804 |
| Dimensions anywhere in the tree                    |   33806 |   34804 |
| Sketch line lengths on XT edges                    |   15822 |   36241 |
| Sketch arc radii on XT circles                     |   12491 |   16030 |
| XT face feature ids in the tree                    |  294339 |  295266 |
| XT faces with a matching feature, stamp and entity |  105342 |  295266 |
| Hole Wizard blocks                                 |     358 |     358 |
| Tap drills with a sketch diameter                  |      73 |      73 |
| Cosmetic thread blocks                             |     341 |     342 |

Later features can cut a profile edge, so the geometry checks give lower bounds. The part corpus has
no independent check for the meaning of many option words. On the separate set of 32 assemblies, the
previous check found 489 components with rigid transforms.

The 358 Hole Wizard features are in 142 files of releases 2006 to 2025, 22 of them simple holes; the
85 tapped holes are in 52 files of releases 2014 to 2022. The 342 cosmetic thread features are in
109 files of releases 2006 to 2025. The one whose data does not read, in a 2013 Toolbox nut, has no
`moCThreadData_c` in its range. Of the 92 outside Hole Wizard features (51 files), 53 are external
and 39 internal; 44 have a standard and size (`M8` to `M18`, `M10x1.5`, `G1/8` to `G7/8`), 25 are
pattern copies of tapped holes' threads, 1 is named by the metric guess and 22 have no designation.
`golf_xt_step` places 75 of 89 of them (one file did not convert within a minute): the other 14 are
the 11 Toolbox threads and 3 pattern copies whose start is not on a bore's axis. golf's STEP reader
then refuses 1 of the 75 whose size does not fit its cylinder: an M5 thread on a 4 mm hole in
`leveling-wheel.SLDPRT`, below M5's 4.134 mm minor diameter. Bolts, studs and screws named `M8`,
`M12`, `M14` and `M18` get that size, external, except a `DIN 6914 M12` bolt whose Toolbox data says
`M14`.

## Results by operation

On the same 1320 parts, `--operation-summary` counted features as the reader constructed each
binding. Of the 1300 nonempty listings, 1298 include body operations and two contain only sketches.
Twenty files had no recognised operations. One contains a graphics mesh. The other 19 yielded only
reference geometry, folders or display settings.

**Emitted** counts each feature once. A ten-position hole counts as one hole. Its position and
profile sketches count separately. **Complete** means every argument on that binding has a value. A
referenced sketch can have its own `TODO`. A disagreement still has a decoded value. Completeness
measures coverage of the listed arguments. It does not guarantee a successful rebuild.

**Compared** counts values with both a decoded value and a measurement from the feature's faces.
**Agreed** counts matching pairs. A zero in both columns means there was no independent check. A
hole location set counts as one value. Each checked sketch curve contributes one length or radius.
The reader compares lengths and angles at six decimal places in the listing's units. It compares
axes as lines and planes by parallel normals and offset. Those tests allow a difference of 0.0001 mm
in position and 1e-9 in the absolute dot product of unit directions.

| Operation          | Emitted | Complete | Agreed | Compared |
| ------------------ | ------: | -------: | -----: | -------: |
| `sketch`           |    8658 |     6325 |  14827 |    18340 |
| `import`           |    5428 |        0 |      0 |        0 |
| `cut`              |    2437 |     2236 |   2645 |     3187 |
| `extrude`          |    2394 |     2116 |   3412 |     3658 |
| `fillet`           |    1974 |     1187 |   1673 |     1722 |
| `chamfer`          |     541 |      359 |    753 |      814 |
| `other`            |     483 |        0 |      0 |        0 |
| `revolve`          |     427 |      413 |    652 |      686 |
| `boundary`         |     417 |        0 |      0 |        0 |
| `mirror`           |     395 |      308 |    243 |      276 |
| `hole`             |     358 |      309 |    934 |      992 |
| `circular_pattern` |     244 |      187 |    637 |      647 |
| `revolve_cut`      |     231 |      216 |    303 |      318 |
| `sweep_cut`        |     185 |        0 |      0 |        0 |
| `linear_pattern`   |     184 |      128 |    470 |      518 |
| `combine`          |     129 |        0 |      0 |        0 |
| `move_copy`        |     117 |        0 |      0 |        0 |
| `offset_surface`   |     106 |        0 |      0 |        0 |
| `extruded_surface` |      92 |        0 |      0 |        0 |
| `draft`            |      67 |       27 |      0 |        0 |
| `sweep`            |      63 |        0 |      0 |        0 |
| `loft`             |      59 |        0 |      0 |        0 |
| `thicken`          |      49 |        0 |      0 |        0 |
| `shell`            |      45 |        0 |     33 |       34 |
| `loft_cut`         |      42 |        0 |      0 |        0 |
| `scale`            |      36 |        0 |      0 |        0 |
| Total              |   25161 |    13811 |  26582 |    31192 |

### How the listing checks the values

The reader groups faces by the feature id in `FACE_ID_2001`. It lists a merged face under each owner
and excludes shared outlines from boundary measurements. A shared end plane still locates the cap.
Later cuts, fillets and scales can change the measurements. A surviving wall gives no proof that the
user selected `through_all`.

- **Sketches.** For a single sketch on an extrusion, the reader matches its lines and arcs to planar
  and cylindrical walls. It checks the supporting plane or axis before comparing the length or
  radius. Entity ids resolve ambiguous matches. These checks use a narrower set of faces than
  `--summary`, which searches the entire partition for an equal length or radius. When the sketch is
  missing, 47 profiles can be inferred from whole circles and closed chains of straight walls. Open
  chains remain under `surviving_sections`.
- **Bosses and cuts.** The `moEndSpec_c` flags give the number of directions, side flip and reverse
  setting. The next two codes give the end conditions. The reader projects end planes or wall
  boundaries onto the sketch normal. It checks travel from the start plane. For an offset start, the
  start cap or a unique matching rim identifies the side of the sketch. If both are missing, the
  reader can trace a blind depth back from the oriented end cap. A mid-plane extrusion starts
  halfway between its caps. For two blind ends, the second depth locates the start from the second
  cap. The reader reports a measured `extent` separately for a through cut. It uses the saved
  Parasolid `node_id` to resolve a surface limit to an earlier face. Sloped planes and cones give
  the draft angle and taper direction.
- **Drafts.** The reader matches the feature, timestamp and entity in each reference to an earlier
  wall. It keeps walls whose slope agrees with the specified angle. For a planar wall, it projects
  the outward normal onto the neutral plane to estimate the original normal.
- **Revolutions.** The axis precedes `moRevEndSpec_c`. The reader checks it against surfaces of
  revolution. It sums the arcs on each coaxial rim and uses the largest surviving sweep. For two
  directions it checks the sum of the angles.
- **Fillets and chamfers.** Adjacent support faces identify an edge that the operation removed.
  Cylinder, sphere, torus and blend radii check constant fillets. For a bevel, the reader measures
  the legs on perpendicular planes or at a cone. It uses the saved angle or distance order to
  identify the reference leg. `reference_sides` follows the order of `support_pairs`.
- **Holes.** The smallest bore cylinders give the drill diameter, locations, direction and extent.
  Larger cylinders and cones give counterbore and countersink dimensions. A cone with an apex gives
  the drill angle. For an up-to-surface hole, the reader checks for a common plane at the exit rims.
  Thread depth uses the modelled cosmetic thread where available.
- **Patterns and mirrors.** A copy's face identity includes the original identity. Matching these
  identities gives the seed bindings. The highest copy index checks the count. Surface origins give
  translations, rotations and mirror planes. A gap in the indices can mean a skipped instance or a
  later removal. Shell identities also name the original face, which allows a thickness check.

## Not decoded

The reader stops in `moPart_c` in 663 configurations. Common causes include additional appearances,
named references and drawing standards from document version 15000. In `ResolvedFeatures`, 722
streams stop in `sgSketch`, usually at the curve list after the points. Another 34 stop in
`sgExtEnt_c` and 30 in `moCutListFolder_c`. Other gaps include nonempty relation lists and sketch
blocks. The scanner searches the remaining bytes for tags and framed blocks. The reader still infers
the name class from repeated tags. The cosmetic thread decoder can try candidate offsets when the
map loses a thread data tag.

The reader cannot reliably distinguish a suppressed operation from one whose faces were all removed.
The listing retains recognised features in either case. It reads only the main XT stream. Missing
bodies, later edits and incomplete archives can leave face selections unresolved.

Other gaps include 3D sketch frames, splines, sketch relations, equations, selected contours, thin
wall sides, variable fillet stations and shell openings. Imported bodies still need their geometry.
Sweeps, lofts and several surface operations retain some named dimensions but lack a full
definition. The meanings of the double before the hole block and the double after the thread length
remain uncertain. Pattern copies can lack thread endpoints. Each record keeps its bytes and offset.

## Fuzzing

[golf_fuzz](../golf_fuzz/README.md)'s `sldprt` target reads changed corpus files with this crate and
fails on a panic or a read that does not finish:

```sh
buck2 run -m test oss//golf/crates/golf_fuzz:fuzz -- sldprt --seconds 120 --jobs 8
```
