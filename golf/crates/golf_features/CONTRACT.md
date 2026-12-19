# golf_features contract

## Hints

- `Hints::build` judges every edge between exactly two faces and every face. An edge used by one
  face, by one face twice (a seam) or by three or more faces has no join. A face or edge whose
  judgement fails is in `skipped` with the error, and in no hint or group that needed it.
- `Hints::joins` gives each edge's two faces, in the order the part lists them, and its dihedral
  angle (`golf_core::geometry::Dihedral`) made with `SMOOTH_ANGLE`, one degree. `concave_edges` and
  `convex_edges` give the edges concave or convex along any part of them, so an edge that is both is
  in both; `smooth_edges` gives the edges whose faces meet within `SMOOTH_ANGLE` of tangent along
  the whole edge. Each lists edges in key order.
- A fillet is a face of a cylinder turning at most `MAX_CYLINDER_SWEEP` (π plus `SMOOTH_ANGLE`)
  whose part has no other face on the same cylinder (same axis line and radius within the faces'
  tolerances) turning more than `MAX_CYLINDER_SWEEP`, a torus turning less than a whole turn about
  its axis with tube sweep at most `MAX_TORUS_TUBE_SWEEP` (π less `SMOOTH_ANGLE`, excluding
  full-tube and half-tube pipe elbows and bent bars), a full-turn torus fillet ring (a torus turning
  a whole way round its axis and less than a whole turn round its tube, tangent within
  `SMOOTH_ANGLE` along one coaxial circle to a coaxial cylinder or cone and along the other to a
  plane square to its axis), or a face of a sphere, whose bend is `Convex` or `Concave`; it is in
  `convex_fillets` or `concave_fillets` by that, in face key order. For a torus face that passes
  this shape test, its bend is taken across its tube from its face sense: outward away from the
  tube's centre circle is `Convex` and towards it is `Concave`. Other surfaces use
  `Face::curvature`. Its kind gives its radius (the cylinder's or sphere's, or the torus's tube's)
  and, for a torus, its major radius and how far round its tube it turns. A cylinder's or torus's
  fillet has its axis and how far round it turns. An end edge is a circle within 1e-3 mm of the
  fillet's radius, and for a torus its circle normal is also square to the torus axis within
  `SMOOTH_ANGLE`. Its `sides` are its neighbours across edges that are not end edges, in key order,
  where there are exactly two different faces, and `None` otherwise.

## Groups

- `Groups::build` takes the hints of the same part. A face whose judgement fails is in the groups'
  `skipped` with the error.
- A coaxial group is the faces about one axis: a face of a cylinder, cone, torus or surface of
  revolution about its own axis, and a face of another surface about the axis of a loop of circle
  edges where that is its only loop or another of its loops is circles about the same axis. Two axes
  are the same where they are within `AXIS_TOLERANCE`, 1e-3 mm, of each other wherever they cross
  the box of the faces so far and the next. A face joins the first group, in the order the groups
  were started, that its axis matches, and starts a group otherwise; faces are taken in key order. A
  sphere's face joins every group whose axis passes within `AXIS_TOLERANCE` of its centre, and
  starts none. A group is kept where it has at least two faces, or its one face is a cylinder's; its
  axis is its first face's.
- A smooth component is two or more faces that smooth edges connect, with those edges, each in key
  order. A face is in at most one.
- `concave_chains` and `convex_chains` are the concave and the convex edges connected through shared
  vertices, each chain in key order; an edge that shares no vertex with another is a chain of its
  own.
- Groups come in the order of their first faces or edges, and the same part gives the same hints and
  groups each time.

## Regions

- `Groups::regions` cuts the faces into regions at the edges that stand out from the material. Two
  faces are in one region across a join that is concave along any part of it, and across a smooth
  join whose faces do not bend away from their normals together: one whose `Join::bend` is known and
  is not at most `FLAT_BEND`, 1e-4 per mm, along the whole edge with some of it below `-FLAT_BEND`.
  Every other join, and every edge with no join, cuts. Two flat faces meeting within `SMOOTH_ANGLE`
  of flat meet smoothly with no bend, so they are in one region. Every face is in exactly one
  region, each region's faces are in key order, and regions come in the order of their first faces.
- A smooth join's `bend` is the lowest and highest sum of its faces' normal curvatures across it
  from `EdgeQuery::bend_across_with_error`. The range is kept when both extremes of its estimated
  error give the same region decision. A non-smooth edge or an unresolved bend gives `None`.
- `Regions::links` gives each pair of regions that meet, as places in `regions`, the lower first,
  with the cutting joins between them in key order; an edge with no join is in no link. `rim` gives
  a region's edges where it meets others, and `neighbors` each region it meets with those edges.

## Region classes

