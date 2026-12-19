# golf_ops contract

## Targets and records

- Constructors return an owned part and a record of every entity they made.
- `boolean`, `boolean_all`, `fillet`, `fillet_linear`, `fillet_law`, `fillet_cut`, `chamfer`,
  `chamfer_law`, `offset`, `offset_sharp`, `shell`, `shell_outward_sharp`, `shell_outward`, `draft`
  and `keep_shells` edit a `&mut Part` and return its operation record. A successful edit advances
  the target's stream. If the edit fails, the target keeps its accepted records and can have a cold
  cache. Use `record.revisions` to map saved keys after an edit. Fork the target before trying
  alternative edits.
- Boolean tools are read-only. To use the target as its own tool, take a snapshot before the edit.
  `boolean_in_frames` leaves both inputs available for further edits. `apply_offset`,
  `apply_offset_sharp`, `build_shell`, `build_shell_outward_sharp` and `apply_draft` take an open
  operation. To retain the original shell geometry, take a snapshot before calling `shell`.
- `solids(&part)` gives the shells of each solid, in the order of its outer shells: the outer shell,
  then each void inside it and not inside a solid that is itself inside it.
  `keep_shells(part, shells)` removes the other shells, the faces not in `shells`, and the edges and
  vertices only those faces used; the rest keep their keys.
- A record names each source by its full part key and entity, including curves and surfaces. Section
  edges come from the two faces that cross there, and an edge along both operands' edges from both.
  An operation made of others (`boolean_all`'s passes, an offset's move and rounding, a shell's
  inside and cut) composes their records back to its own operands. A sweep, made from nothing,
  records everything as made.
- Failures naming candidate records retain that candidate's complete part key. Those keys do not
  select entities on the retained input; wrappers keep them in the diagnostic message.
- The same inputs give the same part, keys and record on every run.
- No operation meshes: its result's faces hold no face mesh or edge points, also after its checks
  and after measuring it.
- Each operation edits only what it changes: a Boolean the faces it cuts, a fillet or chamfer the
  faces next to its blends, an offset, shell or draft the faces whose plane or vertices move. The
  others, and the edges and vertices only they use, keep their keys, so views of them resolve after
  the operation.
- Solid operations act on bodies and leave a part's sheets and wireframes as they are, with their
  keys. A face or edge of a sheet or wireframe given to `fillet_cut`, `chamfer`, `draft` or
  `remove_faces`, or of a wireframe given to `fillet`, is `Unsupported`; `fillet` rounds a sheet's
  edges as below. `shell`, `shell_outward` and `shell_outward_sharp` act on bodies only; `heal` acts
  on bodies, sheets and wireframes; `scaled` and `apply_gather` copy each, keeping its kind.

## Checks on every result

- Every operation checks its result before returning it, and returns an error naming what is wrong
  instead of a wrong part:
  - `Opened` where the only issues are a body left open, its edges used fewer than twice. The error
    holds the whole result, detached (`Part::detach`), with each open body turned into sheets as
    `into_sheet` turns one, the operation's record, and those sheets. The target is unchanged. No
    public operation opens a closed body; this check makes sure none returns one as a solid;
  - `InvalidResult` with the issues `Part::validate` reports for anything else: every body closed,
    and every sheet and wireframe passing its own check;
  - `CrossingLoops` where a loop of a face the operation made or changed crosses itself or another
    loop in the face's parameters;
  - `InsideOut` naming a shell that faces into the solid: a ray from a point inside one of its
    faces, along the face's outward normal or else along one of
    `golf_core::geometry::RAY_DIRECTIONS` turned to the outward side, crosses the part's faces an
    odd number of times beyond the face's tolerance, however thin the part. Planes are tried first.
    No face is measured;
  - where the part has a mesh face or a face in no shell, or no ray from any face of a shell can be
    counted, as where each touches a face or meets an edge, `NotPositive` where the volume is not
    positive instead. The sign comes from the volume integrated to 1e-4 where that is more than 10
    times its estimated error, and otherwise from the volume to
    `golf_core::geometry::MEASURE_AGREEMENT`;
  - `EmptyResult` where a part that is not empty gives an empty one. Cuts, commons and offsets may
    give an empty part, and so may a fuse of empty parts.
- A Boolean (`boolean`, `boolean_all`, `exclusive_or` and their `apply_` and `in_frames` forms)
  returns a result whose only `Part::validate` issues are `ShellContainment`, as where a void
  touches its body's outer shell; `Part::validate` on the result lists them. Every other operation
  refuses such a result as `InvalidResult`.
- Booleans with mesh faces are `Unsupported`, and so are Booleans of a part that holds a sheet or
  wireframe.
- `into_sheet(part, body)` turns a body into sheets, one for each shell, or for each set of a
  shell's faces that join through edges or vertices they share, with the body's placement and
  colour, and returns them with the record. It succeeds on any body of the part.
- `apply_sheets_from_faces(operation, faces)` keeps only the faces given, of bodies or sheets, as
  sheets: one for each set of one owner's faces that join through edges or vertices they share, with
  that owner's placement and colour, in the order of their first faces. Everything else is removed;
  call it on a fork to copy faces. A sheet made from a sheet's faces continues that sheet; one made
  from a body's faces does not continue the body, which is of another kind. The part keeps its
  product choice, so an explicit product holds what its owners became, possibly nothing; a caller
  that makes a new part of the faces chooses its product. No faces is `Invalid`.

## Builders without caps

- `extrude_open`, `revolve_open`, `loft_open`, `sweep_framed_open` and `sweep_open` take the
  arguments of `extrude`, `revolve`, `loft`, `sweep_framed` and `sweep`, refuse what those refuse,
  and make a part of sheets and no body: the capped form's faces other than its caps, where the
  profile is at the start and end. Each set of those faces that join through edges or vertices is
  one sheet, so a region's holes give sheets of their own. The faces face as the capped solid's do,
  and the result passes the sheet check.
- They take a `golf_sketch::Profile`: a region, or a chain, an open wire whose curves bound no area.
  A chain sweeps one sheet of the faces its curves sweep, faced as they would be were it a region's
  outer loop, with the chain's ends free. A chain that is closed, has no curves, or meets itself
  other than where consecutive curves join is `Invalid`. `loft_open` takes sections that are all
  regions or all chains; each chain after the first runs the way that puts its ends nearer the one
  before's. `sweep_open` builds a chain's pieces each by itself and sews them where they meet within
  `BASE_TOLERANCE`.
- `sweep_open` of a region removes the faces the capped sweep's first piece made as its start cap
  and its last piece as its end cap, and no other face, even one on the same plane.
- A whole revolution, a sweep along a path that ends where it starts, or a framed sweep whose frame
  at the range's end places the profile within `BASE_TOLERANCE` of where it is at the start, has no
  caps: each of a region's sheets is closed, and stays a sheet. A chain's sheet keeps the edges its
  ends sweep as its boundary, except an end on a revolution's axis, which sweeps no edge. That
  framed sweep is cut across halfway along the range as well as at its ends, so each profile curve
  sweeps two faces; its discs are kept apart with `validate_closed_sweep_separation`.
- The capped forms always make bodies, never sheets, and refuse a region with an open loop as
  `Invalid`. An open extrusion's vertices and edges have the capped one's keys, and its faces the
  keys of the capped one's side faces.

## Faces on surfaces

- `face_on_surface(surface, same_sense, loops, tolerance)` makes a part holding one sheet of one
  face on `surface`, bounded by `loops` of pcurves, and its record. Each loop has the face on its
  left, seen from the side the face's normal points to: an outer loop runs anticlockwise in the
  surface's parameters where `same_sense`, clockwise where not, and a hole the other way. Each
  pcurve becomes an edge on the surface over its whole span. A curve end within `tolerance` of a
  vertex already made joins the first such vertex, and otherwise makes a new one. Two curves along
  the same run in space become one edge. The vertices, edges and face take `tolerance` as theirs.
  Two curves along one run of a periodic surface's seam, one each way, give no edge: the face goes
  all the way round, as golf's faces do.
- On a surface closed in both parameters by periods or poles, such as a sphere or a torus, a loop
  has the face on its left either way round: a loop that runs as a hole bounds the face round the
  rest of the surface. On other surfaces a loop inside an even number of the others must run as an
  outer loop, and one inside an odd number as a hole.
- `face_on_domain(surface, same_sense, [u0, v0, u1, v1], tolerance)` is `face_on_surface` over that
  rectangle of parameters. A side along a pole or an apex has no edge. Where the rectangle spans a
  whole period, the sides across it have no edge, and each other side is a loop alone.
- Both refuse a tolerance that is not positive and finite as `Tolerance`, and as `Invalid` a loop
  with no curves, a loop whose curves do not each end within `tolerance` of where the next starts or
  do not each end on the vertex where the next starts, and a curve past the parameters the surface
  is defined over: a point at an end of one of its chord leaves that is not finite, or a point of it
  past a NURBS's rectangle or a pole by more than the rounding of that parameter's limits and leaf
  ends. They refuse as `Invalid` loops that run the wrong way on a surface not closed in both
  parameters. `face_on_domain` also refuses ends out of order and a rectangle wider than a period.
  Loops that cross are `CrossingLoops`. No loops on a surface not closed in both parameters by
  periods or poles is `Domain(NoOuterLoop)`.
