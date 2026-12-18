# golf_step_io contract

## Reading

- `read_data` accepts `golf_step::StepData`. `read` parses STEP bytes and passes the data to the
  same reader.
- `StepRead::names` records definition and node name provenance as explicit, inherited or generated.
  A file-supplied name such as `body` remains distinct from a generated fallback with that text.
- `read` builds a part for each solid at level 0: vertices, edges with their curves, faces with
  their loops, from solids and shells given simply or as complex instances. A solid's voids are
  `Void` shells and its outer shell `Outer`. A surface model's shells are `Outer`, but where all are
  closed, each is a void where an odd number of the others hold a point inside one of its faces. For
  a complete solid with voids, a void that faces out of its cavity after applying the STEP
  orientation is reversed only if the corrected solid validates. Each such correction gives a
  `ReversedVoid` warning and increments `ReadReport.voids_reversed`. These repairs keep every face.
  An undecidable orientation is left alone. Closed shells become bodies. Each open shell, and each
  shell of a solid whose shells are not all closed, becomes a sheet for each set of its faces that
  join through edges they share. Wireframe models are not read. Each face's domain fits its pcurves
  and leaves out its seams when the part's batch installs it, after the gaps between edges and their
  faces have raised the edges' tolerances.
- A seam, an edge a face's loops use once each way, is inside the face. Where the loops turn right,
  against the face's normal, at every corner where they run into or out of a seam, they run the
  wrong way round: the face takes them reversed, as the part of its surface they bound with the seam
  inside it.
- Lengths are in millimetres and angles in radians, whatever units the file uses, given simply or as
  complex instances; a plane angle unit within a hundred-millionth of a degree, relative to it, is a
  degree. Product structure becomes the assembly's parts and nodes; a solid used several times is
  one part. A `MAPPED_ITEM` places its representation's solids where it maps their origin; in a file
  without products, each representation that no mapped item places holds its solids where they are.
- A component is placed by the relationship between its shape and its parent's, whichever of the two
  the relationship names first. A component with no placement, or one that cannot be read, is left
  out with a warning, and so is a usage that makes a product a component of itself, a solid no
  product reaches, and each solid of a product that is never placed.
- The colour of a solid or shell becomes its part's, and a face's colour its own where it is styled
  itself, a mesh face's where the faces of all its triangles are styled in one colour; an opacity is
  kept where the file gives a transparency. A style element that can't be read is passed over.
- A part's tolerance is its representation's length uncertainty, or where the file gives none, the
  default given in `ReadOptions`, at least the base tolerance and no more than `MAX_TOLERANCE` (a
  thousandth of a millimetre). With neither, it is a billionth of the size of the file's points and
  at least the base tolerance. The report keeps the largest uncertainty given and counts the parts
  read at `MAX_TOLERANCE` instead. The part's tolerance decides what is recognised, split or left
  out below. It is not the tolerance of the records.
- Every record is made at `PRECISE_TOLERANCE` (a millionth of a millimetre), or at the part's
  tolerance where that is less, and at least the base tolerance. The rules below lower it beside
  short edges and kept strips, and raise it where geometry was moved or a gap is measured.
- A `VERTEX_POINT` is merged with what is within the part's tolerance of it, or within the smaller
  tolerance a short edge or a kept strip gives it, or the larger one a collapsed strip gives it.
  Where that holds a point at which the surface of a face collapses, as at a pole or an apex, it is
  the vertex there, made at `PRECISE_TOLERANCE`, or at the part's tolerance where that is less.
  Otherwise it is a vertex made earlier, where it is also within that vertex's tolerance. So two
  points further apart than `PRECISE_TOLERANCE` are two vertices, though they are within the part's
  tolerance.
- A short edge is one whose vertices are no further apart than its part's tolerance, and at least
  ten times the base tolerance apart. The edge, its vertices and the faces that use it take a tenth
  of that distance as their tolerance where that is less than the tolerance they are made at, marked
  as a maximum. The report counts each short edge that is not a strip's, whether or not its
  tolerance is lowered.
- For an edge on a STEP `LINE`, the direction and sense still determine whether the edge runs the
  right way and its projected length still determines whether it is too short. The straight segment
  joins the resolved vertices if the line misses them by at most 0.001 mm and at most 1% of its
  projected length. Otherwise the file's line is kept and the gap counted as for other curves.
  Repairs use the resolved vertices as the reference. The edge's tolerance accounts for its measured
  distance from the faces it bounds, not the discarded line.