- A region is a `Fillet` where every face is a cylinder face turning at most `MAX_CYLINDER_SWEEP`
  with no wider face on the same cylinder, a torus face short of a whole turn with tube sweep at
  most `MAX_TORUS_TUBE_SWEEP`, a full-turn torus fillet ring, or a sphere face, and the faces do not
  bend both ways (with torus bend taken across the tube); its curvature is `Convex` or `Concave`
  where any face is, and `None` where none is, and its radius is its first face's.
- A region is a `Chamfer` where its faces are planes, cones and NURBS faces whose lines of constant
  `u`, or else of constant `v`, at the ends and middle of the parameter box are straight within 1e-6
  mm, and they make a band of one width between two rims:
  - A single plane face is a one-plane chamfer when its outer loop has at least four edges of
    positive length and exactly one pair of opposite edges (two edges separated by at least one edge
    each way round the loop) satisfies all of:
    - the pair are parallel lines (within a sine of 1e-3) or concentric circles about the plane's
      normal;
    - both rims have convex joins (strictly convex along the whole edge);
    - the angle between the face's outward normal and each rim neighbour's outward normal is at
      least 10 degrees and strictly below 75 degrees;
    - the two neighbour faces across those rims meet beyond the chamfer plane on its outward side
      (their planes cross there, or non-planar neighbours intersect within a box grown by four times
      the slant width);
    - each neighbour extends away from its rim by at least twice the slant width (distance between
      the two rims);
    - neither rim neighbour is itself a one-plane candidate. The remaining outer-loop edges are the
      face's end edges. Plain boxes, hexagonal and regular octagonal prisms, drafted rib tops, and
      weld-prep root lands have no one-plane chamfers.
  - The rims: each face's loops of edges of some length (only the outer loop for a one-plane
    chamfer), cut at the edges between two of the region's faces (or at the face's end edges for a
    single one-plane chamfer), give it two runs. Taking the faces in a breadth-first walk from the
    first across those edges, each face's runs share a vertex with the rims so far, one with each. A
    region of one face must be a cone that turns a whole turn, a NURBS face, or a one-plane chamfer.
    The longer rim by length is `long`; rims as long as each other to within the rounding of their
    edges' ends are a tie, and the rim the walk follows first is `long`.
  - The width: a one-plane chamfer's slant width; a cone face's slant, from its parameter box's `v`
    range over the cosine of its half angle; a NURBS face's straight lines' length; and the length
    of each edge between two of the region's faces whose tangents at both ends are square, within a
    cosine of 1e-3, to the faces' other edges there, where any other edge meets it. There is at
    least one, and all are within 1e-3 mm of the first, which is the width.
  - Each face gives the least dihedral angle along its run of each rim, where its joins are known,
    and the least distance from the ends and middles of its long run's edges to its short run's
    edges over their ranges.
- A region can be both, or neither, and lists its classes in that order.

## Wall loops

- A wall loop is grown from a cylinder face of a smooth component, taken in the components' order,
  not already in an earlier loop, about the cylinder's axis. It crosses from face to face at smooth
  joins, and at joins along straight edges within the tolerance of parallel to the axis, to faces
  whose outward normals are all within the tolerance of square to the axis
  (`Face::normal_extent_along`), and not to cylinders already in a loop. It keeps faces in the order
  it reaches them, and is kept where it has two or more; its cylinders then join no later loop.
- `wall_loops` use `WALL_TOLERANCE`, 1e-3 radians, and `draft_loops` `DRAFT_TOLERANCE`, ten degrees;
  each is grown on its own.
- A face's turn is how far round its axis a cylinder or cone face turns, signed by its curvature
  (positive where convex), and zero otherwise. An edge's turn is how far the middle of its dihedral
  range is from π, positive where convex, negative where concave and zero where smooth; edges both
  convex and concave are left out of `edges`. `turn` is the sum of both: a whole turn for faces that
  go once round a boss, and less a whole turn once round a pocket. `concave_edges` and
  `convex_edges` are the concave and convex joins between two of its faces, in key order.

## Offsets

- `Hints::offset_pairs` are pairs of faces a constant distance apart where they overlap: two planes
  whose normals are parallel to within a sine of 1e-3, and two cylinders about one axis (as for
  coaxial groups) that each bend one way. Mesh faces are in none. The separation is the distance
  between the planes or the radii, and is more than `OFFSET_TOLERANCE`, 0.1 mm. The least distance
  `d` between the trimmed faces is within `OFFSET_TOLERANCE` of the separation `s`, and the faces
  come within `OFFSET_TOLERANCE` of each other across it: `sqrt(d² - s²)` is at most
  `OFFSET_TOLERANCE`, so faces whose projections only touch count. Pairs of planes come first, then
  pairs of cylinders, each in key order, with the lower key first.
