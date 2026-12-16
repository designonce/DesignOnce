# golf_xt_step

Converts Parasolid XT files into STEP data (`golf_step::StepData`, AP214, millimetres), entity by
entity, without building golf parts. `convert` takes one parsed `golf_xt::XtFile`; `convert_bytes`
takes any file `golf_xt_extract` reads (`.x_t`, `.x_b`, SolidWorks, Solid Edge, NX) and converts
every stream that holds its part into one STEP file. The binary `xt-to-step INPUT -o OUTPUT` writes
the file and prints the report to stderr.

`golf_xt_step` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. To
read these files into golf parts, use `golf::xt_io`, which converts them with this crate. API
documentation: [docs.rs/golf_xt_step](https://docs.rs/golf_xt_step).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## Output

- The header, contexts, units and product chain are those golf's own STEP writer uses. Each written
  body is one product, named `body N`, whose shape representation uses a context with the body's
  `res_linear` as its uncertainty. XT's metres are multiplied by 1000: points, radii, offsets,
  translations and tolerances. Directions, angles, weights and knots are not scaled.
- A solid body is one `MANIFOLD_SOLID_BREP` per solid region, or a `BREP_WITH_VOIDS` where the
  region has several shells, in an `ADVANCED_BREP_SHAPE_REPRESENTATION`. XT does not mark a region's
  outer shell. The converter takes the one whose faces enclose a positive volume when exactly one
  does and the others enclose negative volumes. Otherwise it takes the shell with the largest box
  and counts it in `Report::outer_shells_by_box`. The other shells are voids, written as golf writes
  them: faces turned over in a `CLOSED_SHELL`, in an `ORIENTED_CLOSED_SHELL` with orientation `.F.`.
- A sheet body is a `SHELL_BASED_SURFACE_MODEL` of `OPEN_SHELL`s, or `CLOSED_SHELL`s where a shell
  is closed, in a `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`.
- Faces are `ADVANCED_FACE`s with a `FACE_BOUND` per loop, `EDGE_LOOP`s of `ORIENTED_EDGE`s in fin
  order, and `VERTEX_LOOP` for a loop that is one vertex. No loop is marked outer and no seam is
  written: XT has none, and golf's reader needs neither. Edges and vertices are shared. A ring edge
  gets a vertex at the start of its bounds; a face with no loops gets one `VERTEX_LOOP` at a point
  of its surface, at a pole where it has one.

### Geometry

| XT                      | STEP                                                                                                                                                                                                                                                                          |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| LINE, CIRCLE, ELLIPSE   | `LINE` with a unit `VECTOR`, `CIRCLE`, `ELLIPSE` (major radius along x), same parametrisation                                                                                                                                                                                 |
| B_CURVE                 | `B_SPLINE_CURVE_WITH_KNOTS`, rational as a complex instance. Knots as XT stores them, distinct values and multiplicities; a periodic curve stays unclamped and is marked closed. XT's homogeneous poles are divided by their weights                                          |
| TRIMMED_CURVE           | its basis curve; the edge's vertices bound it, and `EDGE_CURVE.same_sense` follows the basis direction                                                                                                                                                                        |
| INTERSECTION, SP_CURVE  | a fitted cubic B-spline per edge (below)                                                                                                                                                                                                                                      |
| PLANE, CYLINDER, SPHERE | `PLANE`, `CYLINDRICAL_SURFACE`, `SPHERICAL_SURFACE`                                                                                                                                                                                                                           |
| CONE                    | `CONICAL_SURFACE`. XT files store cones that widen along `+axis`, though the reference's formula prints `P - vA`. The axis is reversed where `sin * cos < 0`; a negative radius moves the origin to the apex with radius 0; a zero half angle is a `CYLINDRICAL_SURFACE`      |
| TORUS                   | `a >= b`: `TOROIDAL_SURFACE`; `0 < a < b` (apple): `DEGENERATE_TOROIDAL_SURFACE(.T.)`; `a = 0`: `SPHERICAL_SURFACE` of radius `b`; `a < 0` (lemon): `SURFACE_OF_REVOLUTION` of an exact rational quadratic meridian from the lower pole to the upper, which keeps XT's normal |
| B_SURFACE               | `B_SPLINE_SURFACE_WITH_KNOTS`, rational as a complex instance. XT pole `(i, j)` is at `i * n_v + j`; STEP rows run along `v`, one per `u` index                                                                                                                               |
| SWEPT_SURF              | `SURFACE_OF_LINEAR_EXTRUSION` with a unit `VECTOR`; same normal                                                                                                                                                                                                               |
| SPUN_SURF               | `SURFACE_OF_REVOLUTION`. XT's `u` runs along the profile and STEP's round the axis, so the STEP normal is opposite and the face's `same_sense` is inverted. Profile limits become an exact B-spline segment; a line with one limit becomes a cone or plane                    |
| OFFSET_SURF             | `OFFSET_SURFACE(basis, offset * basis sense, .F.)`, the sign inverted again where the STEP basis's normal is opposite XT's                                                                                                                                                    |
| BLENDED_EDGE            | a fitted bicubic B-spline patch per face (below)                                                                                                                                                                                                                              |
| BLEND_BOUND, PE, MESH   | not written; a face on one is left out                                                                                                                                                                                                                                        |

### Fitted edge curves

- An edge on an INTERSECTION curve or SP_CURVE (or a TRIMMED_CURVE over one), and a tolerant edge
  with no usable isoparametric curve, are written on a non-rational cubic
  `B_SPLINE_CURVE_WITH_KNOTS` fitted to the model's curve between the edge's vertices (for a
  tolerant edge, the SP-curve of its first fin that has one). The fit runs in the edge's direction,
  so `EDGE_CURVE.same_sense` is true; its knots are about a millimetre per unit, from a 32-chord
  length estimate. It starts and ends exactly at the edge's vertices: where a vertex is off the
  model's curve, the curve fitted is the model's curve moved by the two vertex gaps, blended
  linearly along the edge.
- `Options::fit_tolerance` (default 1e-7 m) bounds the fit's distance from that curve, measured at
  the points fitted and three points between each two; spans are halved where it is not within half
  the tolerance, up to `MAX_FIT_CONTROL_POINTS` (1,024). The default is ten times Parasolid's linear
  precision, about how closely the model evaluates an INTERSECTION point, and a tenth of the largest
  part tolerance golf's reader uses (1e-3 mm). golf's reader raises an edge's tolerance to its
  measured gap from its faces, so a fit never has to meet the faces exactly.
- The fitter halves only the spans that miss and uses simple knots. A curve whose speed changes
  abruptly at its own knots, as an SP-curve of several pieces can, uses many control points; one
  with a jump never fits. The check is at samples only and assumes the curve is smooth between them.

### Blend faces

- Each face on a BLENDED_EDGE is written on its own non-rational bicubic
  `B_SPLINE_SURFACE_WITH_KNOTS`, over the part of the blend its edges bound. The converter samples
  each edge at 33 points (an exact edge on its XT curve, a fitted edge on the spline written for
  it), projects them into the blend's `(u, v)`, unwraps a periodic `u` along each loop, and pads the
  range by a thirty-second at each end within the blend's domain. Edges are written before the
  surface, and shared with the faces beside it.
- The fit maps each range to `[0, 1]` in its own direction, so `du × dv` keeps the blend's
  direction. It fits a curve in `v` at each sampled `u`, then each column of control points in `u`.
  A section error above a quarter of the fit tolerance splits a span in `v`; a surface error above
  half splits one in `u`. Each rolling-ball section is evaluated once for all its samples in `v`.
  Limits: 4,096 control points and 30 rounds (`Omission::BlendFitTooLarge`).
- A face that spans a whole period of a closed spine is fitted over one period, with `u_closed` set
  and its first and last control rows identical, and keeps its boundary loops as a full cylinder
  does. A loopless face on a periodic blend is left out (`Omission::ClosedBlend`).
- `Report::blend_fits` gives the largest sampled deviation, the largest control net and the largest
  distance found from an edge sample to its patch. That distance is reported, not bounded: it can
  exceed the fit tolerance where the model's projection onto the blend is itself off.
- A blend on a closed intersection spine can need more than the control point limit at 1e-7 m,
  because the patch is fitted in the blend's own `u` rather than at the spine's breaks.

### Colours

- A face's `SDL/TYSA_COLOUR` styles its `ADVANCED_FACE`, and a body's `SDL/TYSA_COLOUR_2` (or
  `SDL/TYSA_COLOUR`) styles its solids or surface models. In a SolidWorks file, the appearances of
  the active configuration's display state (`golf_sw_features::appearances`) colour the faces that
  have no colour of their own: a feature's appearance before a body's, a body's before the part's.
  An appearance whose body or feature is not found, a face appearance, or two appearances at one
  level that disagree leave the faces without a colour from that level or a lower one. The colours
  SolidWorks stores with its cached display meshes are not used.
- A body colour shared by every face without its own is written on the body; otherwise each face has
  its own style. The style chain is golf's own: `STYLED_ITEM`, `PRESENTATION_STYLE_ASSIGNMENT`,
  `SURFACE_STYLE_USAGE(.BOTH.)`, `SURFACE_SIDE_STYLE`, `SURFACE_STYLE_FILL_AREA`, `FILL_AREA_STYLE`,
  `FILL_AREA_STYLE_COLOUR`, `COLOUR_RGB`, one chain per distinct colour, with each body's styled
  items in a `MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION`. A colour with a value
  outside 0 to 1 is not written. `Report::bodies_coloured` and `Report::faces_coloured` count them.

### Threads

- In a SolidWorks part, each tapped hole of the active configuration (`golf_sw_features::threads`)
  is written as golf's thread attribute: a `SHAPE_ASPECT` of the body's product, a
  `GEOMETRIC_ITEM_SPECIFIC_USAGE` for each bore, and a `PROPERTY_DEFINITION('thread')` whose
  representation holds the designation and, for a blind hole, the `thread length`. golf's STEP
  reader puts one thread on each coaxial group of bores, from its open end. A bore is a cylinder
  face whose `FACE_ID_2001` names the hole's feature and whose diameter is the tap drill's, within
  the body's precision and 1.27e-6 m: the Hole Wizard writes an inch tap drill to four decimals. Its
  length is the one its cosmetic threads give, which is the one the part has when the thread was
  edited after the hole (see golf_sw_features).
- Each cosmetic thread outside a Hole Wizard feature is written the same way on the cylinder faces
  not already threaded whose radius is the thread's, whose axis passes through the thread's start
  and a point one radius along its direction, both within the body's precision, and which face away
  from the axis for a thread on a shaft and towards it for one in a hole (the face's sense times the
  surface's). golf's reader then gives it the side of those faces. A thread with no designation is
  written with its callout in its place, which the reader keeps as a face note; a blind thread of
  length 0 is not written.
- The hole's callout (`#4-40 Tapped Hole (ANSI Inch, 4-40 UNC)`) is written on the same aspect as a
  `pmi validation property`. The reader keeps it as a face note where the thread cannot be read.
- A hole with no bore in any body written is written on the first body with no faces, and the reader
  warns that the thread was not placed; so is a cosmetic thread with no cylinder.
  `Report::hole_threads` and `Report::hole_threads_unplaced` count the holes, and
  `Report::cosmetic_threads` and `Report::cosmetic_threads_unplaced` the other cosmetic threads.

### Left out

The converter leaves out INTERSECTION curves and SP-curves used as profiles of swept or spun
surfaces, foreign and unknown geometry, MESH faces, wire bodies, acorns, regions of general bodies
that are not closed solids, names, transparency and the colours of assembly instances.

## Run time

The converter has no time limit; a caller that needs one runs it in a process it can stop. Almost
all the time on slow files goes into evaluating the model's curves for edge fits:

- A point on an INTERSECTION whose support is a BLEND_BOUND evaluates blend sections, each a spine
  point and two support projections, and three sections for the derivative along the spine. Where
  the spine is itself an intersection with another blend or an offset, the cost multiplies at each
  level. Three to five levels make one point cost 0.1 to 1.3 s, against microseconds on a plain
  edge. Each nested solve converges in a few steps; nothing loops.
- A solid body is first written as solids. When a face fails, the whole body is rolled back, cached
  edges included, and every face is converted again for the surface model. A failed edge is not
  cached, so each face that uses it tries it again.
- The fitter keeps each sample for the length of one fit, projections return the evaluations they
  end on, and NURBS evaluation does not allocate. These give the same output as without them.