- On an open B-spline edge, when a trim reaches a natural end of the clamped spline, the importer
  moves its end control point to the resolved vertex, keeping its weight. Gaps within the importer's
  precise record tolerance (0.000001 mm) stay as measured. Larger gaps must be at most 0.001 mm and
  at most 1% of the adjacent control segment of the trimmed piece. Interior trims and curves whose
  ends meet keep their projected endpoints.
- A face of a closed body whose fitted trims cross once between neighbouring coedges at a shared
  vertex may receive one explicit pcurve, with a `RepairedFaceTrims` warning naming its source face.
  A face that meshes is left unchanged. Repair requires boundary mesh failure at three chords, no
  remaining trim crossings, successful face meshes and closed body meshes at all three chords. The
  pcurve keeps its endpoints and direction and joins its unchanged prefix continuously. Its sampled
  distance from the edge is no greater than the smaller of the original edge tolerance and this
  coedge's original stored `curve_to_surface`, frozen before the edit; it is also no greater than
  the original pcurve's distance measured with the same sampler, and its changed part alone meets
  the frozen bound. This bound describes the face's existing measured gap, not permission to move
  file curves. No vertex, spatial curve, edge range, surface, topology or tolerance changes, and the
  report's gap counters and STEP export are unchanged. Installing the explicit pcurve can change
  stored `curve_to_surface` because it samples the unchanged spatial geometry differently from
  fitting. The source-face map is updated before placing face notes and threads. An unaccepted
  candidate leaves the face unchanged.
- A NURBS recognised as a simpler curve or surface is within a tenth of the part's tolerance, and
  the report keeps the furthest found. The record's tolerance is raised by that distance, and a
  face's by how far snapping a side that nearly collapses to a point moved its surface. An edge
  whose curve ends further from its vertices than its tolerance takes the gap as its tolerance, and
  the report counts it (rule 1). So does an edge further from a face it bounds than its tolerance,
  found at its nearest points on the face's surface at 8 samples between each of its knots, or 32
  along a curve without knots.
- A strip is a face of one loop: two long sides within its representation's uncertainty (not capped
  at `MAX_TOLERANCE`) of each other, the furthest either is from the other being found to a tenth of
  the uncertainty below it, or to the rounding of the sides' coordinates where that is more, and at
  each end an edge whose vertices are no further apart than that, or, at one end, a vertex the sides
  share. A strip is collapsed where each side is within the uncertainty, at 17 points, of the faces
  beside the other side that are not collapsed too, merging the sides leaves no edge with more than
  two faces, and every side that strips collapsed together merge into one is within the uncertainty
  of it: its surface is not read, its short edges are left out, the vertices that meet across them
  become one, and one side takes the other's place in every other face. The kept edge and vertices
  take the furthest distance measured to what merged into them as their tolerance, or the tolerance
  they are made at where that is more, marked as a maximum; the face is left out with a warning, and
  the report counts it and keeps the widest. A face that loses a strip's short edge, and is left
  with one loop of two edges between the same two vertices within the uncertainty of each other, is
  collapsed with the strips in the same way, one edge taking the other's place, where it would be
  collapsed as a strip. Where it would not, or a face of more loops is left with such a loop, or a
  loop is left with fewer than two edges, the strips whose short edges it lost are kept. Any other
  strip is kept, with a warning the report counts: its face, edges and vertices take a tenth of its
  width, and at least the base tolerance, as their tolerance where that is less than the tolerance
  they are made at, marked as a maximum.
- A surface of linear extrusion is the plane or cylinder it is, or else a `golf_core::geometry`
  extrusion without end along its direction, so each of its faces lies on it however far along the
  direction it is. A B-spline section whose first and last control points are equal is closed,
  though its evaluated ends differ by rounding, so a face bounded by two loops that each go once
  round the extrusion has the band between them.
- A NURBS surface recognised as a surface of revolution is a sphere where it has one span in a
  parameter, both its isocurves at the ends of that span are points within the rounding of its
  coordinates, and its points sampled over each knot span are all that far from the middle of those
  two, keeping the surface's normal. So a sphere given as one meridian span from pole to pole, its
  face bounded by a meridian edge used once each way, has a domain.