- The result passes the sheet check; its keys are the same on every run.
- `region_of_face(part, face, plane)` gives a planar face's loops as a `golf_sketch::Region` in the
  coordinates of the plane `plane` places: each curve is the coedge's pcurve, or one fitted from its
  edge where the face has none, moved into the plane, and the region's outer wire runs anticlockwise
  whichever way the face's normal points. A face that is not planar, a face not within its tolerance
  of the plane (checked at its point inside and at points a quarter of the way apart along each
  edge's pcurve, so a face tilted about a line through its vertices is caught), and loops that do
  not bound one region are `Invalid`. It is the reverse of `face_from_region`.
- `combine_sheets(target, tool, op, tolerance)` replaces the target's sheets with the regions
  `golf_sketch::combine` makes of both parts' sheets by `op` within `tolerance`. Every face of both
  parts' sheets must lie in one plane, the plane of the target's first sheet face, or else of the
  tool's, with its z axis that face's normal: each face within its tolerance of the plane, as
  `region_of_face` checks it. Each region is one sheet of one face, as `face_from_region` makes it,
  facing that way. The new sheets take the colour of the target's first sheet, and their faces the
  colour the target's sheet faces share, where they share one. Solids in either part are kept as
  they are and take no part. The faces of each part's sheets must not overlap one another. Each new
  face continues every target sheet face whose region shares area with it, as `golf_sketch::combine`
  intersecting the two finds, and each new sheet the target sheets of those faces; so a cut plate
  keeps its identities and a plate cut in two leads to both pieces. A target face, with its sheet,
  where that test fails is recorded as unresolved, and so are the target sheets' edges and vertices:
  the new edges and vertices are new and name none. Each new face also names every face of the
  tool's sheets as a source. Sheets not all in one plane, including faces that are not planar, are
  `Unsupported`; no sheet in either part is `Invalid`; a tolerance that is not positive and finite
  is `Tolerance`; and what `combine` and `face_from_region` refuse is refused, with the target
  unchanged. An exclusive or is the two cuts, one each way, gathered.
  `apply_combine_sheets(operation, tool, op, tolerance)` does the same in the caller's operation;
  the tool must be committed.

## Splitting faces

- `split_faces(part, cuts, tolerance)` splits each face named in `cuts` along the parts of its
  curves inside it, and keeps every piece. Each `FaceCut` is a pcurve in the face's surface's
  parameters over an increasing range of its `u`. Parts of a curve outside the face, or along its
  edges, are left out. Where a curve meets an edge inside the edge, the edge is split there; where
  it meets an edge at its end, it ends at that vertex. Curves on one face are split where they
  cross. A closed curve that meets no edge, such as a circle inside a face, bounds a new face, and
  the face round it gets a hole.
- An edit that regroups a part's faces into shells and bodies, as fillet, replane and resurface do,
  makes each new body a piece of every body whose faces it takes: a body divided in two leads to
  both, and bodies joined into one lead to it.
- Each new face goes into the shells of the face it comes from: a sheet stays one sheet, and a body
  keeps its shells and stays closed. Faces either side of a new edge stay apart, though they lie on
  one surface; `heal` joins them again. No face, edge or vertex the part had is merged away: a face
  split again, or cut where an earlier cut lies, keeps the earlier cut's edges. Only two new pieces
  of one curve that meet at a new vertex no other edge uses become one edge.
- The record names each new edge, and each face named in the cuts with the faces it is now: a face
  no cut reaches is named with the one face it is now. Each piece's source is the face cut.
  `apply_split_faces` does the same in the caller's operation.
- `face_cut(part, face, curve, range, tolerance)` makes a `FaceCut` from a curve in the part's
  coordinates, with its pcurve fitted on the face's surface; a curve further than `tolerance` from
  the surface is `Invalid`, and a tolerance that is not positive and finite is `Tolerance`. It takes
  a tolerance as `split_faces` does, with the same default.
- A part of a curve that bounds no region, as one that ends inside its face, becomes a mark of the
  piece it lies in (see "Marks"); where it ends on the face's boundary the result keeps a vertex. A
  face's own marks are cut with the curves: a part of a mark that bounds a region becomes an edge, a
  part along a curve is taken into the curve's edge, which is split at the mark's ends, and the rest
  stay marks of the pieces they lie in.
- A part that bounds no region is a sign that a cut failed to join where one of its ends inside the
  face is at no point of the face's boundary yet lies near it, within the face's node distance in
  its parameters or twice the cut's reach of an edge, or within twice the reach of another such end;
  such a split is refused, as `Unsupported`. So is one where two faces cross (in `imprint`) and such
  an end is at no edge of the tool that only one face uses, as a sheet's edge is.
- The record's `marks` names the marks made, by face and place, so a split that cut nothing off is
  seen. `split_faces` and `imprint` settle the part's marks as `settle` does, and their report's
  `dropped_marks` counts the marks now part of a boundary.
- Refused: a tolerance that is not positive and finite, as `Tolerance`, and a curve that crosses
  itself in the surface's parameters, as `Invalid`; cuts none of which has a part inside its face,
  as `Invalid`; and a mesh face, as `Unsupported`.

## Imprinting

- `imprint(target, tool)` cuts the target's faces along the curves where the tool's faces cross
  them, found as a Boolean finds its sections, and along the tool's edges that lie on them, as where
  a face of the tool lies on a face of the target. Every piece is kept, as `split_faces` keeps them:
  the target keeps its volume, its bodies and its shells, and faces either side of a new edge stay
  apart; `heal` joins them again. As in `split_faces`, the target's faces, edges and vertices are
  never merged away, so a second imprint keeps the first's edges. The tool does not change, and must
  be committed.
- Where the tool's faces meet the target's only at points or not at all, the target is unchanged and
  the record names no edges.
- The record names each new edge, and each face cut in two or more with the faces it is now; each
  piece's source is the face cut. `apply_imprint` does the same in the caller's operation.
- Either part may hold sheets as well as solids. A sheet target keeps its sheets, each piece in its
  face's sheet, and its area. A sheet tool cuts where its faces cross the target's faces, and its
  edges cut where they lie on them, as a solid tool's do. Nothing is asked of which side of a sheet
  a point is on: every piece of the target is kept.
- Where a sheet's edge with one face ends a cut inside a face of the other part, as where a sheet
  stops part way across a face, or a tool's edge lies on a face and ends inside it, that part of the
  cut becomes a mark of the face, as in `split_faces`; the target's own marks are cut with the
  curves as there.
- A wire in either part is `Unsupported("imprinting with a wire")` or
  `Unsupported("imprinting onto a wire")`. Refused also: mesh faces, as `Unsupported`; and what a
  Boolean's sections refuse.

## Slicing

- `slice(target, tool)` divides each body of the target that the tool's sheets cut through into two
  or more bodies, each closed by the part of the sheets inside it, so that two caps lie on each
  other facing apart. Every side is kept: the volume does not change. The tool may hold several
  sheets, facing whichever way. Bodies the sheets miss, and the target's sheets and wires, stay as
  they are. The tool does not change, and must be committed.
- Each cap's source is the tool's face it is part of. `apply_slice` does the same in the caller's
  operation and returns the bodies as `Sides`, each by its caps: `above` a body whose caps face
  against the tool faces they come from, so that it lies on the side they point to, `below` one
  whose caps face as they do. A body the sheets do not cut takes the side of the nearest tool face's
  surface. A body whose caps disagree, as one between two sheets that face the same way, is refused
  by `apply_slice` as
  `Unsupported("a body between sheets that face the same way, which is on both sides of the tool")`;
  `slice`, `section` and `apply_slice_unsided`, which is `slice` in the caller's operation without
  `Sides`, take such a tool.
- Where the sheets cut a body and also touch it elsewhere, along an edge of the body lying on a
  sheet with both its faces on one side, that edge is not cut and the body is cut where the sheets
  cut it, under `slice` and `slice_by_surface` alike. Where that edge is concave, as the bottom of a
  V-shaped pit lying on the sheet, the body on the pit's side then meets its own cap along the edge,
  as `boolean` with a box on that side gives. A body the sheets only touch is still refused by
  `slice`, and left whole by `slice_by_surface`.
- `slice_by_surface(target, surface, same_sense)` slices by a sheet on the surface that covers the
  bodies' box: a plane, or a cylinder or cone round its whole turn over the box's height, stopped at
  a cone's apex. A whole sphere or torus, which encloses a solid, and other kinds are `Unsupported`.
  A body the surface only touches is left whole, and parts of the sheet along a body's faces add
  nothing, so that a plane through a face gives what intersecting with a box on one side gives.
- The marks of a face the sheets cut are cut with it, as `split_faces` cuts them: a part of a mark
  that bounds a region becomes an edge, which faces either side are not merged across; a part along
  the cut is taken into the cut's edge, which is split at the mark's ends; the rest stay marks of
  the pieces they lie in, and the result keeps a vertex where they end on the cut.
- `section(target, tool)` is a new part of sheets: the parts of the tool's sheets inside the
  target's bodies, from the same cut as `slice`, facing as the tool does; empty where they miss. Of
  the two caps on each part of a sheet, it keeps the one that faces as the tool face it comes from.
  Its product is automatic.
- Refused, each with its own error: sheets that end inside a body, as
  `Unsupported("the tool does not cut through")`; sheets that cut through a body but leave it in one
  piece, as through one side of a ring, as
  `Unsupported("the tool cuts the body but leaves it in one piece")`; sheets that only touch a body,
  as `Unsupported("the tool only touches")`; sheets that lie along a face of a body; a tool that
  holds solids, which `boolean` divides by, or wires; mesh faces; and what a Boolean's sections
  refuse.

## Marks

- Direct `apply_*` calls do not generally settle marks. The modelling API's `edit_session` settles
  them after the edits. Call `settle` explicitly when using an open operation; `apply_booleans` also
  settles when it is the first step.

- After a Boolean or fillet, a retained mark can end inside an edge without splitting that edge.
  `add_mark` splits such an edge when adding a mark.

- `add_mark(part, face, curve, range, tolerance)` adds the parts of the curve over `range` that lie
  inside the face to it as marks, and the record gives their places in the face's marks. The curve
  is split where it crosses the face's loops, as at a seam, and where it crosses the face's other
  marks, which are split there too. Parts outside the face, along its edges or along its other marks
  are left out. Where a mark ends inside an edge of the face, the edge is split there, so a mark
  ends on the face's boundary only at a vertex; the record gives the face's key after the splits.
  Refused, as `Invalid`: a tolerance that is not positive and finite, a curve further than it from
  the face's surface, and one with no part inside the face. `apply_add_mark` does the same in the
  caller's operation.

- A mark bounds nothing: area, mass, meshes, rays, contacts, loops and Booleans' classification do
  not read it. `split_faces`, `imprint` and the slices cut a face's marks with the face, as their
  sections say. Booleans and the other operations that rebuild a face carry its marks through
  `settle(operation, sources)`, with the part before the operation first: each face that changed
  keeps the parts of its marks inside it, cut where they meet its edges, without the parts along
  them; a face with no marks takes those of each source face it came from on the same placed surface
  with the same parameters, cut the same way. For each source face, the report's `dropped_marks`
  counts its marks that the result does not keep whole as marks (the pieces of a mark keep its
  pcurve, so together they must cover its range): those of a face removed or rebuilt on another
  surface, those cut short, and those now part of a boundary. `apply_booleans` settles when it is
  the operation's first step; an operation that runs a Boolean after other steps calls `settle` with
  the part it started from. `new_marks(before, after)` names the marks made since `before`.

## Threads

- `settle(operation, sources)` also carries each source part's threads: a thread keeps the result
  faces that came from its faces and lie on its cylinder, with its side, radius and axis, within the
  larger of `BASE_TOLERANCE` and the face's tolerance. A face split keeps every piece; a face moved
  off the cylinder leaves it. The part's own threads keep their keys, and a tool's thread comes
  across as a new thread its identity leads to, once, through any copies the operation makes of the
  tool. A copy the operation makes of one of the part's own threads, as when it joins the part's
  overlapping bodies, gives its faces back to that thread and is removed. A thread left with no
  faces is removed, and the report's `dropped_threads` names it, once, as do the reports of Boolean
  pieces.

- A Boolean's tool brings its threads with its faces: a fused tool's thread is kept. A scaled tool
  brings none.

- A cut by `boolean`, `boolean_with`, `boolean_all`, `apply_booleans` or `named_boolean_in_frames`
  leaves, where its tool records a thread, the thread that mates with it (`threads::mating`): the
  spec's `mating()`, on the other side, at its `blank_diameter`, on the same frame, band and phase,
  with no ends asked for. Over the thread's band the tool is cut down to that diameter on a shaft,
  or opened out to it in a hole, before the cut; outside the band it cuts as it is. The faces on the
  mating cylinder come from the tool thread's faces, and `settle` records the mating thread on them
  and in the report's `made_threads`, with the tool's thread. `boolean_in_frames`, `query_boolean`,
  pieces, exclusive or and the operations' own cuts cut the tool's space as it is.

- `settle` carries each source part's face notes the same way, on any surface: a note keeps the
  result faces that came from its faces, every piece of a split face. The part's own notes keep
  their keys, and a tool's note comes across as a new note its identity leads to. A note left with
  no faces is removed, and no report names it. A Boolean's tool brings its notes with its faces.

- Where `split_faces`, `imprint` or a slice makes a part of a mark into an edge, the new edge
  records the mark as its source: `Entity::Mark(face, place)` of the part before the operation.

## Trimming by a projected curve

- `project_onto_faces(part, faces, curve, range, projection, tolerance)` projects the part of a
  curve over `range` of its `u` onto the given faces, as `golf_core::intersect::ProjectedCurve`
  projects it (`golf_ops::Projection` is `golf_core::intersect::Projection`), and gives one
  `FaceCut` for each run of the curve over which the projection lands inside one face. Where the
  projection lands inside several faces, it keeps the one nearest the curve's point, as
  `golf_core::intersect::line_surface_nearest` chooses on each face's surface, or for `Nearest` the
  nearest face; faces it lands on nowhere get no cut. With `Nearest`, a point lands only where the
  line from the surface's nearest point to it is along the surface's normal, within the tolerance: a
  point past the edge of a bounded surface, whose nearest point is on that edge, lands nowhere. The
  curve may run past the faces and past their surfaces: runs are found with
  `golf_core::intersect::label_runs` to steps over which the curve moves about the tolerance, and
  each reaches one step past its face where the surface is still met, so the cut crosses the face's
  edge. With `Nearest`, an end that this step takes past the edge of a surface whose projections
  stay inside a rectangle of parameters (`Surface::clamped_rectangle`) is moved back to that edge,
  found to `rounding::stop` of that step, as past it the nearest points turn along the edge, a
  corner that the pcurve does not fit. A side of the rectangle that collapses to a point within the
  tolerance, as at a pole, is not such an edge. A run shorter than one of `RUN_SAMPLES` equal steps
  of the range can be missed. Refused: a tolerance that is not positive and finite (`Tolerance`), a
  range that does not increase within the curve's span, and mesh faces.
- `trim_sheet(part, sheet, cuts, keep)` splits the sheet's faces along the cuts, as `split_faces`
  does, and keeps what `TrimKeep` names: `Containing(point)` the faces joined, other than across the
  cuts, to the face nearest the point; `NotContaining(point)` every other face; `Both` every face.
  With a point, what is kept is one sheet for each set of faces that join through edges or vertices:
  the first keeps the sheet's key, and the others are new sheets with its placement and colour, each
  a piece of the sheet: the sheet's identity leads to every piece. `Both` is `split_faces`: it does
  not read `sheet`, and the sheet stays one sheet, as each face's pieces join along their cut.
  `apply_trim_sheet` does the same in the caller's operation and gives the sheets kept; with `Both`,
  the sheets with a face a cut split.
- Sheets only: with `Containing` or `NotContaining`, a cut on a body's face is refused as `Invalid`
  with a message naming `into_sheet`, and a cut on another sheet's face is `Invalid`. `Both` is
  `split_faces`, and splits a body's faces too. Also refused as `Invalid`, with `Containing` or
  `NotContaining`: a cut whose face it leaves whole, and cuts that leave the sheet in one piece. The
  refusals of `split_faces` apply.

## Sewing

- `sew`, `sew_solid`, `into_solid`, `split_faces`, `face_cut`, `project_onto_faces` and
  `combine_sheets`, and their `apply_` forms, take a `golf_spaces::Tolerance` or a number of
  millimetres. The default is `BASE_TOLERANCE`, or the rounding of the parts' largest coordinate
  where that is larger.
- `sew(faces, tolerance)` makes a part of the sheets that `faces`, of any parts, sew into, and its
  record. Each face is copied in its part's frame. First, a run along an edge no other given face
  uses is split at the end of any such run that lies within `tolerance` of it, at the run's nearest
  point to that end, where that point is more than `tolerance` from the run's ends and from its
  other split points. The pieces keep the run's curve and pcurve. Splitting repeats while it splits,
  at most 10 times, as the new ends may lie on other runs. Where a face would have loops that cross
  after sewing (its own did not), and an edge it uses was made from a piece of a split run, sewing
  starts again with that run not split, until no face's loops cross that way or no such run is left;
  a run's piece can join another face's side whose corner it runs past, and its pcurve on that face
  then runs back along the face's next side. Curve ends of one face within its edges' largest
  tolerance are one vertex; then any two curve ends within `tolerance` join, nearest first. A vertex
  is at the first curve end that joins it, and two sets of ends do not join where an end would be
  further than `tolerance` from that point (or than its face's edges' largest tolerance, where that
  is larger), or where a run goes between them with its middle within `tolerance` of both its ends,
  so no run shrinks to a point. Two runs between the same vertices can share an edge when their
  trimmed curves follow each other within the requested tolerance. The comparison uses analytic
  bounds or subdivides curve spans with proven bounds. Sewing keeps an unresolved pair separate.
  This includes procedural trims on lofts, sweeps and offsets when their curve bounds are estimates
  and no exact representation is available. Two rational trims with the same knots, as an arc and a
  circle, are compared by their control points; where their weights differ, the gap also allows for
  the largest ratio of the weights over the smallest. Spline trims with different knots stay
  separate if subdivision cannot prove agreement. Construction merges an estimated pair whose
  measured distance is within the merge distance; a pair that cannot be measured, as a spiral whose
  projection does not settle, stays separate. A face along an edge whose curve was built on another
  surface gets a pcurve fitted to that curve within the edge's tolerance. An edge or vertex starts
  at the largest tolerance of the edges whose runs it joins, and takes the largest gap it closed, or
  the furthest a fitted pcurve was found from it, where that is more.
- Each set of faces that join through edges or vertices is one sheet, in the order of its first
  face. Each set's faces are turned to face as its first face does, and a closed sheet is turned to
  face out by the ray `Part::shell_faces_out` casts.
- `sew_limited(faces, tolerance, limits)` is `sew` where two sets of curve ends join only where an
  end of either is at a vertex in `limits.vertices`, and two runs become one edge only where the
  edge of either is in `limits.edges`, or the edge already made along the other came from such a
  run. A set of ends or an edge that joins a listed one counts as listed from then on. Either list
  as `None` lets everything of its kind join; with both `None` it is `sew`. Whatever the lists say,
  the ends of one face within its edges' largest tolerance are one vertex, ends at one given vertex
  are one vertex, and runs along one given edge are one edge. A run is split only where its edge is
  in `limits.edges` or that list is `None`; the end that splits it and the ends the split makes
  count as listed.
- `sew_solid(faces, tolerance)` is `sew`, splitting runs as `sew` does, with each sheet made a
  solid. Where a sheet is open, it returns `Opened`, holding the result with each closed sheet a
  solid and each open one a sheet.
- `into_solid(part, sheet, tolerance)` replaces the sheet with a solid with its placement and
  colour, and returns the solid and the record. A sheet with free edges is sewn first, as `sew`
  sews, splits included, except that a run along a free edge whose ends lie within `tolerance` of
  each other and of its middle is left out of its face, so that its ends join, where the faces then
  sew and no face's loops cross that did not; a loop keeps at least two runs. A sheet with no free
  edge keeps its faces. `apply_into_solid` does the same in an operation. Where the sheet does not
  close, it returns `Opened` holding a detached copy of the part as it was (the target is
  unchanged), a record that makes and changes nothing, and the sheet.
- They refuse as `Tolerance` a tolerance that is not positive and finite, and as `Invalid` no faces,
  more than two faces on an edge after merging, and faces that cannot all face one way. A closed
  sheet whose facing the ray cannot decide is `Unsupported`.
- They refuse as `Invalid` ("a face narrower than the sewing tolerance"), in the `Context` of the
  given face's part, a face whose loops cross after its edges and vertices are merged, as its domain
  finds, where the given face's loops did not cross. This happens where a face is narrower than
  `tolerance` and an edge merged along one side reaches past the other. A narrow face whose edges
  merge without crossing its loops, as where they already meet, is sewn. Faces are never dropped or
  changed to avoid this.
- The keys and record are the same on every run.

## Thickening

- `thicken(part, sheets, distance)` replaces each sheet with a solid with its placement and colour,
  and returns one solid for each of `sheets`, in their order, and the record. A sheet given more
  than once is thickened once, and its solid is given at each place. `apply_thicken` does the same
  in an operation. The solid's faces are the sheet's faces, the faces moved by `distance` along
  their normals (against them where negative), a side face on each boundary edge between the edge
  and its moved copy, and the faces at creases described below. They are sewn as `sew` sews, within
  the sheet's largest face or edge tolerance, and turned to face out. The result passes the solid
  check.
- A moved face is the face's offset surface, as `offset` makes it, bounded by its own pcurves mapped
  onto that surface. A line on planes, cylinders and cones moves along their normal, a circle about
  the axis of the planes, cylinders or cones it is on widens or narrows with them, any curve between
  planes moves along their normal, and any other edge between two faces is its pcurve raised onto
  its first face's moved surface.
- A side face is extrude's side surface on a plane face, a plane along a line on a plane, cylinder
  or cone, and a plane, cylinder or cone along a circle about the axis of its face's surface.
- A crease is an edge where two faces meet at an angle. The move opens it where the edge is convex
  and the distance positive, or concave and the distance negative, as `offset` decides for solids,
  and closes it otherwise. A crease whose rounded face would be no wider than the sheet's tolerance
  moves as a smooth edge does.
- Where a crease opens, each face has its own moved copy of it, and between them is a face about the
  crease of radius |`distance`|: a cylinder about a line, a torus about a circle. Where only such
  creases meet inside the sheet, a part of a sphere of that radius about the vertex joins their
  rounded faces. Where one such crease meets the boundary, a flat face square to the crease joins
  its rounded face to the two side faces.
- Where a crease closes, the two moved faces are trimmed along a line or circle where their moved
  surfaces meet, near the crease. Inside the sheet, three such creases end where the three moved
  surfaces meet. At the boundary, one such crease ends where it meets the side faces, which must be
  planes through that point.
- Refused as `Invalid`: a distance that is not finite and non-zero, a distance whose size is no more
  than the sheet's largest face or edge tolerance (by `thicken` only, so that no solid is thinner
  than that; `offset` moves a sheet by any such distance), no sheets, an offset past a face's axis
  or centre, a closed sheet (it has no boundary for side faces to join its two sides), faces moved
  past an edge between them, and a sheet whose thickened faces make more than one solid. Refused as
  `Unsupported`: a face of triangles, a face whose parameters the move turns over, an edge with no
  pcurve on a curved face where its moved copy must be raised from one, a boundary edge whose side
  face has none of those forms, two faces whose normals are opposite along an edge, a crease that
  opens and is not a line or circle along which its faces keep their normals, a circular crease that
  opens with a radius no more than the distance, a crease that closes whose moved faces do not meet
  along a line or circle, a vertex where a crease that opens meets one that closes, a vertex of
  creases other than those above, and a crease that closes at the boundary where the side faces are
  not planes through one point. A face whose surface cannot be moved is `FaceNotMoved`.
