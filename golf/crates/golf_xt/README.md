# golf_xt

Reading Parasolid XT transmit files (`.x_t` text, `.x_b` binary, and the XT streams inside native
CAD files) as generic nodes described by the file's schema. It uses no Parasolid library.

The reader was written from the facts in Siemens' _Parasolid XT Format Reference_: the October 2006
edition, and the July 2022 edition (Parasolid V35), of which a PDF copy is public. Only facts were
taken from them: node types, field names, field types, pointer classes, field order and the rules
for reading the values. No text of either edition is reproduced here, and real files were used to
check the facts. Parasolid is a trademark of Siemens Industry Software Inc. golf is not affiliated
with Siemens.

An `XtFile` holds the header, the definition (`NodeDef`) of each node type the file uses, and every
node by its index, with one `Value` per transmitted field. Nothing is interpreted: a typed model of
topology and geometry is built on top of this.

`golf_xt` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. To read XT
files into golf parts, use `golf::xt_io`; this crate reads the nodes themselves. API documentation:
[docs.rs/golf_xt](https://docs.rs/golf_xt).

## Example

```rust
use golf_xt::XtFile;
use golf_xt::model::Model;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("bracket.x_t")?;
    let file = XtFile::parse(&bytes)?;
    let radii: Vec<_> = file.nodes_named("CIRCLE").map(|circle| circle.real("radius")).collect();
    println!("circle radii: {radii:?}");
    let model = Model::build(&file);
    println!("{} faces", model.faces().count());
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## Format notes

Where the reference is silent, or real files contradict it, the reader follows the files:

| Subject                              | Reference                                | Files, and what the reader does                                                                                                                     |
| ------------------------------------ | ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `?` in text                          | numbers are followed by a space          | `?` is not (`?13 0 14`); it is accepted with or without one. Characters and logicals have none either, so `+0` is a sense then the number 0         |
| Unset interval or box in text        | one `?` stands for an unset vector       | one `?` also stands for an unset interval or box (`??` for two intervals)                                                                           |
| Header of a three-part schema name   | the node-type count is inserted after it | `SCH_<version>_<schema>_<base>` is followed by the node-type count (a short), then the user field size, in text and binary                          |
| Edit sequence of an embedded type    | silent on fields left over               | base fields left when `Z` ends the sequence are dropped; a moved field is written as `I`, with its old place dropped                                |
| Pointer class in a field description | a node class                             | a node class (1000 and up) or a node type code (`12`, BODY)                                                                                         |
| User field                           | after nodes visible at the PK interface  | after every node, INT_VALUES, REAL_VALUES and ATTRIB_DEF included                                                                                   |
| Text escapes                         | `\n` is CR and `\r` LF                   | read as LF and CR, their usual meaning; no file seen has either                                                                                     |
| Bare binary (`B`)                    | a 2-byte modeller version length         | 4 bytes, in the writer's byte order; the reader takes the order that gives a length below 65536, and reads the rest as neutral binary in that order |
| `PS` not followed by `\0\0`          | not described                            | refused as unsupported rather than read as a guessed variant                                                                                        |
| ATTRIB_DEF `legal_owners`            | 13 in the example                        | 14 in files with schema 11004, 12006 and 13006; 13 in 9008 and 10004                                                                                |
| Bytes after the terminator           | none                                     | NX part streams have 12 to 30; kept as `TrailingData`                                                                                               |

Text lines are 80 characters in every file seen, cut anywhere, inside numbers and strings included;
a line never ends with the separating space, which starts the next line.

Deltas. A deltas stream starts with node types 3 and 4, which `SCH_13006` has and the reference does
not document; files write them as unchanged from the base. Their layouts were inferred from their
bytes: type 3 is a pointer and an integer; type 4 is four pointers, four integers, a byte (0 in
every file seen) and an integer. Their names are unknown, so the reader calls them `TYPE_3` and
`TYPE_4` with fields `p1`, `d1`, and so on. Type 3's integer is close to type 4's last one, perhaps
a mark or a node count. Their pointers have no flag byte; the flag byte after a pointer of a
documented type is 1 in every file seen, null pointers included. Nothing applies the deltas to roll
a partition back to an earlier mark.

## Schemas

`src/sch_13006.rs` is the base schema, with the node types and fields taken from the tables of the
reference, with these differences, each needed by files: BODY has `nom_geom_state`, which the
reference's field table lists but its C struct omits; ELLIPSE has `sense`, which all curves share;
node type 163 is HELIX_SU_FORM and 184 HELIX_CU_FORM, the reverse of the 2006 reference's table and
as the 2022 reference has them.

`src/schemas/sch_<n>.txt` are other schemas, as the node types that differ from `SCH_13006`, in the
reference's schema file format. Those marked `@generated` come from the schemas files of that
version embed (`xt-dump --harvest`); the others are written from files that read only with them, and
say which. `sch_13006_undocumented.txt` holds node types the base schema has but the reference does
not document, as deltas files use them, inferred from those files. `sch_documented.txt` holds node
types the July 2022 reference documents that a known schema may lack (PART_XMT_BLOCK, 176).

The schemas written from files, and why. Each is the smallest change that makes every file of that
schema read to its terminator with consistent pointers:

| Schema | Written by                                              | Differences from `SCH_13006`                                                                                                                                                                                  |
| ------ | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 9008   | Solid Edge (Parasolid 9.0)                              | BODY without `nom_geom_state`; FIN without `attributes_groups`; ATTRIB_DEF without `field_names`, with 13 `legal_owners`; NURBS_CURVE, NURBS_SURF and CHART counts as shorts; CURVE_DATA with only `self_int` |
| 10004  | SolidWorks 98, Pro/ENGINEER (which always writes 10004) | FIN, ATTRIB_DEF and CURVE_DATA as in 9008; BODY keeps `nom_geom_state`. Whether its NURBS counts are shorts cannot be told from text files                                                                    |
| 11004  | SolidWorks 99, HOOPS Exchange                           | ATTRIB_DEF without `field_names`                                                                                                                                                                              |
| 12006  | CAD Exchanger; golf_test_data's sheet annulus           | ATTRIB_DEF without `field_names`                                                                                                                                                                              |
| 14000  | one file                                                | LIST in the order 20000 embeds                                                                                                                                                                                |
| 16004  | Unigraphics                                             | LIST in the order 20000 embeds, without `size_of_entry`                                                                                                                                                       |

A schema number names one schema: every file that embeds a given number agrees with the others.
Files of a number the crate has no table for (12103, for one) read with `SCH_13006` and keep the
`UnknownSchema` issue, even when they read to the terminator, since nothing confirms the node types
they do not use.

## Model

`golf_xt::model::Model::build` turns an `XtFile` into typed topology (bodies, regions, shells,
faces, loops, fins, edges, vertices, assemblies, instances) and geometry (every curve and surface
type of the reference, points, transforms), keyed by node index, with traversal both ways,
attributes, evaluation and projection. `golf_xt::model::consistency::check` measures how well the
geometry agrees with the topology.

### Conventions read from files

These hold in every file checked; the model relies on them.

- TRANSFORM's `rotation_matrix` is stored by rows and acts on column vectors: `x' = (R x + t) s`. An
  instance's STEP placement has R's third column as its axis and R's first column as its reference
  direction.
- Periodic B-curves store the full expanded knot vector: the multiplicities sum to
  `n_vertices + degree + 1`, the curve runs from knot `degree` to knot `n_vertices` in the expanded
  vector, and the period is that length. Most do not repeat their first `degree` vertices at the
  end; all close at the end of the range. Some are only tangent-continuous in direction at the seam,
  with different derivative lengths, which the reference allows.
- Knot, multiplicity and control point arrays can be longer than the counts in the NURBS node (the
  rest is padding). The model takes the counted prefix and leaves the raw node unchanged.
- A tolerant edge's fin curves are TRIMMED_CURVEs on SP_CURVEs that start at their fin's start
  vertex: `point_1` and `parm_1` are at the fin's start, not the edge's.
- A TRIMMED_CURVE runs from `parm_1` to `parm_2` (parameters of its basis), reversed when its own
  sense is negative. A closed edge on a curve that is not periodic spans the whole curve, or the
  trimmed range of a TRIMMED_CURVE. A tolerant ring edge's fin curve can encode one full turn as a
  trim from `parm_1` to `parm_1` minus a period on a basis of negative sense; the model reads it so
  only when the surface is periodic, the 3D ends coincide and both trim points agree within the
  ring's tolerance.
- A face's normal is the natural normal times the surface's sense times the face's sense. Natural
  normals (`du x dv` of the reference's formulas): a cone's points away from its axis, on the half
  where `r + v tan a >= 0` (the reference's sentence that the axis points away from the half in use
  is wrong as well as its formula); a torus's points away from the tube's centre circle, as STEP's
  TOROIDAL_SURFACE does; a spun surface has `u` along the profile and `v` round the axis, so its
  normal is the opposite of STEP's SURFACE_OF_REVOLUTION, which swaps them. An offset's sense equals
  its base's in every file, as the reference requires; the model uses the base's.
- Blends have constant radius (`|range[0]| = |range[1]|`). Parasolid writes the offset of a blend as
  a blend of radius `r + d` on the same spine, so a blend can be the support of another, and the
  chart points of such spines lie outside the inner blend's `v` in `[0, 1]`: the model evaluates and
  projects a blend round the whole circle. A cliff-edge blend (`blend_type` `E`) has as a support a
  rolling-ball blend of range `[0, 0]`, which is its spine (reference 5.2.2.6).
- Where a support curves more tightly than the ball (a concave fillet smaller than the ball), the
  ball's centre lies on that support and the nearest point is not the foot. The foot is then where
  the normal line through the centre meets the support with the support's offset by `range`, along
  normal times surface sense, holding the centre; the opposite sign puts the centre `r` from the
  support.
- An intersection's terminator before its first chart point takes its parameter from the chart's
  rule run backwards: `t = t_0 - C f`, with `f = f_0 cos(a) / cos(b)`. The reference gives only the
  end case; the trimmed curves on such intersections agree with this to the digits written.
- An INTERSECTION whose surface is a BLEND_BOUND, whose shape the reference does not define, is the
  blend's boundary on its supporting surface `surface[1 - boundary]`: the blend at `v = 0` for
  `surface[0]`, `v = 1` for `surface[1]`.
- The extension of an offset's base beyond its range is linear: further out the B-spline's end
  polynomial misses chart points that the tangent extension holds to 1e-10 m. It is not limited by
  SURFACE_DATA's extended ranges, and the offset's domain stays its base's. It is shown only for
  B_SURFACE bases and SWEPT_SURF bases with B-curve sections, on offsets that carry no face and
  serve as sides of intersections.
- Every body chained from a partition's WORLD has `state` 1, and nothing in a partition marks a body
  as not live: `Partition::bodies` are the partition's bodies at its current mark.

### Choices where the reference does not decide

- Projection onto a B-surface starts from the Greville parameters of the 6 control points nearest
  the point. A uniform grid of starts misses narrow features of ruled surfaces with many control
  points.
- Projection onto a blend projects onto its spine, since the nearest point of a tube lies in the
  spine's normal plane through the point, and takes the angle round the ball there. Secant steps on
  `(p - C(u)) . C'(u)` follow the spine's nearest-point refinement, which converges slowly when the
  ball's radius is near the spine's radius of curvature; not at a nonperiodic spine's end, where the
  nearest point is the end. Projecting with the blend's own evaluation, which itself projects onto
  both supports, takes minutes per edge on files with many blends.
- `dR/du` of a blend is a central difference, one-sided where one side cannot be evaluated. Feet are
  cached along the spine and serve as starts.
- `face_integrals` samples each edge uniformly in its parameter: the larger of the requested count
  and four times the knot spans of a B-curve basis, or twice the chart points of an intersection, up
  to 4096 points; trimmed curves, SP-curves and tolerant fin curves follow their basis. On a surface
  periodic in both directions it integrates along the direction the loops wrap in, so a band's area
  is positive by construction and its orientation shows only in its solid's volume.

### Known gaps

- The blend `v` convention in [CONTRACT.md](CONTRACT.md) is the reverse of both references. It was
  chosen because faces, loops and senses agree with it everywhere they are checked; only the side of
  the normal depends on it, so whether the files or the reference's wording differ is not known.
- The derivative of an intersection between chart points is approximate (the tangent over the
  parameter's rate along the chord); between the chart's end and a terminator it is the chord over
  the parameter span.
- Blend evaluation projects the ball's centre onto both supports, and a spine that is an
  intersection with blends or offsets nests these projections; edge points on curves nested three to
  five levels deep take 0.1 to 1 s each.
- Near a terminator, blend projection can return a parameter whose point is up to about 0.5 um from
  the given point although the surface passes through it.
- On some offsets of swept surfaces, the first chart point of an intersection stays far from the
  offset after extension, and the following points, projected from its parameters, inherit the
  error.
- Spun surfaces are rare in files; their normal's reversal against STEP rests on the two definitions
  and few comparisons.
- `face_integrals` gives `Wrapping` for loops that wrap in both directions and for one wrapping loop
  on a surface without a pole.
- MESH, POLYLINE and LATTICE nodes are `Unknown` geometry; the model does not read them.

## xt-dump

`buck2 run oss//golf/crates/golf_xt:example-xt-dump -- [OPTIONS] FILE...` prints each file's header,
whether every node was read, and the number of nodes of each type. `--nodes` adds every node,
`--check` the pointer check, `--attributes` the attribute definitions by name with their attributes
counted by owner type, `--schema` the definitions that differ from the base, `--deltas` the sections
of a deltas file. `--summary` prints one line per file, and `--harvest DIR` writes the schemas
embedded files give.

## xt-check

`buck2 run -m release oss//golf/crates/golf_xt:example-xt-check -- [--list FILE] [--files] [--detail] [--seconds N] [--worst N] [--integral-samples N] [FILE...]`
runs `consistency::check` on each file and prints the fraction of measurements within tolerance, by
measure, geometry type and producer, with the worst cases. `--list` reads lines of `kind`, `name`,
`producer`, `path` separated by tabs; `--seconds` limits the time spent on each file, checked
between samples, so one slow sample can overrun it. `--worst` sets how many worst cases are printed
and `--integral-samples` the samples per edge for face areas. It also compares the normals of the
two faces at the middle of each edge where they meet tangentially, and prints a line for each face
of negative area.

## Fuzzing

[golf_fuzz](../golf_fuzz/README.md)'s `xt-parse` target reads changed corpus files with this crate
and fails on a panic or a read that does not finish:

```sh
buck2 run -m test oss//golf/crates/golf_fuzz:fuzz -- xt-parse --seconds 120 --jobs 8
```