- An offset surface is its basis moved its distance along the basis's normal by
  `golf_core::geometry::offset_surface`: a plane, cylinder, cone, sphere, ring torus or arc turned
  about an axis moved to another of its kind, over the parameters its face's vertices project to,
  and a NURBS over its whole domain, or a torus whose tube grows to its axis over a whole period
  each way, to a `golf_core::geometry` offset. An offset of such an offset is the offset of its base
  by both distances. A basis read as a surface of revolution or an extrusion, which have no offset,
  is offset as the B-spline surface the file gives, or as the extrusion over the heights of its
  face's vertices with room to spare. A face whose offset cannot be built is left out with a
  warning.
- An edge through a point where the surface of a face it bounds collapses, as at a pole or an apex,
  or turning a corner at a NURBS knot, is split there.
- An edge whose two vertices are one goes all the way round where the file gives it one vertex or
  two at one place, or where it is the only edge of its loop. Any other edge shorter than its
  tolerance is left out with a warning, and so is a loop all of whose edges are.
- Anything that can't be read is left out with a warning, rather than failing the file: a
  `ReadWarning` naming the instance where there is one, and a `Problem` saying what happened.
  Reading every face and getting an empty `validate()` result do not establish that every face
  meshes. Check the mesh issues: a face that fails to mesh is named in a `FaceNotMeshed` issue,
  including when its boundary crosses itself.
- An item of a shape representation the reader looks in that is not a solid, a mapped item or a
  placement, such as a wire, a point or a mesh, is not read. One warning for each entity name counts
  such items and names the first. The curve sets golf writes at the ends of a thread's band are left
  out without a warning.
- Threads are read into thread notes on the faces read, from three sources:
  - golf's own attribute (see Writing): the whole note, on the faces its shape aspect names.
  - An AP242 `DIMENSIONAL_SIZE` named `diameter` whose `equivalent unicode string` validation text,
    on the dimension, its shape aspect or their draughting callouts, holds a designation golf lists.
    The dimension's value must be that thread's nominal diameter within 0.01 mm. Each cylinder of
    the aspect's faces, with those of the aspects it groups, gets a thread from its open end, as
    deep as a `thickness` size of the aspect or else the whole cylinder.
  - A CATIA `GEOMETRIC_CURVE_SET` named `Thread Cylinder…`: a circle at the thread's start with its
    nominal radius and a line along its axis as long as the thread, in a representation joined
    without a transformation to the solid's. It lies on the holes of the solid whose axes pass
    through both ends of the line, no larger than the circle. Its spec is the callout's that sizes
    it, or else the coarse metric thread of its diameter rounded to 0.01 mm.
- `add_threads` records threads another reader found on a part's faces as a callout's thread: one on
  each cylinder among the faces, from its open end, as deep as given or the whole cylinder.
  `holes_on_axis` gives the hole faces on a line, with their radii, as a thread cylinder finds them.
- No thread is made from a diameter, a colour or a name alone. A thread that names no face read, or
  whose class is for the other side from its faces, is left out with a warning.
- A thread, from any source or from `add_threads`, is left out with a `ThreadMisfit` warning where a
  cylinder's diameter is outside the thread's `Spec::recorded_diameters` on its side by more than
  `golf_threads::diameter_allowance` of the file's tolerance and the face's: from the cosmetic
  diameter to the major diameter on a shaft, from the minor diameter to the major diameter in a
  hole. Its callout stays on the faces as a face note. Tested with an M8x1 callout on a 6.8 mm hole
  (golf_modelling_api's thread tests), `CHC.SLDPRT` (golf_xt_io's contract tests), golf_xt_step's
  and golf_cadir_io's thread tests.
- What else the file says about a part is kept on it. Each `equivalent unicode string` validation
  text on an annotated definition or its draughting callouts becomes a `FaceNoteKind::Callout` face
  note on the faces read of its shape aspect (a size's aspect, or the definition itself, with the
  aspects it groups), unless every one of those faces has a thread. Each name a face instance gives
  (other than empty or `NONE`) becomes one `FaceNoteKind::Name` note on all the part's faces with
  that name. The header's `FILE_NAME` originating system, where not empty, is each part's `program`.
  The writer writes no face notes.

## Writing