- `offset` moves each sheet of a part the same way and keeps it a sheet, with the rounded faces of
  creases and corners but no side faces or flat faces at the boundary. It moves a closed sheet, and
  has the same refusals as `thicken` otherwise, with two differences: it does not refuse a boundary
  edge for the form of its side face, since it makes none, but it still ends a crease that closes at
  the boundary on the side faces `thicken` would make, and refuses it where those are not planes
  through one point. Where any one sheet or solid of the part cannot be moved, `offset` refuses the
  whole part and leaves it as it was.
- Faces that lie on one surface stay separate faces, since `sew` does not merge faces. Where the
  boundary is flat, the side faces of faces that meet at a crease, and the flat faces at the ends of
  rounded creases, lie on one plane and are each a face of their own.
- The keys and record are the same on every run.

## Comparing parts

- `PartMatcher` borrows an immutable part and prepares its edge evidence. Reusing it gives the same
  answer as preparing again. A part ID alone does not identify its contents.
- `compare` finds rigid source-to-target transforms and classifies vertices, whole and partial
  edges, and face changes with `Mapping`. Result keys belong to the original parts. Geometric
  correspondence alone does not identify an assembly occurrence. Classifying an alignment uses the
  target part's cached geometry. Repeated source queries within that alignment share values computed
  in the candidate frame.
- `classify_at` verifies one supplied rigid frame with the same mapping classifier, including
  edge-free geometry. It reports incomplete classification and does not establish frame uniqueness.
- `PoseMatcher::fit` finds the best rigid pose of one part on another from lines, circles and
  ellipses, or every curve with `include_freeform`. Faces are not classified, so its
  `SparseCoverage` counts vertices and whole edges only, and lists unmatched vertices; it is never a
  full correspondence. `PoseOutcome` separates a checked pose, `NoFit` after a finished search and
  `Incomplete` when a limit or an unchecked record stopped it. Poses that score the same as the
  first are returned in `equivalent`; `underconstrained` reports a free turn. `MatchWork` counts the
  work. `PoseMatcher::check_at` matches vertices and whole analytic edges at a supplied pose, with
  no search and no face classification.
- `PartCandidateIndex` nominates parts from shared invariant curve descriptions, ranks them by
  inverse-frequency support and reports bounded traversal. A nomination is not equivalence.
- `reuse_signature` nominates exact structural copies. `exact_reuse` confirms supported numeric
  records, tolerances and topology in matching record order, allowing a local translation. Its
  `PartReuse` remaps pair evidence to member entity keys. Callers retain the exact immutable inputs;
  a part ID or equal hash alone never establishes reuse.
- Preparation supports lines, circular/elliptical arcs and NURBS with compatible parameter shares,
  including supported free forms of surface-defined curves. It samples recorded edge ranges and uses
  analytic dimensions, without integration or meshes. Unsupported curves are reported.
- Candidate retrieval jointly indexes chord length, sorted half/quarter-chord distances and analytic
  radii by curve family and closure. Uncertainty expands each interval conservatively. Full conics
  use their radii without phase-dependent samples. NURBS quarter samples, degree and knot counts
  rank candidates without rejecting changed representations; their defining three samples still
  constrain admission unless numerically degenerate. Only admitted pairs consume `max_pairs` and
  enter transform fitting. Group counts prioritize selective source curves without expanding every
  pair. Indistinguishable curves can still admit a quadratic number of pairs; `max_pairs` bounds
  retained pairs, rather than index construction or the size of a retrieved target group.
- Circle constraints use centres and plane normals, independently of parameter origins. Other
  compatible features can resolve axial rotation; isolated circles and coaxial circles retain
  continuous freedom. Full ellipses retain their discrete axis alternatives. Individual
  line-neighbour frames remain available when an edit makes aggregate evidence misleading. Candidate
  pairs are cached within the pair limit; circle constraints use the first usable companion group. A
  complete match from a determined geometric frame avoids redundant circle-constraint generation.
- No usable alignment gives `InsufficientEvidence`. Identity is checked explicitly, with a separate
  witness-pair budget and a spatial index of endpoint and conic-centre anchors. Only nearby
  candidates consume that budget. `identity_limited` reports unfinished candidate checks, including
  for independently constructed parts with different keys.
- Complete classifications rank first. The score adds the fractions of vertices, whole edges and
  faces matched on each side. Equal sums favour greater combined edge and face coverage, since a
  full circle can start at any point. If those scores also tie, distinct supporting edges and then
  proximity to identity decide the order. A tie on both scores or continuous freedom gives
  `Ambiguous`. After a complete full-coverage result, indexed analytic checks can reject candidates
  that cannot match all edges. Unknown bounds stay eligible. Equally good candidates remain,
  independently of their proposal vote counts.
- `Alignment::source_to_target` is the placement used for classification and ranking.
  `Alignment::fitted_transform()` gives the placement for use after ranking. Only the winning
  complete automatic alignment can move. Identity and alignments free to turn stay as chosen.
  Explicit transforms pass through unchanged. Reuse carries both placements into the member frames.
- Least squares uses a fixed set of reciprocal vertex pairs. A pair with another vertex in reach at
  either end is excluded. With at least six pairs, discard errors above both the position slack and
  four times the upper median error, provided that removes at most a quarter of the pairs. These are
  fitting heuristics. With fewer than three remaining pairs or a largest error within the position
  slack, keep the original transform. Otherwise take up to eight steps, stopping if the system is
  ill-conditioned or the largest retained error does not decrease.
- A mapping is approximate: sampled curve and surface checks do not prove arbitrary solid equality.
  Partial edge matches and split/merged face groups are retained within verified alignments.
  `Mapping::match_faces` groups faces of its original operands, in the same order and placements.
  Shared supporting surfaces and overlapping boxes need not mean equal trimmed regions.
- `Coverage` stores a `MatchCount` of matched and total records for each entity kind and operand. A
  vertex counts if it maps to another vertex. Landing on an edge or face alone does not count. Edge
  coverage counts whole matches. Partial edges are counted separately. An empty category supplies no
  evidence. `Alignment::complete` describes classification, independently of the work limits in
  `MatchWork`.
- Limits bound candidate pairs, retained proposals, additional frame attempts, identity checks,
  voting checks, witness checks and full classifications. They do not bound time inside geometry
  queries. Optional analytic rejection has a separate budget; `screen_limited` falls back to full
  classification and does not itself make `MatchWork::exhausted()` true. Search limits still report
  unfinished alternatives even when a supported alignment was retained.
- Preparation diagnostics count unsupported or unusable records, failed endpoint tangent queries, or
  failed eligible edge pairs (`NoFrame`), depending on their reason. `FaceDomain` counts each bad
  face once per operand. Examples are bounded per reason; counts include omitted examples.
  `Alignment::issues` records failed projection sample queries and face classification for that
  alignment and operand. Those failures make its classification incomplete.
- A slack is how far apart two records may be and still match, beyond their own tolerances: not a
  record's tolerance. Length slacks are millimetres, angles are radians, and conditioning is a sine.
  Options reject nonfinite/negative slacks, angles past a quarter turn, frame lengths and vote
  distances that are not positive, a minimum sine outside (0, 1), and a chord slack below the
  position slack, all as `Invalid`. Nonfinite geometry and non-rigid transforms, including the one
  given to `classify_at`, are `Invalid`. Insufficient numerical resolution is reported. Identity may
  be valid within tolerance; fitted small motions are retained.
- Edge discovery cannot recover movement without usable edges, resolve a changed periodic NURBS
  phase, or guarantee analytic/NURBS equivalence. Isolated lines retain rotational freedom. Assembly
  assignment, names and correction input belong above this comparison.

## Comparing entities

`compare_entities(before, after, options)` lists the faces, edges and vertices of two parts that
share area, length or position at one placement of `after` in `before`'s frame. It reads both parts
and changes neither. Tests: `tests/entity_comparison.rs`.

- `ComparePose::Given` places `after` by the transform given, which the result returns unchanged.
  `ComparePose::Fit` proposes frames from lines, circles and ellipses. It scores all vertices, whole
  analytic edges and analytic surface records with overlapping boxes (planes, cylinders, cones,
  spheres and tori). It compares segment endpoints, conic frames and radii, with oriented endpoints
  for arcs. A full conic can start anywhere. This evidence ranks poses only.
  `ComparePose::FitFreeform` uses the detailed `PartMatcher::compare` search, including spline
  proposals. Both use the same ranking and vertex refinement. Identity and alignments free to turn
  stay as chosen. Neither mode filters the geometry compared at the chosen pose.
- The reported residual still measures the largest discrepancy at the returned transform across the
  vertex matches and whole or supporting edges from both the original and refined poses. A point
  excluded from the fit can still raise the residual. Entity comparison checks all records.
- Fitting fails with `CompareError::Alignment` when the matcher finds no alignment, when the best
  one could not be checked in full, and when either part is empty. The reason says how to give a
  transform. A fitted result never falls back to the identity. A given transform compares an empty
  part with nothing matched.
- `Tolerance::Default` is 1e-6 mm, or the rounding of the largest coordinate of both parts in
  `before`'s frame where larger. Each pair decides within the larger of that distance and the two
  records' own tolerances. The matcher's slacks derive from the same distance.
- Faces match where they lie on one surface, their outward normals point the same way, and their
  trimmed regions share area: a point more than the distance inside both, or a proven containment of
  one in the other, however narrow. Holes, disjoint islands, seams and period limits are respected.
  Boundary contact alone, and faces facing opposite ways, never match. An overlap no wider than the
  pair's distance, but deeper than a tenth of it, is uncertain; one shallower is contact.
- Edges match where they lie on one curve and share a stretch longer than twice the distance, or
  where each runs along all of the other. A shorter shared stretch longer than a tenth of the
  distance is uncertain; one shorter still is contact. Direction never gates a match; each stretch
  records it where known. Vertices match within the distance, every coincident pair.
- After placement, matching analytic surface records establish support and orientation only. The
  trims must still share area. Equal placed NURBS surfaces require equal splines for this shortcut,
  including knots and weights. Equal placed curves with equal ranges, lines whose endpoints agree,
  and circular or elliptical arcs whose centre, axes and sweep bound the error over the whole arc
  can match directly. Other pairs still go through geometric comparison, including partial edges.
- Other surfaces without a closed form use the coincidence predicates, asked from a point of each
  face. Where those find two faces apart, the pair is still uncertain when a point inside one face
  lies on the other's surface inside its trim, or a boundary point of one does and so does the point
  beside it furthest inside both faces, with their normals pointing the same way. A face whose edge
  only lies on the other surface, as where it stands on it, stays decided. When testing a sample
  against a NURBS surface, skip projection only if the surface bounds exclude the whole ball around
  the sample at the comparison distance plus rounding. Otherwise use the projected parameters for
  both distance and trim checks.
- With a fitted residual above rounding, records that coincide only within the distance grown by the
  residual are uncertain, and so are face overlaps and edge stretches that are shared at the
  distance but not at the distance grown by the residual. A residual above the distance, an
  ambiguous alignment and a search limit each add one comparison issue. Ambiguity alone leaves every
  pair decided.
- A face whose geometry cannot be read, such as a mesh face, is listed as unsearched, and is
  uncertain with every face of the other part whose box, grown by the distance and the residual,
  meets its own. A face with no such face is neither. Pairs are sorted and distinct; swapping the
  parts with the inverse transform swaps every pair, uncertain ones included.

## Construction

- `extrude` sweeps a sketch region along its plane's normal, either way; `revolve` turns it about an
  axis in its plane, part of the way or all the way round. The result is a closed solid that
  validates with no issues. A region with no curves, or one on both sides of the axis, is invalid.
- `sweep_helical(region, plane, axis, Helical { pitch, height, taper })` turns a region about an
  axis in its plane while moving it along the axis by `pitch` each turn, until it has moved
  `height`; a negative pitch turns it the other way (left-handed), and a taper, in radians, moves
  every point in towards the axis by its tangent for each unit it advances (out where negative). A
  line of the region along the direction its points move in the plane sweeps a cylinder, or a cone
  along a taper; other curves sweep helicoids. The edges a corner sweeps are exact helices, and the
  end faces are the region at the start and the region moved. A pitch that is zero or not finite, a
  height that is not positive and finite, a taper not less than a right angle either way, a region
  as long along the axis as the pitch or longer, on both sides of the axis, or that a taper brings
  to the axis before the height, is `Invalid`; a region that reaches the axis, within
  `BASE_TOLERANCE`, is `Unsupported`. `sweep_helical_open` takes a `Profile` and gives the sides
  alone, as the other open builders do.
- Every face of an extrusion or a revolution has its pcurves from construction, each along its edge
  with the edge's parameter.
- A face that goes all the way round has no seam edge; a profile end on the axis, within
  `BASE_TOLERANCE` of it, becomes a pole of its face.
- `cuboid`, `cylinder`, `cone`, `sphere` and `torus` are extrusions and revolutions of sketches,
  each in its own frame: a box from the origin along the positive axes, a cylinder and a cone about
  the z axis from z = 0, a sphere and a torus about the origin. Construction makes outer shells.
- An extrusion's profile may have lines, circular arcs, ellipses, and NURBS whose tangent does not
  jump, which sweep planes, cylinders and `golf_core::geometry::Extrusion`s. Other curves give
  `Unsupported`.
- A revolution's profile may have any curve whose tangent does not jump. Lines and circular arcs
  turn into planes, cylinders, cones, spheres and tori; every other curve into a
  `golf_core::geometry::Revolution` of that curve, with `v` the curve's own `u`. A curve whose
  tangent jumps gives `Unsupported`.
- Before building, an extrusion refuses as `Invalid` a loop that is open or has no curves, a loop
  that crosses itself, loops that meet within `BASE_TOLERANCE`, a hole outside the outer loop and a
  hole inside another. The region's loops run as `golf_sketch::regions` gives them.
- Where a sketch's join left a gap at a corner of a profile, the corner's vertices, the edge up the
  corner and the side faces either side of it hold the gap as their tolerance.
- `face_from_region(region, plane)` makes a part of one sheet and no body: one face of the plane,
  bounded by the region's outer loop and an inner loop for each hole, with an edge for each curve as
  drawn, also where curves are on one line or one circle. The face's normal is the plane's z axis,
  and its pcurves are from construction. It refuses as `Invalid` what an extrusion refuses before
  building, and loops that do not run as `golf_sketch::Region` says: the outer loop anticlockwise,
  the holes clockwise. Each loop's corners are made, then its edges, in the wire's order; a corner's
  vertex holds the gap a sketch's join left there as its tolerance.