- A pair's normals are `Facing` where each face faces the other, `BackToBack` where each faces away,
  and `Same` otherwise. For planes this is read along the line between the nearest points; for
  cylinders, two that bend the same way are `Same`, and otherwise the inner one decides: `Facing`
  where it is convex, `BackToBack` where it is concave.
- `Groups::offset_groups` gather pairs of one facing whose separations are within
  `SEPARATION_TOLERANCE`, 1e-3 mm, of the first's, taken in order of facing then separation. From
  each pair not yet placed, in the order of `offset_pairs`, a group reaches every pair of the same
  set that shares a face with a pair already reached, or has a face next to one. Each pair's faces
  go on the sides of the faces they share or are next to; a face is not put on a side where the
  other side has it. The group's separation is its first pair's.

## Approaches

- `Approaches::build(part, mesh)` takes a `golf_visibility::MeshedBody` of the part. Its directions
  are each plane face's outward normal and both ways along each cylinder face's axis, made unit,
  sorted by `x`, then `y`, then `z` with a zero of either sign as zero, and each left out where it
  is within `DIRECTION_TOLERANCE`, 1e-6, of one kept before it. Each approach holds what the mesh
  shows of each judged face. A failed visibility direction and its error go in `failed_directions`.
- A face's `hidden_share` from an approach is one less its visible share, and all of it where it
  faces away, projects to nothing or was not judged. An approach `sees` a face where at most
  `SEEN_TOLERANCE`, 0.05, of it is hidden: the mesh hides slivers narrower than its margin along the
  edges a small face shares with its neighbours.
- A face whose direction or visibility could not be found is in `skipped`, in key order. This
  includes faces without triangles. `seen_from_none` gives the faces judged from every approach and
  seen from none. An empty or incomplete set of approach directions yields no such faces.

## Hull

- `Hull::build(part, mesh)` finds which faces and edges lie on the convex hull of the part's points:
  the corners of the triangles of `mesh`, a `golf_visibility::MeshedBody` of the part, and the
  points `golf_core::mesh::edge_lines` gives each edge of each owner at the mesh's tolerance. Points
  that all lie in one plane have no hull, and the call fails.
- A point is on the hull where it is within the mesh's `margin` of the hull's surface. An edge is
  `Fully` on it where all its points are, `Not` where none are, and `Partly` otherwise. A face is
  judged in the same way from its edges' points, the corners of its triangles and the middle of each
  triangle, so that a face whose edges all lie on the hull and which dips inside it between them is
  only partly on it.
- A face `mesh` has no triangles of is in `skipped`, in key order, with the mesher's error, and is
  not judged; the hull is then of the faces that were meshed and of every edge. Every edge is
  judged.
- `regions` gives the places of the regions whose faces are all fully on the hull.

## Machined

- `Machined::build(part, hints, groups, approaches)` takes the hints, groups and approaches of the
  same part. `build_without_occlusion` runs the checks that can work without the visibility mesh,
  including hole entry and exit rays. `find_occluded` fills in occluded regions from approaches.
- `modelled_threads(part)` finds the modelled threads alone, in the order of their least faces, with
  what it skipped.
