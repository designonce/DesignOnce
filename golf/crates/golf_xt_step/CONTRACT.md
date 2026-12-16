# golf_xt_step contract

- Every sense is written as the XT model has it, because golf's reader does not correct them:
  `ADVANCED_FACE.same_sense` is true when the face and surface senses agree, inverted when the STEP
  surface normal points opposite XT's, as on a `SURFACE_OF_REVOLUTION` for a spun surface. The
  shell's face side and the orientation of a void shell determine any further inversion.
  `ORIENTED_EDGE.orientation` is the fin's sense. `EDGE_CURVE.same_sense` is the curve's direction
  (through a trimmed curve to its basis). The edge runs from its start vertex to its end vertex.
- A face is written whole or not at all. A face whose surface, or one of whose edges, needs a kind
  this crate does not write is left out and counted in `Report::faces_left_out` by reason. Each
  writable solid region of a general body becomes one solid. A shared face is oriented separately
  for each region and counts once in `Report::faces_written`. Faces outside writable solid regions
  are counted in `Report::faces_left_out`. A body of type solid that loses a face is written as a
  `SHELL_BASED_SURFACE_MODEL` of the faces that remain, with form `SolidAsSurfaceModel`. Wire
  bodies, acorns, and bodies with no face written are counted in `Report::bodies_skipped`.
- Each body is written once. Each assembly that places a written body is a product written once,
  named `assembly N`, with a `NEXT_ASSEMBLY_USAGE_OCCURRENCE` and a
  `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` for each instance, as golf's writer writes them, so a
  part used by three instances reads three times, each in its place. A TRANSFORM maps `x' = R x + t`
  with its rotation matrix stored by rows; its placement is
  `AXIS2_PLACEMENT_3D(t * 1000, axis = column 3 of R, ref_direction = column 1 of R)`. The roots are
  the bodies and assemblies no instance places. A transform with scaling, reflection or a general
  affine part, a scale other than 1, a perspective term, or a rotation that is not orthonormal with
  determinant 1 (within 1e-9) is written as the identity and counted in
  `Report::instances_not_rigid`; an instance closing a cycle, nested more than 64 deep, or with no
  part is left out and counted in `Report::instances_not_placed`. Tested on a body instanced with a
  translation and with a rotation about an oblique axis, a nested assembly beside a body no assembly
  places, a cycle of instances, and a reflection, read back with golf.
- A tolerant edge takes an isoparametric spline from either fin when a linear UV trim on a B-spline
  surface gives a curve within the edge and vertex tolerances. Its trim is exact. The end poles meet
  the vertices, and the report counts these edges and their largest end gap.
- A fitted edge is left out with its faces when the model's curve misses a vertex by more than the
  largest of the fit tolerance, the edge's tolerance and the vertex's tolerance
  (`Omission::VertexOffCurve`), when the fit needs more control points than the limit
  (`Omission::FitTooLarge`), or when the curve cannot be evaluated (`Omission::CurveNotEvaluated`).
  `Report::curves_fitted` counts fitted curves by source; the report also gives the largest
  deviation, vertex gap and control point count, and counts by deviation and size.
- Colours read back with golf as the part's and the faces' colours: tested on golf_test_data's sheet
  annulus with a face colour and a body colour, and, for the precedence of SolidWorks appearances,
  on the same annulus with `FACE_ID_2001` and `ATOM_ID_2001` attributes (unit tests in
  `convert/colour.rs`).
- The threads of SolidWorks tapped holes read back with golf as one internal thread per bore, with
  the Hole Wizard's designation and depth (through for a hole through the part), and with no face
  note: tested on `Gear_Plate2.SLDPRT` (M6x1.0 through 5 mm, four bores) and
  `nist_ctc_05_asme1_rd_sw1802.SLDPRT` (3/8-16 UNC 1 in deep four times, 1/2-13 UNC 0.75 in deep
  three times) in golf_xt_io's contract tests. A hole with no bore reads as a `ThreadNotPlaced`
  warning, and a designation golf cannot read as a warning and the callout as a face note on its
  bores (unit tests in `convert/threads.rs`).
- A SolidWorks cosmetic thread outside the holes reads back with golf on the coaxial cylinder faces
  of its radius and side, as an external thread on a shaft: tested with `CHC.SLDPRT`'s thread named
  M3 on its 3 mm shank. A thread of the other side, off the axis by 1 mm or of a radius 1 mm larger
  is not placed and reads as a `ThreadNotPlaced` warning. One whose spec does not fit its cylinder,
  M6x1 on the 16 in boss of `nist_ctc_05_asme1_rd_sw1802.SLDPRT`, reads as a `ThreadMisfit` warning
  and its callout as a face note (unit tests in `convert/threads.rs`).
- `convert_bytes` returns `ConvertError::NoBody` or `ConvertError::NoPart` when the file holds no
  body or no part, and converts a stream whose node data breaks as far as it reads.
- `convert_path` and `xt-to-step` accept SolidWorks assemblies. `convert_bytes` asks for a path when
  it detects an assembly.
- The converter looks for relative component paths inside the assembly's folder tree. It tries the
  exact path, the relative path without regard to case, then the filename without regard to case. It
  uses the part streams for the requested configuration and reports any fallback to the main
  streams.
- STEP preserves sub-assemblies and reuses part geometry across occurrences. The converter skips
  suppressed components. It keeps hidden and BOM-excluded components. It reports any unavailable
  components and any components with unusable transforms.
- The STEP data writes and parses back with `golf_step` to the same instances. `golf_step_io::read`
  reads a solid converted from a file whose geometry this crate writes as one valid part with the
  file's faces and its volume: tested on a hand-written block, a block with a cavity, a rod on a
  cylinder, on a spun line and on offset cylinders of either sense, on a capped lemon torus, on an
  ellipsoid spun from a half ellipse, on each of two nested solid regions sharing faces, on a block
  with a tolerant edge on a rational isoparametric curve, on a rod cut by a sloping plane whose top
  edge is an INTERSECTION curve (chart either way round; the fit is checked within the tolerance of
  the exact ellipse), on a rod whose top edge is tolerant (fitted to either fin's SP-curve), and on
  `nut.x_t`, `block.x_b` and `Spine_A_H_PLOS.x_b` (all 8 faces, 6 on tolerant edges, a solid with
  one void). A vertex moved off an INTERSECTION curve leaves its two faces out.