- Faces are made, and keyed, in a fixed order, so that tests and callers can name a face by its
  place in `faces()` rather than by measuring it. An extrusion makes the side faces of its outer
  wire, then of each hole, one for each curve in the wire's order, then its bottom and top. A
  revolution makes one face for each curve of its profile, in order, but those on the axis. The
  primitives' faces are, in key order:

| Primitive | Faces in key order | | ---------- |
---------------------------------------------------------- | | `cuboid` | y = 0, x = `x`, y = `y`, x
= 0, the bottom z = 0, the top | | `cylinder` | the side, the bottom z = 0, the top | | `cone` | the
bottom z = 0, the side, the top unless its radius is 0 | | `sphere` | the sphere | | `torus` | the
torus |

## Lofts and sweeps

- `loft(sections, matching)` joins regions on planes, in order, into a closed solid that validates
  with no issues. Their outer wires, and each hole with the hole of the next region matched with it
  as `skin` matches holes, are cut into matched pieces by `golf_surfacing::compatible`, each set of
  pieces bounds a side face on a `Loft` surface, and the first and last regions are its caps.
  Regions with different numbers of holes, or holes that cannot be matched, are `Invalid`. Two
  sections give ruled sides, which is OCCT's loft; a section that is one closed curve gives a side
  all the way round, with no seam edge. `loft_with(sections, matching, path)` is `loft` run between
  the sections as `path` says: `LoftPath::Smooth`, `loft`'s, or `LoftPath::Ruled`, ruled from each
  section to the next, with edges round the sections between.
- `skin(sections, matching, path, capped)` lofts closed loops of curves in space, each curve given
  with the range of its `u` and taken either way along, in order round its loop; curves that do not
  join end to end within the tolerance are `Invalid`. A section's curves may close several loops:
  the one of largest area is the outer loop and the others holes, each hole run against its outer
  loop in the first section. Each hole is matched with the hole of the next section nearest it, by
  the centres of their bounding boxes' offsets from their outer loops', over the diagonals of those
  boxes, where that hole is nearest it in turn and no other is as near either; other holes are
  `Invalid`. A cap with holes must be planar. A section may instead be one open run, when every
  section is one run: the sheet between them, a closed loop among them starting and ending at one
  vertex; it cannot be capped. With `capped` each end is closed by a plane where its curves lie
  within a tenth of the tolerance of one (by the control points of each curve that is exactly a
  NURBS curve, and `Curve::deviation` of the others), and otherwise by `golf_surfacing::fill`'s
  exact surface through the curves, their ends moved onto the vertices where they meet (the face's
  tolerance holds how far that moves them), with sides starting where the section's curves join, and
  a straight pcurve for each piece that runs along its side at a steady rate. The cap faces the way
  its proven sign and the loop's turning give. A section of one closed curve whose end is capped by
  a surface that is not a plane is cut into quarters by parameter, so every section of one curve is,
  and the cap's corners are the quarters' starts. A curved cap across lines, arcs of circles and
  ellipses, polylines and NURBS curves is supported. Without `capped` the sides are one sheet.
- `sweep(region, plane, path)` carries a region along a path of `SweepPiece`s, lines, arcs and
  framed pieces, that starts on the region's plane, within `BASE_TOLERANCE` of it, across it, and
  runs on smoothly: an exact extrusion along each line, a revolution round each arc, and the sweep
  `sweep_framed` makes along each framed piece, fused. A framed piece's frame must place the profile
  at its start where the pieces before leave it, within `BASE_TOLERANCE` at the profile's reach from
  the plane's origin; otherwise it is `Invalid`. A profile not across its path, and a path with a
  corner, are not supported.
- `sweep_framed(region, frame, range, separation)` carries a region in a `SweepFrame`'s x and y
  plane along the frame over `range` of its path. Its loops may run either way and may be concave,
  and it may have holes; its curves are lines, circles, ellipses and NURBS. A curve is cut where its
  tangent jumps, and a loop of one curve other than a whole circle is cut at its middle, so that
  each piece sweeps a side face on a `Sweep`, or on a plane where the piece is a line square to a
  frame axis that stays the same all along (`SweepFrame::constant_axis`; its edges along the path
  are then built on that plane, with pcurves fitted to within a ten-thousandth of the tolerance of
  where the sides meet where 4096 spans reach that, else within a tenth), and planes across the path
  at the range's ends cap it; the faces are keyed in that order, the sides loop by loop, the outer
  first, each in the wire's order. It makes an outer shell. Where a sketch's join left a gap at a
  corner of the profile, the corner's vertices, the edge along it, the sides either side and the
  caps hold the gap as their tolerance. A region whose loops are open, cross or touch, or are nested
  wrongly is `Invalid`, as `extrude` refuses it. A profile whose sections across the path, the discs
  of its reach (across a frame axis that stays put, only its reach across that axis) within its
  bounds along the frame's x and y, cannot be proven apart by
  `golf_surfacing::validate_sweep_separation` is `Surfacing(SeparationUnsettled)`; the sections of
  the profile then lie in those, so the faces meet only at their shared edges.
- `sweep_translated(region, plane, path)` moves a region along a path of lines, arcs of circles and
  ellipses, and NURBS, joined end to end, without turning it: each point of the region follows the
  path moved to start there, so each plane parallel to the region's holds one copy of it, and the
  volume is the region's area times the path's rise along the plane's normal. The path must rise
  along that normal at every point, or fall at every point, as shown from the control points of its
  Bézier spans, halved where they do not rise; otherwise it is `Invalid`. A path that is level at a
  point, as where it starts along the plane, is refused too. A helix, of one radius or two, about
  the plane's normal rises at a steady rate; one whose axis leans from the normal is `Unsupported`.
  The faces are exact: each curve of a loop sweeps, along each piece, a side face on an extrusion of
  the piece across a line, of the curve along a straight piece, or else a NURBS surface whose
  control points are each of the curve's moved by each of the piece's; each is a plane, cylinder or
  other simpler surface where it is one within a tenth of the tolerance. Along a helix each side is
  a `Sweep` of the curve in a frame that does not turn: a `SweepFrame::shifted` frame along the line
  the helix rises by, its origin moved across the line by the helix's turning. The region at the
  path's start and end caps it. Faces are keyed loop by loop (outer first), piece by piece, in the
  wire's order, then the caps at the start and end. Holes are supported.
- `sweep_entities(part, entities, motion)` sweeps a part's own faces, edges and vertices along a
  vector (`Motion::Translate`) or about an axis (`Motion::Turn`, anticlockwise about its direction
  for a positive angle, all the way round from `TAU`), and returns `Pieces`: the part with each face
  swept into a solid, each edge into a sheet and each vertex into a wireframe line or arc, as owners
  of their own. Each face's solid is a piece of its own: the faces' solids are split against each
  other where they overlap, then against the part's solids, as `pieces` splits a target and a tool,
  the part the target; `in_tool` marks a piece inside one or more faces' solids. Where the part is
  sheets, what a face sweeps takes the face's place, and its other faces stay sheets.
  `Pieces::sheets` lists only the sheets the sweep added. Sheets kept from the input remain in the
  part. `Pieces::shared` lists the faces of the pieces on each other, among them the face two faces'
  solids share where the edge between the faces sweeps it. The edges of a face swept, and the
  vertices of a face or edge swept, add nothing. Faces are planar, with lines, arcs of circles or
  ellipses, or NURBS curves for edges: a translated face is `extrude` where the motion is along its
  normal and `sweep_translated` along one line otherwise; a turned face is `revolve` where its plane
  holds the axis, each side of the axis turned on its own and the two fused where the axis crosses
  the face. About an axis neither in its plane nor along its normal, the face is cut along the line
  where points of its plane move along it, and each side is swept in equal steps of at most a
  quarter turn, each step a solid bounded by the side where the step starts and ends and by what its
  curves sweep; the steps and sides are fused, so a turn that sweeps back through itself gives the
  space it passes through. An edge that is a line, an arc of a circle or an ellipse, a polyline or a
  NURBS curve sweeps exactly. An edge that is a sinusoid (`meet::Track::sinusoid`), such as a helix
  of its own or one a Frenet frame carries a profile's corner along, sweeps exactly where it is
  translated, an extrusion of its projection across the translation, or for a circular helix
  translated along its axis a piece of its cylinder; a circular helix turned about its own axis
  sweeps a piece of its cylinder, or a band of it for a whole turn. Any other edge, and a sinusoid
  turned about another axis, sweeps a cubic B-spline within its tolerance of it where the fit is
  checked. A translated line sweeps a parallelogram; a turned line the faces `revolve_open` gives
  for it where it lies in a plane with the axis, cut where it crosses the axis, a line along the
  axis stays itself, and a line skew to the axis sweeps part of a hyperboloid of one sheet. The
  surfaces any other curve sweeps, and a line skew to the axis, are exact NURBS: the curve's control
  net carried along each control point's arc or line, the curve cut where the axis crosses it. An
  arc of an ellipse or a NURBS curve whose control points are within its tolerance of a plane is in
  that plane. An arc across an axis through its centre, turned more than half a turn, would cover
  its sphere twice and is `Unsupported`; across an axis in its plane off its centre, its pieces
  sweep different surfaces and are built at any angle. A positive angle turns anticlockwise looking
  against the axis. A sweep that stays in a plane gives what it covers there: a face moved in its
  plane or turned about its normal sweeps the sheets of the area it passes over (the face at its
  start and end and the areas the pieces of its boundary moving away from it sweep, fused), as does
  an edge turned about an axis across it, or a planar edge moved along its plane or turned about its
  normal; a curve is cut into those pieces where the motion runs along it, found within its
  tolerance; an edge moved along its line sweeps a wireframe line, an arc turned about its own axis
  a longer arc, and a vertex on the axis stays a point. Faces are swept only of a part whose owners
  are all solids or all sheets.
- `sweep_translated_open(profile, plane, path)` makes the side faces of `sweep_translated` without
  the caps, keyed in the same order: a part of sheets, one for the sides of each of a region's
  loops, or one for the sides of an open chain, each of whose curves sweeps a face along each piece.
  It refuses what `sweep_translated` refuses, and a chain that is closed or meets itself.
- A loft's sections are matched one to the next: each turns the same way as the one before about the
  way from it, and starts where its points at equal shares of length are nearest the one before's.
  `LoftMatching::Curves` matches each curve with the one in the same place round the next section
  instead, so that lines are ruled to lines and arcs to arcs. Each cap faces away from the section
  beside it.
- A side face between two sections that is a plane, cylinder or cone within a tenth of the tolerance
  is that surface, its tolerance holding how far the loft was from it, and the rulings beside it are
  lines.

## Fillets and chamfers

- `apply_fillet`, `apply_fillet_cut` and `apply_chamfer` take an open operation. Each validates its
  candidate. The caller can read the result before committing or applying another edit.
- `chamfer_two_distances(part, edges, [first, second], reference)` bevels as `chamfer` does, `first`
  back along the face `reference` and `second` along each edge's other face. Two different distances
  with no reference, or an edge that does not bound it, are `Invalid`.
- `chamfer_offsets(part, edges, [first, second], reference)` (and `apply_chamfer_offsets`) bevels by
  a face `first` from `reference` and `second` from each edge's other face, measured along each
  face's normal: the face runs where the two faces, moved into the solid by their distances (out of
  it at a concave edge), meet, and joins that curve's feet on the two faces. It takes the distances
  and reference as `chamfer_two_distances` does, and the edges `chamfer` takes, where the result is
  the bevel of the setbacks to those feet. It also takes a closed edge alone at its vertex and alone
  in its loop on each of its two faces that is not such a whole circle, as where a plane cuts a
  cylinder aslant: its bevel is the ruled surface between the feet, each face taking the closed
  curve of its feet in place of the edge, the contacts made and proven as the step for any two faces
  makes them (below); its new edges and face have the larger of the faces' tolerance and the
  contacts' proven distance. Any other set of edges `fillet` rounds is bevelled by the step for any
  two faces, as below, a sheet's edges among them. A set in which a convex and a concave edge share
  a vertex is bevelled in two passes as `fillet` rounds it, except that the convex chamfers are
  carried on only along the edges where the concave chamfers meet a face of a convex edge that they
  do not join: the concave chamfer meets the faces it joins at an angle, and its edges along them
  are not bevelled. A distance at which the moved faces do not meet in one closed curve inside both
  faces is `Invalid("a chamfer too large for the faces beside it")` or
  `Unsupported("a chamfer whose spine does not close")`, and one past a face's radius of curvature
  everywhere, along one principal direction or both, which turns the moved face over, is
  `Invalid("a chamfer too large for a face's curvature")`. A face loop the band taken off a face
  leaves outside the face is `Unsupported("a blend reaching another feature of the face")`, as one
  the band's new edge crosses is.
- `fillet(part, edges, radius)` rounds and `chamfer(part, edges, distance)` bevels straight edges
  between planes, convex or concave, at vertices of three edges whose faces are planes. The result
  is a new part that validates with no issues and meshes closed.
- Edges whose faces meet tangentially at their middles, their normals' angle's sine within 1e-9,
  have no corner and are left as they are, and so are seams, where one face meets itself smoothly; a
  selection of only such edges is `Invalid("no edges to blend")`. A seam along which its face meets
  itself at a crease, its normals from the two sides not smooth by that test, is
  `Unsupported("a blend of a seam along which its face meets itself at a crease")`.
- Each edge becomes a cylinder (fillet) or a plane (chamfer); each face keeps its plane with its
  lines moved to where the blends meet it. A blend ends on the third face at a vertex of one blended
  edge, along the mitre with the other blend at a vertex of two, and on a sphere or a plane through
  the three corners at a vertex of three.
- A coedge whose ends are not corners of a blend keeps its edge, curve and tolerance; the edges a
  blend makes or moves are exact, with the base tolerance. Each has its exact pcurve where one is
  known: lines and arcs on planes, and lines, circles and ellipses on cylinders.
- They also blend whole circles: a closed edge with no other edge at its vertex, a loop on its own
  in each of its faces, between a plane square to its axis and a cylinder or cone about that axis,
  either way round and convex or concave. The blend is a torus, or the fillet's arc turned about the
  axis where the ball's centre is no further from the axis than the radius, for a fillet, and a cone
  for a chamfer. Each face takes a circle where the blend meets it, in place of the edge. Circles
  are blended before lines chosen with them.
- They also blend chains of lines and arcs on a plane that meet one another tangentially, as round
  an extruded sketch with rounded corners: each line beside a plane, each arc beside a cylinder or
  cone about its axis, and at each vertex a straight third edge between the side faces, which are
  tangent there. A line's blend is a cylinder or plane along it, an arc's a torus, turned arc or
  cone about its axis. Where the blend meets the plane on the axis, as a fillet or chamfer as large
  as the arc's radius does, it meets it at one point: a fillet's is then part of the sphere about
  its ball's centre, and a chamfer's cone has its apex there. Neighbours end on one section across
  the edges, and each third edge is shortened to where the blends meet it. Open chains end on planes
  perpendicular to the edge tangent, with straight edges long enough to hold both contacts; their
  caps take the blend section. Chains holding an arc are blended after circles and before the other
  lines.
- Chamfers also bevel an edge of any other curve on a plane beside a face swept from it along the
  plane's normal. The contact on the side face is the edge moved along the normal, at the same
  parameters; the contact on the plane is the edge's offset in the plane, fitted to the base
  tolerance; the chamfer is the ruled surface between them. Each open end is on a plane, which need
  not be square to the edge: each contact ends where it crosses that plane, the edge carried on past
  its end where the plane leans away from it, so the end ruling lies in the plane. A chamfer too
  large for the side face's curvature is invalid; a contact that runs on past the end plane on the
  inside of the edge's end, and a varying law along such an edge, are `Unsupported`.