- `threads` are the modelled threads, of two kinds (`ThreadKind::Modelled`), and the threads the
  part records and does not model (`ThreadKind::Cosmetic`), together in the order of their least
  face keys.
  - A NURBS face is a helicoid without taper where one isocurve across the middle of its parameter
    box is within its bound of the helix nearest it, and every sample of the box, four along each
    knot span each way, turned back along that helix to the angle zero, is within the bound of one
    line in the plane of radius and height, which is its profile. The bound is the largest tolerance
    of the face and its edges, which the STEP reader raises to the gaps it measures between the
    file's edges and faces. One that rises less than the bound over its turn, or whose profile stays
    within it of one radius, is not. Below, the bound is its tolerance.
  - Helicoid faces about one axis, within 1e-3 mm, whose rises and tapers agree, so that their
    helices stay within the two faces' tolerances of each other over the length the faces span along
    the axis, make a screw. The screw's faces that neighbour one another, through each other or
    through the cylinders and cones about its axis that widen as it does within the same tolerances,
    make a thread. Faces furthest from the axis, after the taper, are its major faces and nearest
    its minor faces, within the faces' tolerance; a cylinder or cone between them is not the
    thread's. Its other faces, and every helicoid whose profile is a line, are its flanks.
  - Its axis starts where its flanks start along the axis and points the way its diameters grow, or
    the first helicoid's way for a parallel thread; its diameters are at that origin and its
    `length` is how far its flanks reach along the axis. `hand` follows the helicoids' rise and
    `side` the outward normal of its first face, in the order major, minor, flanks, that is not
    square to the radius. `taper` is twice the change of radius per unit along the axis.
  - The straight flanks give the rest. Where all make one angle with the line square to the axis,
    within the faces' tolerance over their lengths, `flank_angle` is twice it. Each surface the
    flanks lie on is found from the flanks' lines in the plane of radius and height, unwound along
    the helix to the angle zero and less the taper's growth. Where every set of surfaces that face
    one way and lean alike has the same count, evenly spaced over a lead, that count is `starts` and
    the lead over it `pitch`. `pitch_diameter` is where a ridge is half a pitch long along the axis
    between a flank facing down and the next facing up.
  - `designation` is the listed thread of `golf_threads`, with the thread's starts and hand and no
    class, whose side agrees, whose form's flank angle is within the flank angle's tolerance, whose
    pitch keeps the helices within the faces' tolerance over the thread's length, and whose taper
    does the same. A parallel thread's crest and pitch diameters are between the basic size and the
    limits of the default class, 6h and 6H, 2A and 2B, or B, or, where golf has no limits, at the
    basic size within the tolerance. A taper thread's are within one turn's change of diameter of
    the basic size at its gauge plane: the gauge length from the small end outside, the open end
    inside. Of several, the nearest crest diameter wins, then the first in `Series::ALL`'s order.
    Where none agrees, or the pitch or form is unknown, it is `None`.
  - Neighbouring cylinder faces of one radius, within 1e-5 mm, about one axis make a chain. Two
    chains about one axis, of different radii, both next to exactly the same two NURBS faces that
    are no thread's helicoids make a thread: the larger chain gives the major diameter and the
    smaller the minor, and the two NURBS faces are its flanks. Its axis is the larger chain's first
    face's, its side that face's, and its length the flanks' reach along the axis. Its taper is
    zero; its pitch, starts, hand, flank angle, pitch diameter and designation are `None`.
  - A recorded thread is read from its record. Its axis starts where its band starts, clipped to its
    faces' reach along the axis, and runs the way the thread does; `length` is the clipped band's.
    Its faces are its minor faces inside a hole and its major faces on a shaft; it has no flanks.
    Its side, hand, starts, pitch, flank angle and diameters are its spec's, its taper zero, and
    `designation` its spec's, with its class. `record` is its record's key; a modelled thread has
    none.
- Holes are found from the part's faces other than modelled threads', so a recorded thread's
  cylinder is a hole's bore. `Hole::thread` is the index in `threads` of the recorded thread that
  has a face of the hole, or `None`.
- `occluded` are the faces `seen_from_none` gives, grouped where they neighbour one another, each
  group in key order, the groups in the order of their first faces.
- A sharp corner is a vertex where exactly three edges meet, each a join concave along any part of
  it, between three faces. `sharp_corners` gathers the corners that share a face, with their
  vertices, faces and edges each in key order, in the order of their first faces.
- A thin wall is two faces that are not mesh faces, sharing no vertex and not both of one thread,
  whose estimated least distance is more than 0.01 mm and less than `THIN_WALL`, 2 mm, whose outward
  normals at the nearest points found are more than 120 degrees apart, and each pointing away from
  the other face's point, so that the part is between them. The search takes at most 2500 steps; its
  reported distance is between points on the two faces and may be longer than the true minimum. A
  wall may be missed if the search ends before finding points less than 2 mm apart. `thin_walls`
  come in key order of their faces, the lower first.
- Holes are found in each coaxial group, in the groups' order and then by their bores' lowest points
  along the axis, leaving out every face of a thread and any group made only of them. Its faces that
  are not convex are cut into bores where they neighbour one another, each ordered along the axis by
  the middle of its extent along it. Faces next in that order of one shape, cylinder, cone, plane or
  torus, of radii within 1e-3 mm and extents within 1e-3 mm of each other's, are one step; steps of
  cylinders that turn less than three quarters of a turn together are left out. A plane's radii are
  its least and greatest distance from the axis along 17 points of each of its edges, its least zero
  where the axis passes through it. A bore with no cylinder step is no hole; its radius is its
  narrowest cylinder's.
- Rays along the axis both ways from the middle of the bore's extent, or a tenth or a fifth of its
  radius off the axis where a ray cannot be counted, decide its entry: the end whose ray meets no
  face where the other's does, or meets none of the bore's faces where the other's does. Where
  neither decides, the entry is the end whose outermost step, leaving out planes there that do not
  reach inside the bore's radius, reaches more than 1e-3 mm further from the axis, as a countersink
  or counterbore does, and otherwise the end the group's axis points to. A plane step at either end
  whose least radius is not within 1e-3 mm inside the bore's radius is around the hole and left out.