- `write` gives an AP214 file: a product for each part and each node with children, each component
  placed by its node, and each entry's part as a boundary representation. Each part's representation
  has the smallest of its records' tolerances as its uncertainty. Reading the file back measures
  each edge against its vertices and faces again, so an edge further from them than that, a fitted
  one among them, takes the distance found as its tolerance. Other records come back at
  `PRECISE_TOLERANCE`, or the uncertainty where that is less: a vertex loosened by merging points, a
  face whose surface was fitted, and a record raised by how far a NURBS was from the simpler curve
  or surface it was recognised as. The part's colour, or else the entry's, styles its solid, and
  each face's own colour styles the face, with a transparency where the colour has an opacity.
  Nodes' colours are not written; `write_reported` counts them.
- `write_products` styles assembly uses without changing the shared product. An assembly use
  supplies a fallback colour for bodies with no part, body or nearer use colour.
- Lines, circles, ellipses, NURBS, the analytic surfaces, and extrusions and surfaces of revolution
  of lines, circles, ellipses and NURBS are written exactly. Other curves, and curves built on
  surfaces, are written as cubic B-splines within a tenth of their edge's tolerance; another surface
  of revolution's profile, another extrusion's section, and a loft, within a tenth of their face's,
  a loft's sections to that over the most its spline in `v` multiplies them by. Each fit is checked
  at the middle and quarters of every step, and `write_reported` gives how many were fitted and the
  furthest any was found.
- An offset over the whole domain of its NURBS base, or a whole period of each parameter of its
  torus base, is written as an offset surface of that base, written as above. Another offset, and a
  sweep, is written as a B-spline surface over its whole rectangle of parameters, fitted within a
  tenth of its face's tolerance by `golf_surfacing::fit_surface`, and counted as fitted. It is
  written closed along a parameter whose range is a period of the surface where the ends of its
  control net meet within that share. A NURBS surface whose knots are closed is written closed.
- A closed part is a solid for each `Outer` shell, and a `Void` shell is a void of the outer shell
  that holds it, as `golf_core::geometry::grouped_solids` finds it; of more than one, as round a
  solid inside another's void, the one the most other outer shells hold. A part with one shell is
  one solid, whatever the shell's kind. No volume is measured. A void's shell is written facing away
  from it, and its oriented shell turns it, as OCCT writes one.
- Each leaf is its own product. A sheet is a `SHELL_BASED_SURFACE_MODEL` of one `OPEN_SHELL`, or
  `CLOSED_SHELL` where it is closed, in a `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`; a sheet of mesh
  faces is `Unsupported`. A wireframe's wire is an `EDGE_BASED_WIREFRAME_MODEL` of one
  `CONNECTED_EDGE_SET`, and its point a `SHELL_BASED_WIREFRAME_MODEL` of one `VERTEX_SHELL`.
- A face's marks are one `GEOMETRIC_CURVE_SET`, with one curve for each mark, in the coordinates of
  its part's representation. A mark along a line, circle or ellipse whose ends are further apart
  than its tolerance is a `TRIMMED_CURVE` of that curve, trimmed at the points at its ends. Any
  other mark is a cubic B-spline fitted within a tenth of its tolerance, or of its face's tolerance
  where that is larger, and `write_reported` counts it in `approximated`. A part's curve sets are in
  a `GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION` joined to its representation by a
  `SHAPE_REPRESENTATION_RELATIONSHIP`. The file does not say which face a curve set marks, and
  reading leaves curve sets out.
- Each thread note on a part's faces is a `SHAPE_ASPECT` of the part's product, `thread 1` and on,
  written once for each part definition however many times it is used. Its faces are a
  `SHAPE_REPRESENTATION` of the aspect, and its attribute a `PROPERTY_DEFINITION` named `thread`,
  the CAx-IF user-defined attribute: a representation whose items give the designation (`thread`),
  the size, class, allowance, side, hand and starts, the pitch, the major and minor diameters, the
  length and radius, the frame, the phase, and each end of the band with how it stops. Two circles
  at the other diameter (the minor for an external thread, the major for an internal one) at the
  ends of the band are a curve set named `thread` beside the face marks.
- The same assembly always gives the same text, and writing it meshes none of its faces.
- A written file reads back to the same parts, instances, records and threads, apart from wireframes
  and marks.
- A `FACETED_BREP`, faces bounded by `POLY_LOOP`s, is read into a part made of mesh faces: each
  polygon split into triangles, grouped into faces by name where every face has one, and otherwise
  where they meet at less than half a radian. One bounded by `EDGE_LOOP`s is read as a part made of
  planes. A part whose faces are all mesh faces is written as a `FACETED_BREP`, one face per
  triangle named for its mesh face, with the part's colour; a triangle of no area is left out.