- `fillet` also rounds, last, the sets of edges joined at their ends that those steps do not take,
  between any two faces whose surfaces `fillet_between` moves. A set goes to those steps where it is
  a whole circle they blend, holds an edge where a law fillet meets a plane, holds an arc and is all
  lines between planes and arcs between a plane and a cylinder or cone about the arc's axis, no two
  of them meeting at a vertex of theirs alone, no three at one vertex, each two at a vertex meeting
  tangentially, with its open ends on planes square to it that the edges on its faces there run
  into, or is all lines ending at vertices of three edges whose faces, and the faces and edges at
  whose vertices, are planes and lines, no two of whose blends reach the third edge at a vertex at
  different points; this is decided from those kinds and the blends' contacts before any set is
  blended. A sheet's edges all go to this step. A set in which a convex and a concave edge share a
  vertex is rounded in two passes: first its convex edges where they are fewer than the concave ones
  at every vertex where both meet, and otherwise its concave edges; then its other edges with the
  edges where the first rounds meet the faces of those edges at those vertices, the same way, which
  carry their rounds on round the first ones. In each other set no vertex is shared by more than
  three edges, and a closed edge shares its vertex with none but seams: a seam at a closed edge's
  vertex runs on to where the round touches its face. Three edges share a vertex of theirs alone, of
  three faces, all convex or all concave: the ball touching the three faces, solved by Newton steps
  from a point inside the corner, closes it with the part of its sphere between where it touches
  them, each round ending on its great circle between its faces; a ball touching them on one great
  circle is `Unsupported("a corner whose ball touches its three faces on one great circle")`. Two
  edges share a vertex of three edges whose third is between faces that meet at an angle: the rounds
  end at the ball touching all three faces, on the shared face, and at the point of the third edge
  each reaches, and meet along the curve where they cross, each point of it solved to rounding on a
  circle of one round and fitted, its distance from each round proven as an end cut's is. With three
  planar faces and a section no longer than a quarter turn, their crossing can use an exact ellipse.
  Its distance from each cylinder is bounded by the coefficients of its squared radial distance,
  with placement rounding included. The fitted curve remains available when that rounding exceeds
  its share of the tolerance. Where both reach the third edge at one point within the tolerance, the
  curve ends there. Otherwise it ends where it leaves the part, on the side face of the round that
  reaches the edge outside the other (a point is outside a round where it is further than the radius
  from the ball through it, between that ball's contacts): that round's contact on its side face
  ends there, and the other round runs on to the third edge, cut by that side face as an end is, the
  third edge ending where it reaches it. At concave edges that cut is on the side face's surface
  carried on past its edges, and the side face takes it. Two edges share a vertex of theirs alone,
  between the same two faces, or a vertex of three edges where they share a face and the third edge
  is between faces that meet smoothly; there the ball touches the shared face and the third edge,
  its centre found by secant steps along that edge, both rounds end on its circle between its
  contacts, in the plane through its centre square to both spines, and meet tangentially, and the
  third edge ends where the ball touches it. That circle's distance from each round is proven: the
  distance from its centre to the round's path at the nearest point, plus the radius times `√2`
  times the sine of the angle between the circle's normal and the path there, plus how far its
  contacts are from the radius, plus the quarter of the tolerance the pipe's frame takes. The secant
  steps stay on the third edge (`Unsupported("a blend reaching another feature of the face")`), and
  its faces must meet smoothly at the vertex as well as half way along it. Other vertices shared by
  chosen edges, and a closed edge sharing its vertex, are
  `Unsupported("blends of edges that meet at a vertex, beside faces that are not planes")`; a convex
  edge joined to a concave one is `Unsupported("blends meeting at a vertex that curve both ways")`,
  and faces that are not tangent where the ball touches the third edge
  `Unsupported("blends meeting at a vertex where their faces are not tangent")`. Any other end is a
  vertex whose faces go round it once
  (`Unsupported("blending at a vertex whose faces do not go round it once")` otherwise): the round
  is cut by each face round it other than its own, in order, between where the edges between them
  cross the round, found by secant steps along each edge, and each of those edges ends there; seams
  at the vertex end where the cut or contact on their face crosses them. Where an edge's face meets
  the third face at the vertex in a concave corner, the edge between them, a line or a curve that
  goes round, runs on past the vertex to the round. At a concave planar ledge, one end face can
  share a contact plane with the opposite normal. The round ends on the other end face when that
  face is perpendicular to the edge. This face extends to the round, and a new straight edge joins
  the second contact to the original vertex. At a vertex of three edges where one of the edge's
  faces runs on smoothly into the third face, the round is cut by the third face where the other
  face's contact crosses it past the vertex; a crossing there outside the other face gives way to a
  crossing short of the vertex inside it, where the contact leaves the face. The smooth face's
  contact ends where it reaches the smooth edge, found by secant steps on its distance from the
  edge; otherwise the round ends on the plane through the vertex square to the edge, which closes it
  with a planar face between the round and the two faces, and those faces end along where the plane
  meets them (a line where that is on a plane, cylinder or cone, otherwise as `face_face` traces
  it). Where the plane holds the smooth edge, that edge ends at the contact and its part past it
  bounds the third face and the planar face. At a vertex of a sheet where each of the edge's faces
  ends at a free edge, the round ends along the line between where its contacts cross those edges in
  the round's parameters, exactly on the round, and the free edges end there. A round turned about a
  circular spine and cut at an end by a plane through the spine's axis to rounding ends on its
  circle there, what rounding leaves added to its error; another plane is cut as `face_face` traces
  it. The ball is inside the solid at a convex edge and outside it at a concave one; its centre runs
  along the piece of the curve where the two faces, moved by the radius as `fillet_between` moves
  them, meet that holds the centre of the ball at the edge's middle. For an open edge the faces are
  first carried on 4 radii past their boxes of parameters, at the slowest speed sampled over the
  box, and 8 where the round's ends are not found: a NURBS face along its end spans' polynomials, an
  extrusion of an open NURBS section along its section's, as the NURBS surface of the same
  parameters it is over the heights reached, others as far as their surfaces run, stopping a
  sixteenth of that step short of a point their surface comes to, as a cone's apex or a sphere's
  pole, unless the face reaches it. On a spine that closes, an open edge's ends are taken on the
  turn nearest its middle. The round is a cylinder about a straight piece or a surface turned about
  a circular one where the faces' kinds keep its section, as `fillet_between` decides; its contacts
  are then the line or circle through the foot of the ball's centre on each face, as far from the
  round as the traced spine is from its contacts. Otherwise the round is the pipe about a path
  fitted through the centres of the balls solved in the planes across the spine, two faces for a
  closed edge; for an open edge, over the part of the spine between its ends and the reach past
  each. On a pipe, each contact is a cubic through the feet of the path's points on the face, whose
  pcurve on the face is fitted to those feet and shares its `u`. Its distance from the pipe about
  the path is proven from the Bernstein coefficients of `|x - c|² - r²` and `(x - c) · c'`
  (`golf_surfacing::tube_error`), and its distance from the face either from the face's implicit
  form (a plane, cylinder, sphere, cone or torus, `golf_surfacing::implicit_error`) or, on a NURBS,
  extrusion, revolution, loft, sweep or offset face, from the curve its pcurve raises: the larger
  gap at a piece's ends plus `h²/8` times a bound on the second derivative of the gap, from the
  piece's control points and the surface's and pcurve's derivative bounds (a NURBS surface's from
  its Bézier patches, the others' from `Surface::box_derivative_bounds` over the box the piece's
  parameters may reach), the piece halved until it meets the need; a piece whose parameters may
  reach past the end of a parameter of the face's surface that is not periodic has no bound, and is
  halved where a smaller piece may have one. The pipe's path is proven the same way against each
  face moved to the ball's centre, at the point of the moved face the contact's pcurve gives: each
  centre is within that distance of both moved faces, so each circle of the pipe is the ball of the
  radius touching both faces to within it. All three are within the tolerance less the quarter the
  pipe's frame takes; the largest plus that quarter is the edge's tolerance. A pipe past an end that
  a face cuts runs on half as far as the faces are carried on. A face of another kind is
  `Unsupported("a fillet on a face whose distance from the round's curves cannot be bounded")`. Each
  face takes the contact in place of the edge. At each end, the round is cut where it crosses the
  third face: where that face is a plane square to a pipe's path through its point there, along the
  arc of the pipe's circle in it; otherwise as `golf_core::intersect::face_face` finds the cut. Such
  a cut in closed form is exact; a spline cut's distance from the third face and from the round is
  proven as a contact's is, from the pipe about the path over the part of it between the feet of
  each piece's ends, and must be within the tolerance
  (`Unsupported("a fillet whose end cannot be bounded within the tolerance")`). The third face takes
  the cut in place of the vertex; the edges between it and the round's faces end where the ball
  touches them, within the round's tolerance and their own, and an open edge whose ends both come to
  one point that way is taken whole. Other points within the rounds' tolerance are one vertex, and
  the spine's piece is the one within the tolerance and its trace error of the ball's centre.
  Errors: those of `fillet_between`'s spine (a radius past a face's curvature among them); an end
  vertex not of three edges or three faces; a third face that meets either face smoothly where the
  next edge is not chosen, `Unsupported("a blend ending at a smooth vertex")`, or whose cut there is
  not within the tolerance,
  `Unsupported("a blend ending at a smooth vertex, whose cut there cannot be bounded within the tolerance")`;
  a surface that cannot be carried on far enough,
  `Unsupported("a fillet whose ball runs past a face's surface")`; a round that does not cross its
  third face, `Unsupported("a fillet's end that does not cross its end face")`; a round that reaches
  past an edge beside it or leaves a face's loops crossing,
  `Unsupported("a blend reaching another feature of the face")`; contacts that cannot be fitted
  within the tolerance, `Unsupported("a fillet whose contacts could not be placed on its pipe")`;
  and a round that meets, with `face_face`, a face of the part whose box meets its own and that
  shares no vertex with it, `Unsupported("a fillet that cuts another face of the part")`. Varying
  fillets and plain chamfers of such sets are refused as before.