- Sections, from the entry: a cone last whose least radius is inside the bore's is a `ConeTip`, of
  twice its half angle; another cone a `Countersink`. A cylinder wider than the bore followed by a
  torus and a plane no wider than it, with a step after them, is a `Counterbore` with a fillet; a
  cylinder wider than the bore followed by a plane no wider than it, with a step after them, a
  `Counterbore`; another cylinder a `Cylinder`. A plane, a cylinder wider than the bore and a plane,
  each plane's least radius inside the cylinder's, after the first step, is an `Undercut`; another
  plane a `FlatBase`; a torus followed by a plane a `FlatBase` with a fillet. Anything else is
  `Other`, neighbouring `Other` sections one. Each section's start is its distance from the entry
  along the hole axis; its length is its extent along that axis, including cone tips and sinks. A
  flat base has zero length, and an undercut's length is its own cylinder's. A section's `faces()`
  are all its faces: a flat base's `faces` field holds its planes, and a counterbore's its wider
  cylinder, each with its round and base in their own fields.
- A hole is `Through` where it has a cylinder with at most one countersink, counterbore or other
  section before it and at most one after; `BlindFlat` or `BlindCone` where that one after is a flat
  base or a cone tip; and `Complex` otherwise, as a hole counterbored at both ends is, its far
  counterbore read from its entry as a flat base and a cylinder. Its axis runs through its entry
  into it, and its depth is the extent along the axis of its sections other than a cone tip.
  `entry_occluded` reports whether the ray out of its entry meets a face. `exit_occluded` reports
  whether the other ray meets a face outside the bore. `None` indicates an indeterminate ray, which
  adds a diagnostic. Where rays cannot establish the entry, the search uses the bore's shape,
  preferring an open end and then the wider end.
- A region all of whose faces are holes' or threads' is no pocket. A plane face of a region is a
  floor where no other plane of it has an outward normal whose cosine with its own is below -0.99, a
  point inside each other face is no more than 1e-3 mm below its plane, and the others' outward
  normals there, along the directions from those points to its own point square to its normal,
  further than 1e-3 mm, sum to more than zero. A region with a floor is a `Pocket`, its floors
  ordered deepest first along the first floor's normal, then in key order, its `up` the deepest's
  outward normal.
- `fillets` are the connected chains of fillet faces (`golf_ops::blends::FilletChain`). Split pieces
  of one cylinder or torus surface are taken together and excluded if their angular union turns a
  whole way round (within 1e-5 radians of 2π), unless they form a full-turn torus fillet ring, or if
  split torus pieces together exceed `MAX_TORUS_TUBE_SWEEP` around the tube. Two fillet faces join
  into one chain across a smooth edge (within `SMOOTH_ANGLE`) when they have the same bend (`Convex`
  or `Concave`) and either the edge is an end edge of at least one of them or they are pieces of one
  surface; their radii may differ. Two cylindrical fillets meeting along a sharp mitre edge or along
  a side edge stay separate chains. Slot-end half cylinders turn less than a whole turn and report
  as fillets. A fillet face whose hint cannot be made is skipped before chains are built. A query
  failure skips only the affected face or chain and records the failing face or edge in `skipped`;
  independent chains are still reported. Each chain lists its faces in key order, its bend, and its
  `min_radius` and `max_radius`; chains come in the order of their first faces.
- `chamfers` are bands of one width found from candidate faces: one-plane chamfers, whole-turn
  cones, partial cones between two circle rims with end edges, and ruled NURBS faces. Countersinks
  are whole-turn cones and report as chamfers. Candidates join across shared end edges whose widths
  agree within 1e-3 mm, and each connected group is checked with the band chamfer rule using each
  one-plane chamfer's slant width. Each face appears in at most one chamfer, and chamfers come in
  the order of their first faces.
- `blends` groups every reported fillet chain and chamfer into connected `Blend` groups (`fillets`,
  `chamfers`, `others`, `faces`) using `Hints::joins` without recomputing dihedrals (an edge missing
  from `joins` joins nothing). A fillet chain containing a half cylinder (cylinder sweep at least π
  less `SMOOTH_ANGLE`) forms a group of its own and never joins another. All faces of one active
  fillet chain or chamfer stay in one group. Before growing patches, a non-seed non-whole-turn cone
  or NURBS face joins as a fillet end when an active fillet face meets it at a sharp end edge
  (`is_fillet_end`) and it meets across a smooth edge a chamfer face, another cone or NURBS face, or
  a plane along a straight edge. Then non-seed non-whole-turn cone, NURBS, sphere and torus faces
  join repeatedly as patches across smooth edges to an active fillet face at an end edge, a chamfer
  face, a fillet end, or another patch; a non-seed NURBS face that meets faces of two or more
  distinct active fillet chains across smooth edges (side or end) also joins as a patch, while a
  NURBS face smooth to only one fillet chain stays out. Units, fillet ends and patches join into
  connected components across smooth edges and across any edge where one side is an active fillet
  face. Every fillet chain and chamfer appears in exactly one group; components with neither are not
  reported. Each group's `others` and `faces` are in key order, and groups come in the order of
  their first faces. A `Blend` group is a candidate selection for `remove_faces` rather than a
  promise that removal succeeds: S-blends with no step wall and half cylinders are expected
  refusals, and a group can miss a face that removal needs (for example a smooth corner face outside
  the grouping rules), in which case `remove_faces` refuses naming that face.