- `chamfer_offsets` bevels, last, the sets those steps do not take, decided as `fillet` decides (a
  closed edge the rims' step takes, below, stays there). Each face is moved by its own distance, and
  the chamfer is made where the round would be, with the line between the ball's feet in place of
  its arc. On a straight or circular spine whose faces keep its section it is a plane, cone or
  cylinder through the contacts, the line or circle through the feet; otherwise it is the ruled
  surface between the contacts, which are its sides. A contact is exact to rounding where the spine
  is a circle or ellipse in closed form and the face a plane, or a cylinder about an axis the spine
  keeps one distance from: the ellipse of the spine's feet. Over a whole spine, a contact whose
  traced pcurve is a line, circle or ellipse on its face is that curve. Otherwise it is fitted, its
  distance from its face proven as a pipe's contact's is. Each contact but the exact ellipses is
  proven to be where a ball touching both faces to within its tolerance touches its face. An end on
  a plane is the line between the contacts' ends where that line is proven within the tolerance of
  both the chamfer and the plane; otherwise the end is cut as a round's is. Two chamfers meet along
  the curve where they cross; three close their corner with the plane through the feet of the ball
  touching the three faces. A chamfer is refused where a round would be, with
  `Invalid("a chamfer too large for a face's curvature")` for a distance past a face's curvature and
  `Invalid("a chamfer too large for the faces beside it")` where the moved faces do not meet.
- `fillet_linear(part, [(edge, [start, end])])` (and `apply_fillet_linear`) rounds each edge with a
  radius that changes linearly from `start` at the edge's start vertex to `end` at its end vertex.
  Edges whose two radii are equal are rounded as `fillet` rounds them, one `fillet` per radius, in
  groups of equal radius. If an earlier group consumes a selected edge, the operation returns
  `Unsupported`. An edge whose radii differ, at vertices that no other edge given shares, is a line
  between two planes, convex or concave, ending at vertices of three planes, or an arc in a plane
  beside a cylinder or cone about its axis, ending on planes square to it (`Unsupported` otherwise).
  Along a line the blend is a cone, the envelope of the balls; it touches each face along a line
  through the feet of the end balls' centres, and ends on each end face in an arc of an ellipse, or
  a circle where the face is square to the cone's axis. An end face that would cut a parabola or
  hyperbola, or meet the axis past the apex, is `Unsupported`. Along an arc the blend is
  `fillet_law`'s face along a chain, of the linear law.
- `fillet_law(part, edges, RadiusLaw { knots, radii })` (and `apply_fillet_law`) rounds each edge
  with a radius that follows a B-spline of degree 1 to 3 along it: `radii` are its control values
  over the clamped `knots`, whose first is at the edge's start vertex and last at its end, placed in
  proportion to length. No edges, malformed knots and control radii that are not all positive are
  `Invalid`. Equal control radii round the edges as `fillet` does. Otherwise each edge is a line
  between two planes ending at vertices of three planes no other edge given shares, as for
  `fillet_linear`, or the edges that share vertices, and arcs, are chains of lines and arcs on a
  plane that meet tangentially, each beside a plane or a cylinder or cone about the arc's axis,
  whose open ends are on planes square to it (`Unsupported` otherwise). Along a chain each section
  square to an edge is the arc of the law's radius there touching both faces, the section of radius
  one scaled about the edge: one face along each edge, a rational surface through those sections,
  tangent to both faces. Along a line the face is exact. Along an arc the law is followed in the
  arc's rational parameter by a polynomial: the law at the angle the arctangent's series gives, kept
  to a fixed degree, its error proven within a solver's share (`rounding::stop`) of the edge
  tolerance, with the face through those sections exact. Two edges meet on the section they share.
  Where their radii differ there, the smaller section is inside the larger, and a plane face between
  the two closes the step: it meets the plane along the segment between the two contacts there, and
  the smaller blend's side face along the segment of the third edge between theirs. Along a line
  alone each stretch where the law is smooth is one face: a cylinder or cone where it is linear (a
  law of one linear span gives `fillet_linear`'s cone), and otherwise `golf_surfacing`'s exact canal
  surface. The canal ends on each end face in `Canal::plane_cut`'s fitted curve, whose proven
  distance from the end face and the canal is within a solver's share (`rounding::stop`) of the edge
  tolerance, over each piece of the law its balls are on. The canal's surface runs past the cut, by
  the range in `s` of the balls the cut is measured to and the fit's bound; a radius that would not
  stay positive over that, and a cut whose balls reach past the stretch's other end, are
  `Unsupported`. The fillet touches each face along the law's curve drawn on it, exactly. Where the
  law's slope rises at a knot, a band of the ball there joins the two stretches, between the circles
  they leave it on; where it drops, two cones or cylinders meet in the plane curve their shared ball
  gives. A drop next to a curved stretch, or whose curve would run past either stretch beside it, is
  `Unsupported`. A law whose envelope may fold is refused.
- `chamfer_law(part, edges, RadiusLaw { knots, radii })` (and `apply_chamfer_law`) bevels each edge
  with a face set back along each face by a distance that follows the law, run as `fillet_law` runs
  it: the ruled surface, exact, between the contacts of the balls whose contacts are that far back,
  one face for each stretch where the law's slope does not jump, meeting the next along the line
  between the contacts there. Along a chain each section square to an edge is the line between the
  points the distances back, made as `fillet_law` makes its chains. Equal control distances bevel as
  `chamfer` does. A varying chamfer's end faces must be square to its edge (`Unsupported`
  otherwise).
- `fillet_between(first, a, second, b, FilletBetween { radius, sides, section, arc })` returns a new
  part holding the fillet between face `a` of `first` and face `b` of `second` (the same part twice
  is allowed), each in its part's frame, without changing them: the face a ball of `radius` makes
  while it is on side `sides[i]` (`Front`, where the face's normal points, or `Back`) of each face
  and touches both inside their bounds. Its section is the ball's arc between the contacts
  (`Circle`) or the line between them (`Flat`). `arc` (`FilletArc`) picks the arc of a `Circle`
  section: the shorter arc of the ball's circle (`Short`), that arc reflected about the line between
  the contacts (`Mirror`, a groove of the radius about the ball's centre reflected, crossing the
  faces at the contacts), the longer arc of the ball's circle (`Complement`), or the longer arc of
  the reflected circle (`MirrorComplement`). Each face is moved by the radius along its normal
  (`golf_core::intersect::offset_face` with `OffsetBases::Every`, so a face of any surface kind
  `offset_surface` then moves is taken: planes, cylinders, cones, spheres, tori, revolutions,
  extrusions, lofts, sweeps, offsets and NURBS whose tangents do not jump), and the ball's centre
  runs along the curves where the moved faces meet (`face_face`); each piece is one sheet, whose
  normal agrees with face `a`'s where they touch, or with that normal reflected about the line
  between the contacts for a mirrored arc. The surfaces below are the same with the section's
  centres reflected, and with the longer arc, except the pipe. A straight piece along which the
  contacts keep their place about it gives a cylinder about it (`Circle`) or the plane through both
  contacts (`Flat`); such a circular piece gives a torus, or the ball's arc turned about the
  circle's axis where the ball reaches past it (`Circle`), or the cone, plane or cylinder through
  both contact circles (`Flat`). Any other piece gives the pipe about it, a whole circle of the
  radius swept along it with a rotation-minimising frame, between the two contacts (`Circle`), or
  the ruled loft between the two contact curves (`Flat`). For a mirrored arc, each circle of that
  pipe is reflected in its plane about the line between the contacts there: the sweep's frame is
  shifted (`SweepFrame::shifted`), so its circles stay in the planes square to the path, by a fit of
  the sum of where the ball centred at the spine's same `u` touches each face, less the circle's
  centre, in the circle's plane. The fit's distance from that is proven within a quarter of the
  tolerance, not sampled: over each part of the path where the fit, the frame and the contacts'
  pcurves have continuous second derivatives, it is at most the larger distance at the part's ends
  plus the part's length squared over 8 times a bound on its second derivative, from the fit's
  control points, the frame's proven derivative bounds, the pcurves' and the faces' derivative
  bounds over the parameters the pcurves reach; parts are halved until the bound is met. A closed
  piece's pipe is two faces, cut half way along it; its loft is one face all the way round. A spine
  whose curvature jumps is refitted within a quarter of the tolerance first. A clamped, non-rational
  spline path of at least four control points is turned at each end to the direction square to both
  faces' normals there, moving it at most another quarter; other paths are not turned. Each contact
  on a pipe is where the ball touches its face in the plane of one of the pipe's circles. A piece's
  contacts keep their place about a straight piece where each face is a plane, a cylinder along it
  or a cone with a ruling along it, and about a circular piece where each face is a plane square to
  its axis, or a cylinder, cone, sphere, torus or surface of revolution about that axis, each to
  within the tolerance over the piece; this is decided from the faces' kinds. How far a pipe's
  contacts are from where the ball touches the faces is found at 129 points, not between them. A
  pipe face's tolerance covers that distance. The distance allowed is the sum of these terms: twice
  how far the traced spine is from its contacts (within the tolerance), the path's distance from the
  spine, a quarter of the tolerance for the contacts' pcurves, and a fortieth for placing them in
  the circles' planes; then the square of how far along the spine a contact's ball is from its
  circle's over the radius, which must be at most a quarter of the tolerance; and rounding. On a
  mirrored pipe a contact is as far from its circle as the other contact is from the plain pipe's,
  so the square term is the other contact's, and the other contact's placing, the offset fit's
  proven distance, and the distance between its reflected centre and the one from the contacts
  placed in the circle's plane are added. Errors: a radius that is not positive and finite, a `Flat`
  section with an arc other than `Short`, faces that do not both meet a ball of the radius, faces
  moved onto one surface, faces tangent where the ball touches them, a ball too large for a face's
  curvature (a face moved by the radius that folds, or that is turned over because the radius is
  past its radius of curvature everywhere, along one principal direction or both, against the face's
  own surface, as `TurnedOver::of` says), a face whose parameters do not run across each other
  somewhere, a face with no loops, and a face moved by the radius that is not proven regular within
  the boxes allowed are `Invalid`; a face of triangles (which has no surface to move), a surface
  `offset_surface` cannot move (one of curves with no derivatives or whose tangent jumps inside the
  face), a trim curve that cannot be moved, contacts that cannot be mapped back onto the faces, a
  face with no normal where the ball touches it, a radius not below the spine's radius of curvature
  (as `Sweep::new` bounds it), a mirrored pipe whose circles reach past it (each reaches the radius
  plus its centre's distance from the path), a blend that reaches its axis, a ball centred on its
  circular spine's axis, a flat section whose contacts are not about one axis, a spine that cannot
  be made smooth enough to sweep, a spine that cannot be traced, contacts that turn more than a
  quarter turn about the spine in a 128th of a pipe's piece, a pipe whose contacts are further from
  where the ball touches the faces than that sum, a pipe on which a contact's ball is so far along
  the spine from its circle that the square term is above a quarter of the tolerance, a contact
  whose steps along a pipe do not reach the plane of its circle, a face where whether its moved face
  is turned over cannot be decided (its tangents or the moved face's parallel to rounding, or a
  point of the face that does not map onto the moved face), and a closed pipe whose contacts where
  its last piece ends are further from its first's than their pcurves' fits and placing allow, and a
  mirrored pipe whose offset's fit has no proven distance within a quarter of the tolerance (a
  contact pcurve other than a line, circle or spline, a face whose derivatives have no proven bounds
  over the parameters its contact reaches, or a fit that strays between the points it was fitted
  at), are `Unsupported`.
- `fillet_cut` explicitly requests a cutting fillet. If `fillet` refuses a blend, callers may try
  this separate operation on the retained input. Convex edges are cut from the part: a line between
  faces made of lines along it, as a plane, a cylinder along it or a sweep of a line along it, and
  an arc between faces turned about its axis, alone or in chains that meet at sharp corners. In the
  section across the edge, a line's, or through its axis, an arc's, the ball's centre is found by
  Newton steps on its distances from the two surfaces; the region between the faces and its arc,
  closed outside the part, is extruded along the line or turned about the axis. The tools of all the
  edges are fused and the result is one cut, so that blends meeting at a corner meet where they
  overlap. At a corner the part turns three quarters of the way round, the surface left is the
  higher of the two blends: the part both tools take, each run on past the corner, is taken too. At
  an end where no other chosen edge meets it, a tool runs on four radii past it, so that the blend
  ends where it leaves the part, which every other edge at that vertex must close round convexly.
  Each blend face, and each edge and vertex the tools make, has its edge as its source. The cutter's
  boundary edges do not continue the selected edge. Where only that attribution remains, the
  selected edge is unresolved. A spline edge in the plane of one of its faces has a tool swept along
  its curve, carried on past its ends, in the frame whose x axis is the plane's normal. Chamfers are
  not cut. Cutting fillets return their own refusal reason: edges that are neither a line, an arc
  nor a spline in the plane of one of their faces; an end where the other edges do not all meet
  convexly; blends meeting at a corner the part turns more than half way round other than three
  quarters, at a vertex where their edges share no face, or more than two at a vertex; a ball that
  cannot be placed, or that touches a face outside it at the middle of the edge; faces whose
  surfaces do not carry the ball's contact along the edge; and a cut that leaves a face of a tool
  other than its blend, or cuts a face other than the chosen edges' faces and those round their
  ends. The cut's invalid errors, such as a tool whose profile bounds no region, are given as they
  are.
- The tool path also fillets isolated concave lines and arcs by fusing material onto the part. The
  ball lies outside both faces, with its contacts on their surfaces along the whole edge. Open ends
  terminate on planes, or on cylinders for straight selected edges. The entire selected edge must
  stay on the retained side of each end surface. The tool is clipped to those surfaces. Blend faces
  trace to the selected edge; cap extensions keep the original face's source. Concave blends meeting
  at a vertex, mixed convex and concave tool selections, and other terminating surfaces are
  unsupported. A tool that leaves no blend face for a selected edge is refused.
- Not supported by the face-by-face path: curved faces or edges at a blend's corners, other
  vertices, blends at one vertex that curve both ways, a blend of a circle that reaches its axis, a
  chain of lines and arcs that branches, meets at a sharp corner, or ends without a supported planar
  cap, and a blend that reaches another feature of a face: one whose loops would cross, or a
  circle's blend that reaches a point of another loop of the face, unless the fillet can be built
  with tools as above. A blend too large for the edges beside it is invalid, as is a circle's blend
  that leaves a face no room before the next circle about the same axis.

## Offsets, shells and drafts

- On parts made of planes, each moves face planes and finds each vertex where its planes meet. At a
  vertex of more than three faces, the three that meet most squarely give the point, and a vertex
  whose other planes pass further than `BASE_TOLERANCE` from it is `Unsupported`. A move that takes
  faces past an edge between them, or past each other, so that a face's loops turn round, bound no
  area or cross, is invalid. A moved face's tolerance rises to how far its vertices are from its new
  plane, where that is more.
- `offset(part, distance)` moves every face out by the distance, in where it is negative, and rounds
  the edges the move opens (convex ones going out, concave ones going in) about where they were,
  with spheres at corners whose edges all open: OCCT's offset with arcs. It moves sheets as
  "Thickening" describes, and they stay sheets. A distance that is zero or not finite, and a part
  with no body or sheet, are `Invalid`, for `offset_sharp` too.
- `offset_sharp(part, distance)` moves every face as `offset` does but rounds nothing: each edge,
  convex or concave, is where its two moved faces, extended, meet, and each vertex where its moved
  faces meet, as SMLib's offset with extended convex edges makes them. A box offset either way is a
  box with each face moved by the distance. A face moved to nothing or past a neighbour is invalid,
  as above. A sheet moves as `offset` moves it, but one with a crease whose faces move apart is
  `Unsupported`.
- `shell(part, thickness, openings)` cuts from the part its inward offset. An opening whose edges
  with the walls are all convex is moved out so that the cut passes through it; one with a concave
  edge stays on its plane, as moved out it would cut into the wall there. Openings must be faces of
  the part.
- `shell_outward(part, thickness, openings)` cuts the part from its outward offset, so the part
  becomes the cavity and the wall is outside its faces. The offset rounds the edges it opens, as
  `offset` does. An opening whose edges with the walls are all concave is moved in so that the cut
  passes through it; one with a convex edge stays on its plane, and the walls end there. Openings,
  selection of solids, sheets and failures are as for `shell`.
- `shell_outward_sharp(part, thickness, openings)` is `shell_outward` with the outward offset made
  as `offset_sharp` makes it.
- Each of them first takes a seam, an edge one face uses twice, out of its face, as golf's own faces
  that go all the way round have none, so imported faces move as golf's do.
- `draft(part, faces, neutral, angle)` turns each face about where it meets the neutral plane, a
  positive angle leaning it in along the plane's normal. A plane stays a plane, a cylinder whose
  axis is along the plane's normal becomes a cone about that axis, and an extrusion along the
  plane's normal becomes a `Sweep`. The angle must be less than a quarter turn either way, and the
  plane must have a direction.
- `extrude_tapered_rounded(region, plane, distance, angle)` builds the solid a region sweeps along
  its plane's normal with its sides turned by `angle` about where they meet the plane, in where it
  is positive, so each section across the normal is the region moved out by `-z tan(angle)` at
  height `z`. A line sweeps a plane and an arc a cone about its circle's axis; any other curve
  sweeps a `Sweep` surface, the straight line from the curve to where it is moved at the top carried
  along it in a frame whose x is the normal, and the top of its side is a cubic fitted within half
  the base tolerance of the moved curve. Where two sides move apart at a corner, a cone about the
  normal with its apex at the corner joins them, tangent to both along the lines up from the corner,
  and the top has an arc there. Two sides that close in at a corner meet along the curve from the
  corner to where their moved curves meet at the top: a line between two lines, and otherwise a
  conic (a plane and a cone, or two cones about the normal that move out alike, meet in a plane),
  made the rational quadratic through its ends with their tangents and through one more point on the
  arc's cone. Where one of the sides is another curve's, they meet along a cubic fitted within half
  the base tolerance of where the moved curves meet, found by Newton steps at each height. Sides
  that meet smoothly share the line up from the corner. A curve other than a line or an arc whose
  curvature jumps, or that closes a loop on its own, is `Unsupported`; a side that shrinks to
  nothing, an arc whose radius or turn does, a curve's side that folds, sides whose moved curves
  part, a corner that turns straight back, or a top whose loops meet, is `Invalid`. The faces are
  keyed loop by loop, outer first, each corner's cone before the side after it, then the region and
  the top. `taper_opens_corners(region, angle)` says whether any corner opens, so gets a cone.
- On other parts whose edges are lines and circles, each face moves to its offset surface (the same
  kind for planes, cylinders, cones, spheres, ring tori and arcs turned about an axis, an `Offset`
  otherwise), or for a draft a plane turns and a cylinder along the plane's direction becomes a
  cone. An edge between faces tangent along it that move alike moves with them; any other edge of a
  moved face is where the new surfaces meet, nearest where it was, which must be a line or circle,
  or, between a plane and a cylinder or cone, the conic where they meet: an `Ellipse` once round, or
  a parabola, or the nearer branch of a hyperbola, as the rational quadratic NURBS over the box
  searched round the old edge. A vertex is where one of its new edges meets the new surface of a
  face it is not on, the pair that meet most squarely, or, where every face at it moves alike and
  all are tangent there, where they take it. At a vertex of more than three faces, every new surface
  must pass within `BASE_TOLERANCE` of that point, or the move is `Unsupported`. An edge of faces
  that stay, ending at a vertex that moves, is trimmed to it.
- A face on an extrusion moves by an offset to the exact `Offset` of the extrusion, its open NURBS
  section carried on four times the distance past each end (once, then not at all, where the moved
  surface is not proven regular) and the offset taken four times the distance past the face along
  the axis, so that moved faces at its ends meet it. Its edge with a plane across the axis is the
  moved section at the plane's height, the planar offset of the section fitted within a quarter of
  `BASE_TOLERANCE`; its edge along the axis with a plane along the axis, or a cylinder, extrusion or
  offset of an extrusion about an axis along it, is the line along the axis through where the moved
  section crosses the other surface. Not supported: other edges, other surfaces meeting along other
  curves (so a face that becomes an `Offset` moves only where all its edges are tangent and move
  alike), a shell open at a face tangent to a wall, rounds the offset opens at a vertex of more than
  three edges, and drafts of other surfaces. An offset past a cylinder's, sphere's or tube's axis or
  centre is invalid, and so is a move after which two faces that met no longer meet near where they
  did, or that takes faces past an edge between them or past each other. A face whose surface cannot
  be moved is `FaceNotMoved`, which names the face and the surface's error.
- A face on an extrusion along the neutral plane's direction turns by a draft to a `Sweep`: in the
  frame whose x is that direction all along the extrusion's section where it meets the neutral
  plane, the line through the section leaning in by `tan(angle)` per unit of height, so that its
  section at each height is a planar offset of the extrusion's section. An open NURBS section is
  carried on along its end spans, with its knots inside them unchanged, four times the most the
  draft moves the face, past each end (once, then not at all, where the sweep is not proven
  regular), and the line a quarter of the face's height past it. A section whose curvature jumps,
  and a face all the way round a closed section, are `Unsupported`. Its edge with a plane across the
  direction is its section at the plane's height: on the neutral plane the extrusion's section
  itself, elsewhere the planar offset fitted within a quarter of `BASE_TOLERANCE`. Its edge with
  another surface, where the old edge was a line along the direction, is where its section at each
  height crosses that surface, fitted within a quarter of `BASE_TOLERANCE` over the edge's heights
  and an eighth of them past each end, as far as the sweep reaches.
- A canal face of `fillet_law`, whose surface records its balls, moves by offsets to the canal of
  the same balls' centres with each radius larger by the distance where the face looks away from
  them (smaller where it looks towards them), exact, in the same parameters, recorded again. Its
  surface runs on past its ends by twice the distance, or once, as far as its radius stays positive.
  A move that would leave a radius not positive is `Invalid`. Its edge with a plane it touches, both
  moving by one distance, is where the moved canal touches the moved plane: the old edge moved along
  the plane's normal, checked to the edge's tolerance. Its edge with a plane it ends on, staying or
  moving by an offset, is `Canal::plane_cut`'s fitted cut of the moved canal, within a solver's
  share of the tolerance; a cut that runs past the canal's surface is `Unsupported`. Rounding the
  edge where a canal face meets a plane, as `offset` outward and `shell_outward` do where it meets
  its end faces, makes the pipe of the radius about the curve where the canal of the same balls'
  centres, each radius moved in by the round's, meets the plane moved in by it: the sweep of a
  circle along that curve in a frame whose x is the plane's normal, which is the pipe exactly, the
  curve being `Canal::plane_cut`'s fit within a solver's share of the tolerance. The round meets the
  plane along that curve moved out by the radius, and the canal along a cubic on the curve's own
  `u`, through the points where each of the pipe's circles meets the canal, whose distance from the
  canal and from the pipe is proven within a quarter of the tolerance, not sampled (`fit_on_balls`,
  `Canal::segment_error`, `tube_error`); at each end it meets the round of the line where the plane
  meets the plane the canal touches, on one circle, and the edge between the canal and that plane is
  cut back to where the round meets it. Such an edge in a hollow, a pipe whose curve crosses from
  one piece of the law to the next or bends tighter than its radius, a radius past the canal's least
  and a chamfer of the edge are `Unsupported`. Thickening and offsetting sheets move such faces the
  same way: an edge where a canal touches a plane moves along the plane's normal; a crease where the
  canal ends on a plane, where the move closes it, is the moved plane's `Canal::plane_cut` of the
  moved canal, and where it opens, is rounded by the pipe about the crease, the canal's side of it
  moved along the canal's normals as a cubic on the crease's own `u`, its distance from the moved
  canal proven within a quarter of the tolerance, not sampled. Where such creases meet at the end of
  the canal's contact with a plane, they meet at that contact moved, or their rounds end on one
  circle there.
- A face of `chamfer_law` records the balls whose contacts it joins, its surface degree one in `v`
  (`NurbsSurface::chords`). Offsets and shells move it as any curved face, to its offset surface,
  the surface of the lines along its rulings through its first contact moved along its normal. Its
  edge with a plane that holds its rulings' direction, each staying or moving by an offset, is the
  ruling where the moved first contact meets the moved plane, a line; its edge with any other plane,
  beside it or across it at an end, is the moved first contact fitted on its `s`, its distance from
  it proven within a quarter of the tolerance, not sampled, with each control point moved along the
  rulings onto the moved plane. Rounding such edges, as `offset` outward would, is `Unsupported`.

## Booleans

- `heal(part)` joins faces that meet along an edge and lie on one surface the same way round, takes
  seams out of faces that go all the way round, and joins edges that meet at a vertex only they use
  along one curve, as a Boolean's cleaning does. It edits the part; the shape is unchanged.
- `remove_faces(part, faces)` takes out each edge-connected group of `faces` and closes the opening
  by extending the neighbouring faces' surfaces only when needed (analytic surfaces directly,
  including line- and circle-profiled extrusions and revolutions; NURBS surfaces and NURBS-profiled
  extrusions by polynomial extension) and building the edges and vertices where they meet. Faces
  that only drop whole inner loops keep their stored surface records and pcurves untouched, whatever
  their surface kind; loft, sweep, helicoid, offset, mesh, non-line/non-circle revolution, and
  non-line/circle/NURBS extrusion neighbours refuse with `NotExtended` only when extension beyond
  their present face is needed. It handles whole inner loops (holes, bosses, pockets), features that
  break out across edges or corners (holes, slots, fillets, chamfers), whole-loop rings (fillets and
  chamfers around a top face, hole entry, boss base, or pipe tee), and split or seamed neighbours.
  At a boundary corner between two neighbour groups, one kept edge between them starts a continued
  walk, zero kept edges starts directly on their surface-surface intersection (a four-face corner),
  and two or more kept edges refuses as `Ambiguous`. A walk that reaches two other neighbour
  surfaces at one point (forming a new vertex where four faces would meet, such as removing a
  frustum's flat top) refuses as `Ambiguous`. Coincident neighbours of an opening with opposite
  outward sense refuse as `OppositeSense`; same-sense coincident neighbours with the same colour
  join into one face (keeping the lowest face key, and joining split-cylinder far arcs when the far
  face is one face) where closing the opening connects them into one region, while coincident
  neighbours that remain in separate connected regions stay separate faces keeping their own
  handles, surface frames, pcurves, and marks (and same-sense coincident neighbours of different
  colours stay separate faces); removal refuses with `WouldShrink` when one old coincident face
  would end up in two regions or when a region bounded only by new edges has no single owner;
  unrelated split faces outside the opening stay as they are. Continued edges on one curve join into
  one edge (closing to a whole turn when a periodic edge closes on itself or forms a closed cycle of
  joins). Non-periodic NURBS kept edges extend one-sidedly in doubling steps up to the search box
  while keeping weights positive. New vertices, curves and edges are added in deterministic order:
  by opening (lowest removed face key), then cycle (lowest boundary edge key), then walk order. A
  neighbour may only grow, except that it may lose a cut-off region bounded solely by its edges
  against the removed faces and its own new or lengthened edges. This happens, for example, at the
  end caps of a concave fillet. That cut-off region may also include the shortened end of a kept
  edge between two neighbours where a third neighbour crosses strictly inside that edge (such as a
  convex fillet ending under a ceiling or on a floor). One of those two neighbours must grow across
  the cut-off span, and the shortened edge may not be removed whole or joined or extended at its
  other end. No kept vertex, inner loop or mark may lie inside or cross into the lost region, and
  the face must stay one non-empty piece. Removing part of a smooth fillet chain refuses as
  `Tangent`, except that a kept cylindrical fillet may remain across its own end edge when the
  removed face across that edge is a torus or sphere corner patch and another removed face of the
  same opening is a fillet outside the kept fillet's own chain. When an opening cannot be closed
  cleanly, the call returns `OpError::RemoveFailed { reason, faces }` naming the removed or kept
  faces the refusal is about (`NotExtended`, `DoesNotClose`, `WouldShrink`, `Tangent`, `Ambiguous`,
  `SearchLimit`, `Crosses`, `OppositeSense`, `Seam`, or `TraceFailed`), listing up to six faces in
  the error message, and leaves the part unchanged. When an opening has more than one failing
  corner, the reason and faces come from the first corner that fails in search order; `SearchLimit`
  from the discarded-work budget can also depend on search order.
- `scaled(part, by)` gives a new part, the part scaled about the origin: every point, length,
  parameter and tolerance `by` times its own, each entity with its source. Where the part chose its
  product, the new part chooses the owners its members became, none where it chose none; otherwise
  its product is automatic. A chosen owner an edit could not follow is `OpError::Tracking`. A
  surface or curve `golf_core::geometry`'s `sized` cannot scale is `Unsupported`.
- `apply_gather(operation, others)` adds a copy of each of `others` to the operation's part as
  solids of its own, not combined with the part's, each entity with its source. Faces take colours
  as a Boolean's tool faces do.
- `apply_booleans(operation, tools, op)` edits the current candidate. Each external tool must be
  committed. The caller can read the result, stage another edit, or commit the operation with its
  accumulated provenance.
- `boolean(a, b, op)` fuses, cuts or shares two closed parts; `boolean_all(a, tools, op)` takes
  several tools, in one pass for each set of tools whose boxes do not meet when fusing or cutting,
  in turn when sharing. The result is a new part that validates with no issues, meshes closed, and
  shares the operands' surfaces and curves. Its volume, from its faces, is the true volume to 1e-9
  relative, less any part of it narrower than its edges' reach. The tip of a face whose sides meet
  tangent, pinched off where both sides pass within reach of one point, is left out, and its two
  sides are one edge. Where the faces beyond its sides fold back on each other along a cusp of the
  solid, they are left out too, up to that point.
- `exclusive_or(target, tool)` makes `target` its solids less `tool` and, gathered beside them and
  not combined, those of `tool` less `target`, so its volume is that of the two bodies less twice
  what they share. `apply_exclusive_or(operation, tool, tool_less_target, cut_report)` takes the
  committed part and typed report from `reverse_cut(target, tool)`. The report must match the
  reverse result, current target and supplied tool versions. Both operations identify the original
  target and tool bodies for each result.
- `pieces(target, tool)` gives a new part of the closed solids of `target` less `tool`, then what
  they share, then `tool` less `target`, each a body of its own that shares no records with the
  others, so their volumes add up to the union's. `Pieces::pieces` lists each body with whether it
  lies in the target and in the tool; `Pieces::shared` lists each pair of faces of different bodies
  on one surface, facing opposite ways, over the same area: each face's interior point and vertices
  lie on the other within their tolerances. Faces that touch over part of their area only, as where
  two stacked boxes overlap by part of a face, are not reported: the Booleans do not cut a face
  where solids only touch, so such faces have different extents. It refuses what the Booleans
  refuse, a sheet in the target among them. A tool of sheets alone cuts the target's solids as
  `slice` does, each piece a body inside the target only, with the two caps on each part of the
  sheets inside a solid among `Pieces::shared`; `Pieces::sheets` holds the parts of the tool's
  sheets outside the target, cut where the target's faces cross them, each set of joined faces a
  sheet whose faces come from the tool's. That refuses what `slice` refuses.
- `cookie_cut(target, tool, op)` cuts the target's faces where the tool's faces cross them and keeps
  the pieces that the Boolean `op` of `target` and `tool` keeps, as sheets, each set of faces joined
  through edges or vertices one sheet. A piece on a face of the tool is kept where the Boolean keeps
  the target's side: the fuse and the common part keep it where the faces face the same way, the cut
  where they face opposite ways. No part of a tool face is kept, where the Boolean joins it with a
  target face on one surface too, and pieces are not joined again. Where the Boolean keeps no face
  of the target, the part is left empty. Each face's source is the target's face it lies in; it
  refuses what the Booleans refuse. `apply_cookie_cut` does the same in the caller's operation.
- No result of a Boolean has an edge with more than two uses. Solids that touch, in the result or
  between `exclusive_or`'s two sets, are separate shells or owners, each with its own edges and
  vertices where they touch; no record is shared between them.
- `boolean_with(target, tool, op, mapping)` is `boolean` given a `Mapping` of what the operands
  share: for each face, the other operand's faces on the same surface where their boxes overlap, and
  whether each faces the same way; for each edge, the other operand's edges it runs along, all of it
  or part, and the faces whose surfaces it lies on all along, of those whose boxes its box, grown by
  the reach of their tolerances, overlaps; for each vertex, the vertex it is within the merging
  distance of, or the edge or face it is on, or that it is new. An entity with an entry is not
  looked at again; `boolean` passes an empty mapping. `Mapping::fill` fills in the entries a mapping
  has none for, as a Boolean of the two parts does, reading each part's records in its part frame.
  Except for the refits below, two faces are on one surface where they share it (`Arc::ptr_eq`) or
  `golf_core::intersect::on_one_surface` finds them so, and an edge or vertex is on an edge or
  surface within the reach of their tolerances. `Mapping::fill_within` does the same with each
  tolerance at least the one given.
- For each interacting component, the Boolean compares original vertices first. Two vertices must be
  within the larger of their reaches, capped by both maxima. An incident edge can limit this
  distance but cannot increase it. One pair of original edges gives one set of contacts, crossings
  and shared ranges in both edges' parameters. The strict distance is the operation's merge
  distance, overlap uses the smaller reach and a transverse witness uses the sum of the reaches.
  Both edges' maxima cap each distance, with the operation tolerance as the floor.
- Each edge is tested against a destination face with their own tolerances. All incident faces read
  the same answer. Only a whole overlap can stand in for the whole edge. A point contact alone does
  not split an edge. A cut inside a shared span divides both copies. An edge that cuts a face
  through several source faces gives one section per interval, with all its sources.
- A closed intersection inside both faces can start with a new vertex of its own. This is ordinary
  construction. A trace that needs a missing hit on an original edge instead requests error
  recovery. Check the full curve against the destination surface at the original reach. Batch the
  verified additions and rebuild the component once. A contradictory hit or a second recovery
  request gives `UntracedSection` before any region is committed.
- Two NURBS faces can be independent fits of the same patch. Their knot layouts must differ, both
  must have a measured curve-to-surface gap above the face's own tolerance, and samples along every
  boundary must lie within the combined bound of the other boundary in both directions. A trim may
  have been split into several edges. Only for this coincidence test, where the two largest measured
  gaps add up to more than the ordinary tolerance, use their sum, still capped by the edge
  tolerances on each contribution and by the pair's maxima.
  `golf_core::intersect::coincident_refits` checks the interiors in both directions.
- A face's tolerance in a Boolean is the larger of its own and each of its edges' shares, no more
  than its size allows. An edge's share is its tolerance, or how far the edge was measured from this
  face where that is less (`golf_core::geometry`'s
  [precision.md](../golf_core/src/geometry/precision.md)), so an edge on this face and off its other
  face gives this face no more than it is off this one. A face whose tolerance is a maximum takes
  its own. Apart from the refit test, surface comparisons and the tracing solver use this value.
  Trim membership instead uses each installed coedge's own share, floored by the face's own
  tolerance and parameter rounding, and capped by the face's size limit. Repeated uses of one edge
  take their looser share; parameter limits take only rounding. These allowances stay fixed across
  tracing retries and boundary recovery. Where tracing a pair of faces to it fails, or leaves a
  piece that is neither complete nor where the faces touch, the pair is traced again to the
  tolerance the faces' edges' tolerances alone give. The first trace stands where the second fails.
- A face on a sphere, with a pole where a surface of the other part touches it, as a cylinder of its
  radius about an axis through its centre does, first takes the same sphere with its poles along
  another axis and off its own edges, whose pcurves are fitted again, so that the curve they share
  has a pcurve on it.
- Where the parts are copies of one shape, the second takes the first's geometry before they are
  combined. Each vertex of the second within the looser reach of the nearest vertex of the first,
  its own tolerance or its edges' or their faces' recorded ones, is moved onto it. An edge between
  two such vertices that lies within reach of an edge of the first between them takes that edge's
  curve, run back where it goes the other way; any other edge with a moved end keeps its curve over
  a new range where the vertex lies on it, or becomes the line between its ends where it is
  straight, and at each vertex either every such edge changes or none. A face round a moved vertex
  takes its surface carried on past its sides (`Surface::extended`, by twice the move) where that
  brings a new edge onto it and gives it a domain. A vertex further from the first's than its own
  reach is not moved where its edges would then lie off faces that keep their surfaces by more than
  the first vertex's reach allows. Every tolerance rises to cover what moved, and vertices and
  curves that are already the first's are left alone. The result's records name the second part's
  entities as given as their sources, not those of its moved copy. So parts within tolerance of
  touching combine as touching ones do.
- Faces of the two parts on one surface are handled: a face on a face of the other part is kept or
  dropped by which way the two face; edges along each other become one edge, whichever way each
  runs, closed ones too. A part of a face is on the other face where it is inside it and within the
  faces' tolerance of its surface, so a face that runs on past where the other's surface ends, or
  where the surfaces move apart, is on it only where they are one. Faces that are one over part of
  them (`golf_core::intersect::Segment::apart`) are cut along the curves that bound that part; a
  part beside such a curve and off the other face is inside where it lies behind the other face's
  surface. A face of the second part on a face of the first is made on the first's surface, so that
  faces on it can merge, where the part kept lies on that surface; elsewhere it keeps its own.
- When an edge is proven within reach and leaves the other face slowly, a section's end can move
  along that edge to another section's end there, where the edge meets the same face: both are found
  only to within how slowly it leaves the face. The move is at most `SNAP_REACHES` (256) reaches.
  The edge is proven within reach over the move by its tangents' spread, or else by its leaves'
  chords: each within its sag of the chord, and the chord within its ends' distances from the
  surface plus the most the surface's curvature lets it bow away. That point's tolerance widens to
  cover the move. An end is not moved to a vertex of either part beyond its reach: the vertex is a
  point of its own, and moving the section's end there would move the faces it bounds as far.
- On a plane, consecutive edges of an input loop that share a vertex meet at the loop's recorded
  corner, even when their curves end further apart than either edge's reach. This leaves the curves,
  their parameter ranges and the reach for finding intersections unchanged.
- Where the parts' tolerances differ, as two files' do, they are held to the looser: a section
  within half the faces' reach of an edge, or one traced short of the tolerance within the tolerance
  of an edge (its distance times the sine between the faces' normals, no further than the section is
  long), beside it and on both faces' surfaces between them, is that edge; an edge at least ten
  times looser than one of a face's boundary that runs beside it, within half its reach and along it
  to 0.05 (as a sine), only splits the boundary there. A corner stays separate where a tighter
  incident edge crosses the boundary a short distance from it, outside that edge's reach but inside
  the loose edge's reach. During final cuts, a loose curve meeting the shared corner within the
  connector's reach keeps the connector distinct. A displaced end still needs reconciliation. A
  section's end or an edge's part ends on the faces' boundary within the faces' or the edge's reach,
  at the nearest edge; and ends of curves at different points, at one place on a face or within the
  furthest a curve was put from them, are one point there and in the result. A section with an end
  that nothing else on a face reaches separates nothing there and bounds none of its regions; where
  the faces cross along it and that part of it bounds regions of the other face it cuts, the Boolean
  is refused as `OpError::Unsupported`. A section, or its pieces where it is split and the edge is
  not, that lies all along within its ends' reach on the surface of an edge between those ends is
  that edge, as shown from the chords of both curves' leaves and their sags; where that cannot be
  shown it is not. A chain that leaves the edge keeps its sections, including those within reach of
  the edge. Two edges that run from a node to one only they reach and back bound a region by
  themselves, as a face's sides do towards a point where they meet tangent, as do two edges between
  the same two nodes, one each way, within the nodes' reach of each other. A section end that
  nothing else reaches is moved to the nearest node within the reach of either, and their points
  made one. A piece from a node back to it, no longer than how far apart the points merged there
  were, is a point. Each edge is split where other edges are that lie on it within its reach. In the
  result, the operands' edges between the same points within the looser of their reaches are one
  edge, a region whose loops all have no length is no face, and a face that is only a slit is
  removed. Edges of faces found on one surface, and edges the mapping puts on the other face, are
  sections of it within the pair's reach.
- Where the two parts are two revisions of one shape, apart by more than the tolerance but within
  their reaches: a region beside an imprinted edge of a face of the other part that its own face
  lies on, every point of which is within the looser of the edge's, its face's and the nearer face's
  reach of a face of the other part parallel to it, lies on that face; a region of a face that
  touches the other part somewhere, in a class whose decided regions disagree, is decided by its own
  ray and the rest of the class by the nearest decided region; a point within 0.01 of the other part
  is on the side of the nearest face it projects inside, unless a vertex or edge of the other part
  is nearer than that face by more than the tolerance, when its ray decides; and a region every
  point of which touches the other part lies on the nearest face it touches whose normal is within
  0.99 (as a cosine) of parallel to its own, or is decided as other regions are where there is none.
  A result face whose loops cross is refused unless each place they cross is one where those of an
  operand face it comes from cross, within the reach of the looser of the faces' tolerances: a point
  at such a point or on such a stretch, and a stretch where they run along each other only along
  such a stretch.
- Original corners keep the vertex matches made before clipping. At a junction, the end of an
  original edge on two destination faces can join their common corner if its projection reaches that
  corner within the edge and face budget and both size limits. A loose edge alone cannot move a
  corner. A shallow crossing stays shared if both ends fit the smaller reach. Where the edges
  separate beyond it, a verified change of side gives a stop on both edges. A split inside a shared
  interval must transfer to the other copy within both limits or the operation returns
  `OpError::Invalid`. When the result reuses original edges from different operands, their interior
  samples must agree within the smaller reach plus the measured difference at the paired ends. The
  spread of other edges at the same junction cannot increase this distance. A region of the second
  part is made on the surface of the first's face it lies on only where its boundary lies within the
  faces' tolerance of that surface.
- An edge of one part lying on the surface of a face of the other is a section of that face where it
  is on the face, inside it or along its boundary, cut where it meets the face's edges and where it
  leaves or joins the surface for more than one of 65 points along it; a part is on the surface at a
  quarter, half and three quarters of the way along. A part short of the edge has the tolerance of
  its own distance from the face, at those 65 points, not the whole edge's, and where no pcurve of
  the whole edge fits the face's surface, a pcurve of its own stretch. A part along the boundary,
  over one of the face's edges or several, at 65 points along it, only splits those edges at its own
  vertices. Where the mapping puts such an edge of one face of a pair on the other's surface, or
  along the other's edges, it is made that section directly, and the two faces' meeting is found
  with the edge as a `golf_core::intersect::Known` stretch, so no piece is traced along it. Of two
  edges along one curve all of their lengths, only the first operand's is a section of the other's
  face. It is also cut where it crosses one of the face's edges within their capped sum of reaches,
  but for such a crossing within that of another cut, and that end of the part splits the edge it
  crosses. Where the mapping puts the edge on the face's surface all along and it leaves the face
  so, the stretch past there, longer than both reaches, is a section of the face across that edge
  too, from there to where it crosses that face's edge (within both reaches, at more than about 3°)
  into a face the mapping puts the edge on, or to the edge's own end where the mapping puts that end
  on that face's boundary, or another edge from it on that face's surface all along; not where it
  leaves the surface or runs along an edge first. So a line beside a cylinder's tangent edge runs on
  over the cylinder's lower edge onto a fillet's tangent edge, and a fillet's line along a plate
  runs over the mitre of another part's fillets from one to the next.
- An edge lying on a surface can leave its trim in projection while clearing the boundary in space.
  Where the final interval has its middle inside and its end outside, the projected exit can split
  the section and the rim at one point. The remaining stretch must lead to a connected end on the
  neighbouring face. Its departure from that face is checked against the measured gap at the exit
  plus the edge and neighbour's reach. A further trim crossing or a projected end outside the
  neighbour beyond the edge's reach rules out the continuation. The exit does not turn onto the rim.
- At a NURBS surface limit, a fitted non-rational spline in surface parameters can stop advancing
  while the edge continues. Either or both ends can be repaired when the gap exceeds eight times the
  operation tolerance. A straight span replaces the stalled end up to a chord of two to four end
  gaps, checked at 17 points against the end gap plus the operation tolerance. The fit error
  includes the largest measured departure. The rest of the fit and the space curve stay in place.
- Where two faces meet along a curve that runs along edges of theirs for part of its length, the
  stretches along an edge are that edge, and the rest are new sections, ending at the edge's vertex
  where they are within twice the reach of it. A stretch within the edge's reach for no more than
  four reaches that leaves the edge at more than about 18° (the cosine 0.95) crosses it instead. A
  stretch whose middle is off either face, as where a curve runs on a little past an edge's end, is
  left out; a curve along edges all the way is the edge its quarter points are on. A curve along no
  edge is left out too where its middle is off either face. Each face is held to its own tolerance
  here, not the other's: a curve within a loose face's tolerance of a tight face, but outside the
  tight face by more than its tolerance, does not cut it.
- A section along a face's period cut, as a plane through a cylinder's axis makes, bounds the
  regions either side of the cut.
- The target is edited in place: its faces no section cuts, whose edges are not split, stay as they
  are, with their keys, and so do its edges that are not split and its vertices. A cut face of the
  target keeps its key during the edit for its first region kept; every other region is a new face.
  Publishing replaces the keys of changed records and their parents. Faces with no region kept, and
  records then unused, are removed; a shell whose faces are unchanged keeps its key.
- The result is cleaned where the operation made or changed it: faces either side of an edge on one
  surface with one sense are merged, and edges meeting at a vertex only they use are joined where
  they run along one curve, their ranges meeting there or a whole number of periods apart, or along
  one line. Faces of the second operand on a surface of the first are built on the first's surface
  for this. Two faces on surfaces that are one within the faces' tolerances, neither a maximum, are
  merged too, unless the second uses an edge twice, as a seam; the second's pcurves are fitted again
  on the first's surface. The edges beside a merged face are joined as above, and arcs of one circle
  on curves of their own are joined into one arc. Edges meeting where a face's surface collapses to
  a point, as at a pole or an apex, are not joined.
- Each set of faces joined by edges is a shell, so a cut that leaves a void gives two shells. A
  shell kept keeps its kind; a part with one shell has an outer one; any other new shell is a void
  where the other shells' faces enclose a point inside one of its faces, by
  `golf_core::geometry::Walls`, and `Unsupported` where no ray from it can be counted.
- A face from a tool keeps its explicit face colour. It inherits the target colour when the tool has
  no face colour and its part colour matches the target. A different tool part colour becomes an
  explicit face colour. The same rules apply to tools used together or in sequence.
- Each region of a face is kept or dropped by which side of the other part it is on: on a face of
  it, the same way or the other, decided at a point inside the first face's domain; beside a
  section, by the other face's outward normal there, all sections agreeing or the Boolean is
  refused; joined across an edge to a region already decided, unless an edge of the other part runs
  along it with a face between the two faces there; or else by counting where a ray from a point
  inside it crosses the other part's faces (`Part::face_walls_local`), tried along another direction
  where it touches a face or meets a boundary. No mesh is made.
- Where faces touch along a line that is no edge of either, without crossing there, the line is a
  section of both faces that separates nothing: the regions either side of it take one side, and
  give no vote across it. Other sections are cut where it ends on or crosses them, and the edges it
  ends on are split. A face that uses its edge on both sides, as a periodic face touched along one
  line does, leaves it out, so that a face touched without being parted keeps its loops, as two
  parts touching from outside stay two shells with no edge there. A line where an edge of either
  face lies beside it, with the points between on both surfaces within their reach, is that edge
  already, and makes no section. Where a vertex of either face lies on a curve the faces meet along,
  short of its ends, as where a corner touches a face, the curve is cut there. An open curve the
  faces meet along that goes round from a point and back to it is one closed section. In the result,
  an edge more than two faces use, as where solids touch along it, is one edge for each two faces
  that enclose a solid between them, neighbours round the edge; and a vertex whose edges the faces'
  corners join into more than one fan is one vertex for each fan. So solids that touch along an edge
  or at a point are shells of their own, and a solid that touches itself keeps an edge and vertices
  for each side. An edge whose faces do not alternate round it between enclosing a solid and not is
  left as it is; where the result then fails its checks and the edge runs along edges of both parts,
  the error is `Unsupported("parts that touch along an edge of both")`.
- A section that could not be traced in full or fitted within the tolerance is
  `Unsupported("a section that could not be traced to the tolerance")`; a section's edge takes the
  larger of its curve's and its pcurves' errors as its tolerance.
- Tolerances are each entity's own: points merge to the nearest point within the base merging
  distance or ten times their own vertex's tolerance, a point is on an edge within its edge's
  tolerance, faces meet within their own and their edges' tolerances, and one loose edge does not
  loosen the rest. These distances have maxima, so that small entities keep apart: a tolerance
  marked as a maximum, without the factor of ten, and no more than a tenth of the face's size, the
  shortest distance between the ends of its edges or its width at its point inside. A face whose
  tolerance is a maximum takes its own, not its edges', and its edges reach no further than it. A
  vertex reaches no further than a tenth of the distance to the nearest vertex an edge joins it to.
  Results keep the marks of the faces and edges they come from. Faces that meet in a piece no longer
  than a point of their tolerance reaches only touch at a point. A new vertex takes the tolerance of
  what was merged there, and of how far from it each edge split there passes, so the pieces of the
  edge end within it. The part of an edge that lies on a face of the other part ends at a point the
  edge is split at already within its reach, as where a section traced across that face ends on it,
  so that the face's edge it crosses there is split once. A new section edge takes its fit's
  measured error, and an edge whose pcurve is fitted is raised to hold it over its own range, not
  where its curve runs on past its ends, recorded in the operation's record. A pcurve fitted for an
  edge on a face is fitted within the edge's and the face's tolerances as its uncertainty, as a
  face's domain fits its pcurves, so an edge read from a file is not held closer to a face than the
  file says it is. Where a face's edges lie further off its surface than their tolerances, as past
  where the surface ends, the face takes its surface carried on by twice that distance where its
  edges then lie nearer it. A face made on the other operand's surface, where the two faces lie on
  one, takes the larger of the two faces' tolerances.
- A hole no outer boundary holds, edges and sections that do not close round a face's regions
  (`OpenRegion`), and a section along an edge the parts do not have are errors, not dropped. Which
  outer boundary holds each hole, and a point inside each region, are found from the curves
  themselves: for a hole, from the middle of each of its curves, then a quarter and three quarters
  of the way along, so that a hole touching the boundary around it at points is held. A face no
  section cuts is one region, whatever its width: its loops are its own, with no ends of curves on
  it joined, and its point is at the middle of the widest stretch of a line across it. In a face
  that sections cut, the point is the middle of the widest stretch inside the region of a line
  across one of its curves, from the curve's middle: at a right angle to it, then 30° either side,
  from the sides of a periodic face's window last. The first point found 10 times each nearby
  curve's reach from that curve, measured on the surface, is taken, or else the point furthest from
  the curves for their reaches where it is outside every one. So a region twice its curves' reaches
  wide along such a line has one. A region with no point inside it is
  `Unsupported("a region of a face with no point inside it")`.
- On a face that sections cut, the ends of curves within its epsilon of each other, in its
  parameters, are one point: the face's tolerance in the Boolean, as above, but no more than its
  maximum or a tenth of the face's shortest coedge or width at its point inside. So one loose edge
  joins ends across a region narrower than that, wherever on the face they are. A section that ends
  on an edge ends at the point already on that edge, a vertex or another curve's end, nearest along
  it within the edge's reach, and takes how far its end is from that point into its tolerance; so
  curves on two faces that end on their shared loose edge apart, each within its reach of it, end at
  one point, and their ends there are one point on any face, within the larger reach of the curves
  that end there. Ends on a side of a face's parameters where its surface collapses to a point, as
  at a pole, are one point there only where they are within its epsilon in the parameters too. A
  face's regions are traced by the direction each curve leaves its ends in and how fast it turns
  there, from its pcurve's derivatives: directions within 1e-4 radians of each other, as fitted
  pcurves' tangents are, are ordered by their turns. A face no section cuts is not traced.
- Only pairs of faces whose boxes meet, each grown by ten times its tolerance or its edges' and the
  merging distance, are intersected. Sections of one pair of faces that cross each other, where
  their surfaces touch, are split there.
- An edge's box uses `EdgeQuery::bounds` through its source view, grown by the reach of its
  tolerance, and by a twentieth of its size as well where its leaves' bounds are estimated. A point
  outside a proven box is not on the edge.
- The record's sources name each new face and edge's operand face or edge by key, without saying
  which operand.

## Mirrored results

- A part with each surface kind the operations make, by construction, Booleans, fillets, lofts and
  sweeps, reflected in a plane by `golf_core::part::Operation::mirror_by`, validates with no issues,
  meshes closed, has as many faces and edges, the same volume, and its centre reflected. Reflected
  twice in the same plane, its vertices are where they were and each face keeps its key, sense and
  loops.