## Molded

- `Molded::build(part, groups, approaches)` takes the groups and approaches of the same part. The
  faces the approaches skipped are in `skipped`, in no draft, and not `unmoldable`. An approach
  covers the faces at most `PARTIAL_OCCLUSION`, 0.3, of which is hidden from it. Approaches that
  cover the same faces are one candidate, in the direction of the one nearest a world axis, then
  least by `x`, `y`, `z`, made the axis where within 1e-3 radians of it.
- A wall along a direction is a face whose outward normals are within `DRAFT_TOLERANCE` of square to
  it. A candidate takes back the walls it does not cover that an approach within `DRAFT_TOLERANCE`
  of it sees.
- The main mould pair is the candidate, with the first other candidate one of whose directions is
  within 1e-3 radians of the opposite of one of its own, covering and taking back the most area,
  ties within a thousandth going to the one covering the most area, then to the first, candidates
  taken with those made an axis first, then by `x`, `y`, `z`, then by the faces they cover. A
  candidate with no opposite stands alone as the main pull. Both are drafts, the one making more
  first. Then the candidate covering the most area not yet covered, ties to the one covering more
  faces, is a draft, until none covers a new face. Areas are `FaceQuery::area`.
- A draft's faces, in key order, are `occluded` where it neither covers them nor, as a main pull,
  takes them back; `drafted` where they are walls, with the least and greatest angle between their
  normals' square and the direction, negative where taken back; and `flat` otherwise. `wall_loops`
  are the places of the draft loops whose faces are all walls along it, and `approach` the place of
  its candidate's approach.
- Each face is given to one draft: the first that makes it, then a later one that makes it better, a
  wall drafted at least `MIN_DRAFT_ANGLE`, 2.5 degrees, over a flat face over an under-drafted wall,
  or as well drafted with a least angle more than 1e-3 radians better. A later draft takes a face
  from a main pull only where it drafts it well. `unmoldable` are the faces none makes, and
  `undercuts` them grouped where they neighbour one another, each with the faces in front of any of
  them along each draft.

## Sheet metal

- `SheetMetal::build(part, hints, groups, options)` takes the hints and groups of the same part. Its
  `stock` is the `BackToBack` offset group covering the most area, the first of those that tie;
  areas are `FaceQuery::area`, and a face whose area cannot be had is in `skipped` and counts as
  none. A part with no `BackToBack` group, or none of whose faces has a box, has no stock, bends or
  flanges.
- The stock's thickness is its group's separation. Its `sides` are the group's faces put on two
  sides again: faces joined by a smooth or a concave edge on one side, and the faces of each
  `BackToBack` offset pair of the thickness on opposite sides. Faces are walked from each face not
  yet reached, in key order, which keeps the side the group gave it; a face these put on both sides
  keeps the first and is in `skipped`. Convex edges are not followed: at the edge of a plate one can
  join a face of one side to a face of the other. It is `Confident` unless its faces cover less than
  `options.min_coverage`, by default 0.75, of the part's area (`LowCoverage`), or its thickness is
  more than `options.max_thickness_ratio`, by default 0.25, of the longest side of the part's box
  (`NotThin`), checked in that order. A part whose stock is not `Confident` still has its bends and
  flanges.
- The pairs across the sheet are the `BackToBack` offset pairs within `SEPARATION_TOLERANCE` of the
  thickness with one face on each side. Each pair of cylinders is a bend segment, the smaller
  inside. Its radius is the inside cylinder's, its angle the span of that cylinder's parameter box
  round the axis, and its length the span along it.
- A sharp fold is a concave edge between two planes on one side, with an outer edge or round across
  the sheet from it: a convex edge between their partners across the sheet, or a cylinder next to a
  partner of each whose radius is within `SEPARATION_TOLERANCE` of the thickness. Of those, it takes
  the one whose span along the edge's line, from its ends or the corners of its box, overlaps the
  edge the most, the first of those that tie, edges before cylinders. Its radius is 0, its angle π
  less the angle outside the edge, its axis the edge's line and its length the edge's. A concave
  edge between two planes on one side with no outer edge or round overlapping it, or whose line
  cannot be had, is in `skipped`.
- Segments whose radii and angles are within `SAME_FOLD`, 1e-4, of a bend's and whose axes are
  within `AXIS_TOLERANCE` of its first over their faces' or edges' boxes are segments of that bend,
  as where a cutout splits a fold line. Bends of cylinders come in the order of their pairs, then
  sharp folds in key order of their inner edges.
- A flange is the planes of the stock's `sides[0]` that are next to each other on one plane, normals
  within a sine of 1e-3 and planes within `SEPARATION_TOLERANCE`, with those on its plane that run
  into one of its bends, as either side of a cutout does; and the faces paired with them on
  `sides[1]`. Flanges come in key order of their first faces. A flange runs into a bend where one of
  its faces is next to a cylinder of the bend or on an edge of it. The faces of the stock in no
  flange or bend are in `skipped`.

## Flat patterns

- `FlatPattern::build(part, sheet, options)` lays the sheet flat. It fails with `NoStock` where the
  sheet has no stock, `NoFlatFlange` where no flange's first face has a plane frame, and with the
  read's error where a face of the root flange or the part's bounding box cannot be read. The root
  is the flange running into the most bends, the first of those that tie, of those whose first face
  has a frame. From it a walk crosses each of a flange's bends in order to the flange on its far
  side, breadth first. A bend that runs into other than two flanges, that reaches a flange already
  reached, that joins a flange whose first face has no frame or a face no box, whose parent's first
  face has no point inside it, or whose angle does not turn one flange's side onto the other's
  within 1e-3 radians, is no fold and is in `skipped`, as is each flange the walk does not reach.
  `folds` are the bends crossed, in order, each with the flange it was crossed from (`parent`) and
  to (`child`).
- The root stays where it is. A child is turned about its bend's axis by the bend's angle onto its
  parent's plane, and moved along that plane, away from the parent and square to the axis, by the
  bend's flat length: its angle times its neutral radius, the inside radius plus `options.k_factor`,
  by default 0.4468, times the thickness. `placements` give each flange's motion onto the blank.
- `place(point)` lays a point of the part flat. A point within `FLAT_TOLERANCE`, 1e-3 mm, of a
  fold's bend, along its axis between the ends of its inside edges or its inside cylinders' edges,
  between its inside and outside radii and within its turn, is turned back to the parent's end of
  the bend and moved along the parent's plane by its turn times the neutral radius, then placed with
  the parent; a point nearer the axis than `FLAT_TOLERANCE` is taken as at the parent's end. Any
  other point is placed with the first flange whose paired side volumes both hold it, within
  `FLAT_TOLERANCE`. Each side volume is its faces' box extended inward through the stock thickness.
  If none holds it, the union of those volumes places outside sharp corners. `None` where neither
  rule finds a flange. So a point of a sharp fold's outside corner further than the thickness from
  its inside edge is placed with a flange, and lies outside the blank.
- The blank lies in the plane of the root's first face, `plane`, with the normal of the stock's
  `sides[0]`. `flanges` are each flange's `sides[0]` faces laid flat and joined, as regions in the
  plane's `x` and `y`; along each sharp fold it runs into, a flange ends at the line of the fold's
  inside edge laid flat with it, over the edge's length. `bends` are each fold's `sides[0]`
  cylinders unrolled, or for a sharp fold the strip between its inside edge laid flat with each
  flange. Lines, and a bend's edges along or round its axis, are drawn from their ends; circles from
  their ends and middle, or their centre where they close; other curves in `CURVE_PIECES`, 64,
  lines. Ends join within `FLAT_TOLERANCE`. `blank` is them all joined. A flange, bend or blank that
  cannot be drawn is empty and in `skipped`.
- `clashes` are the pairs of drawn flanges and bends that overlap (`gap` `None`) or come nearer than
  `options.flat_clearance`, by default the thickness, in order of their parts. Two flanges a fold
  joins clash only nearer than the clearance or the fold's flat length less 0.01 mm, whichever is
  less. A flange and a fold's bend are not compared where the fold joins it, nor two folds' bends
  that join one flange. A pair that cannot be measured is in `skipped`.

## Fold order

- `Folding::new(sheet, flat, mesh)` takes a mesh of the sheet's part (`golf_visibility::MeshedBody`)
  and lays each triangle's corners flat: with the flange whose side its face is on, or the fold one
  of whose cylinders it is, or else as `FlatPattern::place` lays them. A triangle with a corner none
  of these places is left out and counted in `unplaced`. A pose gives each fold of `flat.folds` an
  angle. `posed(pose)` places the corners: a flange's with the motions of the folds from the root to
  it, and a bend's on an arc that keeps the bend's flat length, so its neutral radius at an angle is
  its flat length over that angle. At the folds' full angles (`formed`) the corners are the mesh's,
  and at none they are the blank's.
- A bend is made with a setup: a press brake's punch and die (`Setup::PressBrake`), a hem pre-bent
  to `PREBEND_ANGLE`, 150 degrees, in a V die and closed between platens (`Setup::Hem`, for folds of
  `HEM_ANGLE`, 2.8 radians, or more), or a folder clamping either flange (`Setup::Folder`). The
  tools are prisms set in the bend's frame: the punch's wedge and body above the middle of the
  fold's inside, the die blocks either side of the V below it, placed for the outside radius the
  bend has at the angle its stage ends at, the bed under them, the platens against the flanges'
  outsides, the folder's beam and table either side of the clamped flange. Each runs along the bend,
  and, where the shortest tool is longer, past each end as far as that tool overhangs
  (`Span::Reach`), and past that to the part's size (`Span::Beyond`). The punch's height, the die
  blocks' depth, the platens' height and depth, and the folder's clamp depth, beam height and table
  depth are grown to the size of the posed part's box. `PressBrakeTooling::shop` and `fixed_opening`
  are two sets of tools.
- `clearance(made, bend, toolings)` poses the part with `made` formed and the other bends flat, and
  turns `bend` from flat to its full angle, every `STROKE_STEP`, 5 degrees, and at its prebend; the
  dies are placed only at the angle their stage ends at. A tool piece meets the part where it and a
  triangle not of the bend's own cylinders reach into each other by more than 1e-9 mm. Over the
  bend, or a bed, that is `Blockage::Fouls`, with the faces met over the stroke and the first angle;
  past both ends it is too, as no tool can be set, with the faces met past either end, once each in
  key order, and the first angle any was met; past one end only, or beyond, it sets `ToolWidth`. A
  setup with no tool for the fold is `Blockage::NoTool`. Setups are tried a cost group at a time,
  the standard punch and die and the folder first, then another die, another straight punch, a
  gooseneck either way round and a hem, stopping at the first group that makes the bend.
- `order(tooling)` unfolds the part as modelled: each round it takes the first bend, in key order of
  those the part need not be turned over for and then of the rest, that the setup getting in the way
  least (fewest blockages, then cheapest, then least cut to size) can make with the other bends
  still formed. The order made is the reverse. Bends no round can take are `stuck`, with the nearest
  setup's blockages. `best_order` gives the press brake's order where it makes every bend, else the
  folder's, else whichever of those and both together leaves fewest stuck.
- `reorientations(order)` are the angles the part turns between each two bends in turn: between the
  way the punch stands at the end of the first and at the start of the second, with the bends so far
  formed. A turn of more than a right angle, by 1e-4 radians, is a turnover (`turnovers`).
- `tool_shapes(chosen, toolings)` gives each fold's tool pieces on the part as modelled, for the
  setup `chosen` names or else the plainest, leaving out the pieces beyond the shortest tool.

## Assemblies

- `AssemblyFeatures::build(parts, instances, options)` takes each part, in its own frame, with its
  holes as `Machined` finds them, and each instance's part and placement into the assembly's frame.
  An instance of a part that is not there is `FeatureError::NoPart`, and a part that cannot be
  meshed fails the call. Each part is meshed once, as `golf_clearance::MeshedFaces::of_part` meshes
  it, and the mesh moved to each instance. Results name instances by their places in `instances`,
  holes by their places in their parts' holes, and faces by their keys in their parts, the same for
  every instance.
- Each pair of instances whose meshes' boxes, grown by the meshes' deviations, come within `within`
  mm of each other, `within` from the options, is measured with `golf_clearance::contacts_within`,
  the lower instance first. A `Contact` is each pair that touches, overlaps or comes within
  `within`, in order of the pairs; its `faces` are each instance's faces within the distance of the
  other's or whose shapes overlap them, leaving out those that meet the other's only at an edge, in
  key order, and its `clearance` is the least distance between the two where they are apart. A pair
  that cannot be measured is in `skipped` with the error.
- `overlaps` are the pieces each pair that overlaps encloses, in order of the pairs and then of the
  pieces' boxes' lowest corners: the solids of the parts' intersection, or where it failed, of the
  meshes' intersection that each enclose more than their area times the meshes' deviation, and where
  a piece of one part lies inside the other with no faces crossing, of the intersection found on its
  own. A piece is kept where twice its volume over its area, how thick a thin slab is, is more than
  the options' `overlap_thickness`, or where that is `None`, the larger of the two parts'
  tolerances, a part's being the largest of its vertices', edges' and faces'; with its volume, its
  box, a point on its boundary, and whether it was found on the faces (`exact`). A pair that
  overlaps but whose pieces cannot be found, as both intersections failed or the faces' shapes alone
  show the overlap, is in `skipped` as well as in `contacts`.
- `coaxial_holes` are each pair of holes of different instances whose ends, at the hole's entry and
  as deep as it is along its axis, each lie within `AXIS_TOLERANCE` of the other's axis, and whose
  spans along the first's axis are no further apart than the larger diameter; `gap` is how far apart
  they are, zero where they touch or overlap. Pairs come in order of their holes, by instance and
  then by place in the part's holes.
