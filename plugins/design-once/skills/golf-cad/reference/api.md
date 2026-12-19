# golf's API in scripts

- [Edit results](#edit-results)
- [Rebuild from an operation listing](#rebuild-from-an-operation-listing)
- [Parts](#parts)
- [Sketches, in their plane (XY unless placed)](#sketches-in-their-plane-xy-unless-placed)
- [Features](#features)
- [Placement](#placement)
- [Selecting faces, edges and vertices](#selecting-faces-edges-and-vertices)
- [Measurements](#measurements)
- [Files](#files)
- [Paths, for sweeps](#paths-for-sweeps)
- [Images](#images)
- [Entity correspondence](#entity-correspondence)
- [Differences](#differences)
- [Overlaps](#overlaps)
- [Engineering simulations](#engineering-simulations)
- [System models](#system-models)
- [Assembly comparison](#assembly-comparison)

Lengths are in millimetres, angles in degrees, and points and vectors are tuples. Use methods such
as `part.name()`, `box.min()` and `mesh.points()`. Named constants such as `Axis.Z` are attributes.

Topology edits change the part in place. Capture the returned `Changes` or the operation result with
`changes()`. Keep the part in its own variable. Transforms and metadata setters can return `None`.
After `alias = plate`, an edit through either name changes the same part. To keep both versions,
call `branch = plate.fork()` and select from the branch before editing it. A handle follows its
entity through later edits of the same part: a trim, fillet or move keeps it, a split leads it to
every piece, and a merge to the one result. `handle.resolve(part)` lists what it became: one handle,
the pieces, or none where an edit removed it. An edit of one entity raises `AmbiguousError` for a
split handle and `NotFoundError` for a removed one; resolve it first. On a fork, call
`handle.resolve(fork)` to get the fork's handles. If you catch a failed edit, you can continue with
the same part. `handle.stable_id()`, such as `Face#3@` and the history's key, stays the same while
edits continue the entity. A fork and each load have their own. `part.flatten_tracking()` shortens
what resolving reads after many edits, without changing any result.

```python
from dataclasses import dataclass

from golf_py import Axis, FaceList, Location, Part


@dataclass
class BracketFeatures:
    rounds: FaceList
    holes: list[FaceList]


@dataclass
class Bracket:
    part: Part
    features: BracketFeatures


def build() -> Bracket:
    plate = Part.cuboid(40, 30, 5)
    plate.set_name("bracket")
    rounds = plate.fillet(plate.edges().parallel_to(plate, Axis.Z), 3)
    corners = [Location.translation(x, y, 2.5) for x in (-15, 15) for y in (-10, 10)]
    drilled = plate.hole(corners, radius=2)
    holes = [drilled.faces(i) for i in range(drilled.num_holes())]
    return Bracket(plate, BracketFeatures(rounds.treatment_faces(), holes))
```

For the choice between `diff`, `compare_entities`, `match_faces`, assembly movement, `contacts`,
`overlap`, `features()` and `measure`, read
[comparison guidance](../../golf-review/reference/compare.md). The entries below give their APIs.

### Debugging a single revision

A handle's `debug_record_key()` returns a `VolatileRecordKey`. Use `text()` to log it. A face, edge
or vertex list provides `debug_record_keys()` in list order. Keys can repeat on unrelated parts. Use
the exact part revision when investigating them. Its diagnostic lookups are
`debug_face_by_record_key()`, `debug_edge_by_record_key()`, `debug_vertex_by_record_key()`,
`debug_body_by_record_key()`, `debug_sheet_by_record_key()` and `debug_wireframe_by_record_key()`.
Check the record's `input_revision_id()` and `output_revision_id()` against the part's
`revision_id()`. Keep handles for subsequent edits.

## Edit results

Geometry edits return `Changes` or a result with a `changes()` method. Each `EntitySet` groups
handles by kind, for example `changes.created().edges()` or `changes.removed().faces()`.

- `created()` gives new entities in the result. A face made from an edge belongs here.
- `modified()` gives current entities that continue affected input entities. A split can give
  several successors. A merge gives one successor shared by several inputs.
- `removed()` gives input handles with no successors. Resolving them on the edited part gives an
  empty list.
- `unresolved()` gives input handles whose successors could not be established. Resolving them
  raises `UntrackedError`.
- Each `Continuation` in `continuations()` pairs `before()` with its successors in `after()`. Use
  that correspondence when a saved feature refers to the input geometry.

Capture the operation's result when you edit. It stays available after any later geometry or
metadata edit. Save it with an explicitly owned part when a later stage will need the geometry.
After ordinary pickle use `handle.resolve(part)` to obtain current handles on the supplied part.
When using a list such as `changes.created().edges()` to select edges for another edit, pass the
part to its geometric filters.

For example, select edges a fuse introduced at the height of a joint.

```python
join = part.fuse(boss)
seam = [edge for edge in join.intersection_edges()
        if all(abs(point[2] - joint_z) <= tolerance_mm for point in edge.ends(part))]
rounding = part.fillet(seam, radius)
rounded_faces = rounding.treatment_faces()
```

## Rebuild from an operation listing

A SolidWorks listing gives the operations in order. The `F` numbers belong to the source file. Keep
Golf handles from the start. Use `profile` for the contours and `g.Plane(origin, x, n)` for the
sketch frame. Keep construction curves and loose lines separate from the solid profile.

**Extrusions and surface limits.** For `dir=-n`, negate a blind depth. For a parallel
`up_to_surface` end, keep the target face or plane as the reference. Golf takes a distance. Use
`limit_travel.signed_along_sketch_n` directly for a normal extrusion. The sign already includes the
direction. A sloping or curved target needs a trim to that surface. A surviving `extent` or a
distance at one point cannot reproduce that trim.

```python
import math

import golf_py as g

(b1,) = sk1.extrude(part, thickness).regions()
(b2,) = sk2.extrude_add(part, b1.body(), signed_distance).regions()
```

**Chamfers and fillets.** For multiple regions, collect the named faces from all relevant regions.
Use the listing's `edge_groups` expression with this helper. Resolve the two sets separately just
before the edit.

```python
def shared(part, left, right, count):
    a = set(part.resolve(list(left)))
    b = set(part.resolve(list(right)))
    edges = []
    for edge in part.edges():
        faces = edge.faces(part)
        if len(faces) != 2:
            continue
        u, v = faces
        if u != v and ((u in a and v in b) or (v in a and u in b)):
            edges.append(edge)
    assert len(edges) == count, (len(edges), count)
    return edges


edges = shared(part, b1.end_faces(), b2.walls(), count=1)
part.fillet(edges, radius)
```

The count checks one edge per support pair. A split can change that count. If the check fails, match
`support_pairs` by their `support_surfaces` and inspect the pieces. Combine all groups for one
feature before the call. The final `faces` can include extra corner faces.

**Draft.** Resolve the named walls before the edit. For a planar wall, match its outward
`before_normal` and the plane through `fixed_point`. Allow for rounding in the listed coordinates.
Pick an in-plane vector for `x`. A positive `signed_angle` leans into the material along `pull_dir`.
A negative angle leans out. Keep the plane normal in the listed direction.

```python
(wall,) = [
    f for f in part.resolve(boss.walls())
    if f.kind(part) == g.SurfaceKind.Plane
    and math.dist(f.normal(part), before_normal) <= direction_tolerance
    and abs(f.plane(part).to_local(fixed_point)[2]) <= tolerance_mm
]
part.draft([wall], g.Plane(point, x, pull_dir), signed_angle)
```

**Hole Wizard.** The hole helpers take no drill point angle. For a pointed blind hole, revolve the
full section on XY with radius along X and depth along Y. Use the saved radius. The point adds
`radius / math.tan(math.radians(tip_included_angle) / 2)` beyond `depth_to_cylinder_end`. For a
simple tapped bore, use this function once per entry. Choose a radial vector perpendicular to the
drill direction.

```python
def tap(part, curves, entry, direction, radial, thread, thread_depth):
    tool = g.Part.empty()
    section = g.Sketch.from_curves(tool, curves)
    section.revolve_about(tool, g.Axis(entry, direction), radial)
    cut = part.cut(tool)
    (wall,) = cut.tool_faces().of_kind(part, g.SurfaceKind.Cylinder)
    rims = wall.edges(part).of_kind(part, g.CurveKind.Circle)
    rim = min(rims, key=lambda e: math.dist(e.axis(part).origin(), entry))
    part.thread([wall], thread, length=thread_depth, start=rim)
    return wall
```

Opposite bores can share an axis. Keep the wall from each cut for the thread and any
`part.set_face_colour(wall, rgb)` override. For a stepped bore, select the tap cylinder by radius
within that cut. For a through counterbore, use `counter_bore_hole` with `depth=None`. The
location's local −Z must point along `dir`.

**Feature mirror.** Copy the placed seed sketch to a separate tool before the original cut. At the
mirror operation, reflect the tool and save the Boolean result under the listed name. For a mirrored
drill, reuse the same section at the reflected entry and direction.

```python
tool = g.Part.empty()
sketch.copy_to(part, tool).extrude(tool, signed_depth)
(pocket,) = sketch.extrude_cut(part, body, signed_depth).regions()
# At the mirror step, after any intervening edits
tool.mirror_by(mirror_plane)
reflected = part.cut(tool)
walls = reflected.tool_faces()
```

## Parts

- `Part.cuboid(x, y, z)`, `cylinder(radius, height)`, `cone(bottom, top, height)`, `sphere(radius)`,
  `torus(major, minor)` take an optional `at=location` after centring. Either cone radius, but not
  both, may be zero.

- `part.loft([sketch, ...])` adds a solid through sketches of the part; see Sketches.

- `Part.skin([PathLoop([path, ...]), ...], match_curves=False, ruled=False, capped=True)` lofts
  closed loops of paths in space, each path taken either way along, in order round its loop. A
  `PathLoop`'s paths may close several loops: the largest is the outer one, the rest holes, matched
  loop to loop. Sections that are open runs give an uncapped sheet. Each capped end is a plane where
  its paths lie in one, otherwise an exact NURBS surface (the ruled surface between two paths, or a
  Coons patch); a cap that would fold is refused. `capped=False` gives the sides as a sheet.
  `Path.nurbs(degree, points, weights, knots)` makes a path from a clamped NURBS curve's data,
  `weights=None` for one that is not rational.

- `part.fuse(other)`, `cut(other)`, `intersect(other)`, and `part.fuse_all([others])` /
  `cut_all([others])` edit the receiver. So does `exclusive_or(other)`, which keeps what is inside
  exactly one of the two, each part less the other as solids of their own. Each returns
  `BooleanEdit` with `tool_faces()` and `intersection_edges()` from the operand geometry.

- `part.pieces(other)` changes neither part and returns `Pieces`: `part()` is a new part with this
  part less `other`, what they share, and `other` less this part, each a solid of its own;
  `pieces()` gives a `Piece` for each solid in that order: its `body()`, with `in_target()` and
  `in_tool()` saying which parts it lies in; `shared()` gives a `SharedFaces` for each pair of faces
  `a()` and `b()` of two solids that lie on each other, facing opposite ways. Each call of `part()`
  gives a new fork to edit. Keep that fork and resolve the returned handles on it, for example
  `body, = result.pieces()[0].body().resolve(fork)`. Where `other` holds only sheets, `pieces()` are
  this part's solids cut by them, as `split_by` cuts them, `shared()` the two faces on each cut, and
  `sheets()` the parts of the sheets outside this part, as sheets of `part()`; sheets that
  `split_by` refuses raise `UnsupportedError`. Sheets in this part raise `UnsupportedError`.

- `part.extrude_entities(faces, edges, vertices, direction, distance)` sweeps the part's own
  entities beside it and returns `Pieces`: each planar face a solid, each edge a sheet, each vertex
  a wire line. `part.revolve_entities(faces, edges, vertices, axis, angle)` turns them by `angle`
  degrees about any axis: a vertex sweeps an arc, a line skew to the axis part of a hyperboloid, and
  a face the space it passes through. Each face's solid is a piece of its own, split where it
  overlaps another's or the part's as `pieces` does; a face of a sheet becomes what it sweeps, and
  an edge or vertex of a face swept adds nothing. A sweep that stays in a plane gives what it
  covers: a face moved along its plane or turned about its normal a sheet, an edge moved along
  itself a line, a vertex on the axis a point. Faces must be planar, with edges that are lines, arcs
  of circles or ellipses, or splines. An edge of any kind sweeps: a helix exactly where it is moved,
  or turned about its own axis, and a spline fitted to it otherwise. An arc across an axis through
  its centre, turned more than 180 degrees, raises `UnsupportedError`. Pass `[]` for a kind you do
  not sweep. The input part stays unchanged. To select just the sheets added by the sweep, use
  `fork = result.part()` and `sheets = fork.resolve(result.sheets())`.

- `part.cookie_cut(tool, Combine.Cut)` edits the receiver: it keeps the part's faces that the
  Boolean (`Combine.Fuse`, `Combine.Cut` or `Combine.Intersect`) with `tool` keeps, cut where
  `tool`'s faces cross them, as sheets in place of its solids. It keeps no part of `tool`'s faces,
  where the Boolean joins one with a face of the part too. The `CookieCut` result gives `sheets()`.
  The list and part are empty where the Boolean keeps none of its faces. The part keeps its product
  choice: an explicit product holds only what its owners became, so a chosen body cut to sheets
  leaves it empty.

- `part.imprint(other)` edits the receiver: its faces are cut where `other`'s faces cross them and
  along `other`'s edges that lie on them, keeping every piece and the volume; `other` does not
  change. `Imprinted` gives the new `edges()`, the split `faces()` and any `marks()`. `heal()` joins
  the pieces again. Either part may hold sheets. A wire in either part raises `UnsupportedError`. A
  cut that ends inside a face, as along a sheet's edge, becomes a mark there.

- A Boolean keeps a result whose shells touch, as a ball cut from the box it just fits: its
  validation report lists `ShellContainment`, and a later `fillet`, `chamfer` or other operation
  that is not a Boolean refuses the part. Make a void clear the outside by more than the tolerance
  where the part must be valid.

- `Part.union(parts)` Boolean-fuses the parts' material into a new independent Part (and can fail on
  invalid or open geometry). A union needs at least one part. To group without fusing, use
  `assembly = g.Assembly("arm"); assembly.place(base, "base"); assembly.place(link, "link", transform)`:
  each part and placement remains distinct. `Part.difference(first, tools)` and
  `Part.intersection(first, second)` also give independent parts; a difference with no tools forks
  the first part.

- `fillet(edges, radius)`, `chamfer(edges, distance)` and
  `chamfer_two_distances(edges, a, b, reference)` take one `Edge` or a list or selection of edges.
  `a` runs along the face `reference`, which each edge must bound, and `b` along the other. `fillet`
  uses blending only; request `fillet_cut(edges, radius)` separately for the cutting strategy. A
  failed strategy never triggers another strategy automatically. Each returns an `EdgeTreatment`
  with `treatment_faces()` for the new rounds or bevels.

- `fillet` and `chamfer` round or bevel edges convex or concave (inside corners too): lines between
  planes, whole circles between a plane and a coaxial cylinder or cone, and chains of lines and arcs
  that meet tangentially, as round an extruded rounded rectangle. `fillet` also rounds other edges
  between faces of any kind, such as the ellipse where a plane cuts a cylinder aslant, the curve
  where two cylinders meet, or a line between a plane and a cylinder, and chains of such edges that
  run on through vertices where the faces beside them meet smoothly, as round the top of a rounded
  box, with corners where two or three of them meet (three close the corner with a ball). A round
  ending at a vertex of more faces is cut by each of them; one ending where a face runs on smoothly
  past it is cut by the face beyond, or closed by a flat end square to the edge. `fillet` also
  rounds edges of sheets, ending each round where the sheet ends, rounds convex and concave edges
  that meet at a vertex (the concave ones first, the convex ones then carried round them), and
  leaves seam edges as they are, refusing one along which its face creases. `chamfer` refuses those
  edges, and convex and concave blends that meet at one vertex (round those in two calls where they
  do not meet). Both refuse a radius larger than a corner's (equal to it closes the corner with a
  sphere), larger than a curved face's radius, or one that reaches a whole circle's axis.
  `fillet_cut` takes lines, arcs and splines in the plane of one of their faces, but not more than
  two blends at a vertex, concave blends that meet, or convex and concave edges in one call. A cut
  can credit a spline for new edges without identifying its successors. In that case the spline
  appears in `changes().unresolved().edges()`. Use `treatment_faces()` for the new blend.

- `fillet_varying(edges, start_radius, end_radius)` rounds each edge by a radius that changes
  linearly from its start, the first point of `edge.ends(part)`, to its end. Equal radii round the
  edges as `fillet` does. Different radii take lines between two planes whose end vertices are
  corners of three planes, and arcs on a plane beside a cylinder or cone about their axis that end
  on planes square to them, at vertices no other chosen edge shares.

- `fillet_law(edges, knots, radii)` rounds each edge by a radius that follows a B-spline law of
  degree 1 to 3: `radii` are its control values over the clamped `knots`, the first knot at the
  edge's start and the last at its end, in proportion to length. For example
  `knots=[0, 0, 0, 1, 1, 1]`, `radii=[4, 2, 4]` narrows to the middle and widens again. Equal radii
  round as `fillet` does. Other laws take lines `fillet_varying` takes, and chains of lines and arcs
  on a plane that meet tangentially, such as the rim of an extruded rounded rectangle, whose open
  ends are on planes square to them. Along a chain each section square to an edge is the arc of the
  law's radius; where two edges' radii differ at the vertex they share, a flat face between their
  two sections joins them. Along a line a smooth law gives one exact face; where the slope rises at
  a knot a band of the ball joins two faces, and where it drops between linear stretches the two
  faces meet in a crease. A law whose slope drops at a knot next to a curved stretch, or that bends
  too sharply for its balls, is refused.

- `chamfer_law(edges, knots, distances)` bevels each edge back along each face by a distance that
  follows a law, given as `fillet_law` takes its radii and its edges: one flat-sectioned face along
  the edge, split where the law's slope jumps. The end faces of a varying chamfer must be square to
  its edge.

- `chamfer_offsets(edges, first, second, reference=None)` bevels with a face `first` from
  `reference` and `second` from each edge's other face, measured along each face's normal, where
  `chamfer_two_distances` measures along the faces. Unequal distances need `reference`. It takes the
  edges `fillet` rounds, between faces of any kind: chains, closed rims such as the ellipse where a
  leaning cylinder meets a plane, corners of two or three chamfers, corners where convex and concave
  edges meet (the concave edge first), and a sheet's edges, ending where the sheet ends.

- `Part.fillet_between(first, a, second, b, radius, side_a=FilletSide.Front, side_b=FilletSide.Front, section=FilletSection.Circle, arc=FilletArc.Short)`
  gives a new part holding, as sheets, the fillet between face `a` of `first` and face `b` of
  `second` (the same part twice works). The ball is on each face's front (where its normal points)
  or `FilletSide.Back`, and the fillet runs only where the ball touches both faces inside their
  bounds. `FilletSection.Flat` gives the straight section between the contacts. `arc` picks the arc
  of the round section: `FilletArc.Mirror` reflects it about the line between the contacts, a groove
  that crosses the faces instead of meeting them smoothly; `FilletArc.Complement` takes the longer
  arc of the ball's circle; `FilletArc.MirrorComplement` the longer arc of the mirrored one. A
  mirrored arc works between any two faces the round one does, unless its circles reach past the
  ball centres' radius of curvature. The faces are not changed.

- `shell(thickness, openings)`, `shell_outward(thickness, openings)`, `offset(distance)`,
  `draft(faces, plane, angle)`, `mirror_by(plane)`, `split(plane, Keep.Above)`, `Keep.Below`, or
  `Keep.Both` for each side as a solid of its own in one part (`part.solids()` gives them); each
  edits the part. `scaled(factor)` gives a new part scaled about the origin, with the same product
  choice; it refuses lofts, sweeps and other surfaces it cannot scale. Shell hollows the bodies that
  own the opening faces. An empty list hollows every solid. `shell_outward` puts the wall outside
  the faces instead, so the solid becomes the cavity: the wall is rounded round each convex edge
  with the thickness as radius, and ends level with each opening. Both leave sheets as they are;
  `offset` moves them too.

- `offset_sharp(distance)` and `shell_outward_sharp(thickness, openings)` are `offset` and
  `shell_outward` with no rounding: each edge and corner is where the moved faces, extended, meet,
  so a box offset by 1 is a box 2 bigger each way. They refuse a face the move shrinks to nothing or
  takes past a neighbour, a corner whose moved faces do not meet in one point, and a sheet crease
  whose faces move apart.

- `part.split_by(tool, Keep.Above)` edits the part: it cuts the part's solids by `tool`'s sheets,
  keeping the side the sheets' faces point to, or `Keep.Below` or `Keep.Both`. Sheets that stop
  inside a solid, only touch it or lie along one of its faces, solids or wires in `tool`, and a tool
  that cuts no solid, raise `UnsupportedError`. With `Keep.Above` or `Keep.Below`, so does a solid
  between two sheets that face the same way, which is on both sides of the tool; `Keep.Both` takes
  it. A solid the sheets do not cut, beside ones they do, takes the side of the tool face whose
  surface, extended past the face's edges, is nearest it. `split` and `split_by` cut only solids:
  they leave the part's sheets and wires as they are, whatever the `Keep`. The `Split` result gives
  the remaining bodies in `above()` and `below()`. For `split_by(..., Keep.Both)` use
  `changes().modified().bodies()` to find bodies affected by the unsided cut.

- `heal()` joins faces on one surface and edges along one curve, and takes out seams, without
  changing the shape. Run it on an imported part when an operation refuses its split faces or arcs.

- `part.split_face(face, sketch)` edits the part: it splits `face` along the curves of `sketch`, a
  sketch of the part, where they are inside it, keeping every piece; a sheet stays one sheet and a
  solid stays closed. The curves must lie on the face's surface. A curve, or the part of one, that
  does not reach the face's edges at both ends becomes a mark. Like `imprint`, both `split_face` and
  `project` return `Imprinted`.

- `part.project(sketch)` edits the part: it splits each face where the curves of `sketch`, a sketch
  of the part, projected along the normal of the sketch's plane either way, land on it first,
  keeping every piece. A projection that lands on no face raises `InvalidArgumentError`; one that
  ends inside a face becomes a mark there.

- `remove_faces(faces)` takes a feature out: give it the faces of a hole, boss, pocket, slot
  breaking across edges or corners, fillet, chamfer, or fillet ring (including split or seamed
  neighbours), and the faces beside each opening extend to meet and close over where it was. A
  neighbour keeps its area, except it may lose a cut-off region bounded only by its edges against
  the removed faces and its own new or lengthened edges, as at the end caps of a concave fillet.
  That cut-off region may also include the shortened end of a kept edge between two neighbours where
  a third neighbour crosses strictly inside it, as where a convex fillet ends under a ceiling or on
  a floor. One of those two neighbours must grow across the cut-off span, and the shortened edge
  cannot be removed whole or joined or extended at its other end. No kept vertex, inner loop, or
  mark may lie inside the lost region, and the face must stay one non-empty piece. Coincident
  neighbours that join into one region merge under the lowest face key, while those remaining in
  separate regions stay separate faces with their own handles and marks. A torus or sphere corner
  patch may also be removed with another fillet while an adjacent cylindrical fillet keeps running.
  It raises `UnsupportedError` (naming the blocking faces in both the error message and `entities`)
  when a neighbouring surface cannot be extended, an opening does not close, a neighbour would
  shrink outside those rules, neighbours meet tangentially (or a partial fillet chain is removed
  outside that corner-patch case), the closure is ambiguous, the closure search reaches its limit, a
  grown face would cross another face, coincident neighbours have opposite sense, a seam cannot be
  removed, or an intersection trace fails.

- `offset`, `shell`, `shell_outward` and `draft` move faces. They support planes, cylinders, cones,
  spheres and tori whose edges are lines and circles, at vertices of three faces, or of more where
  the moved faces still meet in one point and no edge there is rounded. A moved plane meets a
  cylinder or cone beside it along their exact ellipse, parabola or hyperbola, so `extrude_tapered`
  takes lines that meet arcs at corners. `draft` also turns faces extruded from splines along the
  plane's normal, and `offset` and `shell` move them. They refuse other edges, loft and sweep faces,
  and other vertices of more than three faces. The sharp forms round no edges, so they take any
  vertex of more than three faces where the moved faces still meet in one point, as at a square
  pyramid's apex. A curved `fillet_law` face along a line alone moves exactly to the fillet of the
  same balls grown or shrunk by the distance, so `offset` and `shell` work on such parts both ways:
  moving out, the edge where the fillet meets an end face is rounded by a pipe of the distance about
  where it was. `thicken` and sheet offsets move such faces too. Shrinking a ball to no radius is
  refused. A `chamfer_law` face moves exactly with `offset` inward and `shell`; `offset` outward
  refuses it. Where they refuse, build the offset shape again from its sketch, offset with
  `sketch.offset(d)`.

- `hole(locations, radius, depth=None, tip_angle=None)` drills along each location's -z. Put the
  locations on the face to drill, such as `Location.translation(x, y, top)`. Omit `depth` to drill
  through the part. The result is `Drilled`. Use `num_holes()` for the count and
  `faces(location_index)` for the faces from a location in input order.

  For a drill point, give a depth to the end of the cylinder and an included angle in degrees. The
  angle must be greater than 0 and less than 180. The point extends beyond that depth. Use
  `bore_faces(i)` and `entry_rim(i)` to thread just that cylinder, even if another hole shares its
  axis. The faces exclude the point and any wider recess. If no circular edge survives at the entry,
  `entry_rim(i)` returns `None`. A location that misses the part has no faces or rim.

  ```python
  part = Part.cuboid(30, 20, 30)
  locations = [Location.translation(x, 0, 15) for x in (-7, 7)]
  drilled = part.hole(locations, radius=2.5, depth=12, tip_angle=118)
  for i in range(drilled.num_holes()):
      part.thread(drilled.bore_faces(i), "M6", length=9, start=drilled.entry_rim(i))
  ```

- `counter_bore_hole(locations, radius, bore_radius, bore_depth, depth=None, tip_angle=None)` and
  `counter_sink_hole(locations, radius, sink_radius, depth=None, angle=90, tip_angle=None)` use the
  same placement and result. The bore starts below the recess. For a pointed hole, leave some
  cylinder below the recess and keep the countersink tip inside the drill point.

- Threads. Each takes a `ThreadSpec` or a designation: `"M6"`, `"M8x1-6g"`, `"1/4-20 UNC-2A"`,
  `"G1/2"`, `"Rp1/2"`, `"Tr20x4"`, `"Tr20x8P4-LH"`. Unlisted sizes and pitches are refused.

  A standard thread is cosmetic: the part records it on a plain cylinder (a shaft's at the major
  diameter, a hole's at the minor) and its faces, volume and mass do not change. The viewer and
  `golf render` draw it as a drawing does: the cylinder shaded along the helix, with a circle at
  each end. `mesh()` leaves it out. `model_threads` cuts the grooves.

  `thread`, `tapped_hole`, `cut_thread`, `model_threads` and `bore_clearance` return a `ThreadEdit`.
  Use `edit.changes()` for the whole operation. `edit.groups()` gives a `ThreadGroup` per location
  or selected thread in input order. Repeated selections repeat the group and cut once. With no
  selection, modelling uses `part.threads()` order. Save the handles you need with your part.

  ```python
  plate = Part.cuboid(24, 12, 6)
  tap = plate.tapped_hole([Location.translation(x, 0, 3) for x in (-6, 6)], "M4")
  left, right = tap.groups()
  clearance = plate.bore_clearance([left.thread()]).groups()[0].clearance_faces()
  groove = plate.model_threads([right.thread()]).groups()[0]
  flanks = groove.flanks()
  ```

  Each group lists the faces the tools left, by role. Use `drill_faces()` and `chamfer_faces()` for
  drilling and finishing, `clearance_faces()` for opening a bore, and `flanks()`, `major_faces()`,
  `minor_faces()` and `run_out()` for a cut groove. Unused lists are empty. `group.thread()` gives
  the new `CosmeticThread` for a tap or annotation and `None` otherwise.

  - `Part.threaded_rod("M6", 20, at=None, ends=None)`: a rod along z, centred like `cylinder`,
    threaded all along. Its thread is `rod.threads()[0]`. `ends=ThreadEnd.Chamfer` chamfers both
    ends now.

  - `plate.tapped_hole(locations, "M6", depth=None, thread_depth=None, entry=None, tip_angle=None)`:
    a hole at the minor diameter placed as `hole` places it, threaded from the location. As with
    `hole`, `depth` excludes the drill point. The thread stops within the cylinder. It gives one
    group per location. `entry=ThreadEnd.Chamfer` chamfers the hole's mouth now. A rod and a hole of
    one spec at one location fit: the ridge's middle and the groove's are on the location's +x.

  - `part.thread(faces, "M6")` threads an existing cylinder, outside a shaft or inside a hole, and
    gives one group. `faces` may be a `Hole` from `part.features().holes()`, which threads its
    narrowest cylinder step. The diameter must suit the thread (an M6 shaft is 5.82 to 6, an M6 hole
    4.917 to 5.153), and the message says the range when it does not. Keyword options: `length`,
    `start` (a circle edge at the end to start from), `start_finish` and `far_finish`
    (`ThreadEnd.Through`, `RunOut` or `Chamfer`; `Chamfer` cuts its chamfer now), `through` (a point
    the middle of a ridge passes through). When cut, the groove runs through an open end, also
    through a chamfer or fillet, and runs out over its last pitch against a shoulder, a hole's floor
    or part-way; `ThreadEnd.Through` stops it square there instead. At a pointed end (a cone past
    the end closing to a point on the axis, as on a wood screw) a one-start groove runs on over the
    point, its depth falling to nothing there; its root stops half a pitch from the axis.

  - `part.cut_thread(faces, spec)` cuts a custom groove (`ThreadSpec.custom`) at once, with the
    options of `thread`, and gives one group. `thread` refuses a custom groove.

  - `part.threads()` lists the part's cosmetic threads. A `CosmeticThread`, such as
    `Thread#1@<history>`, follows its cylinder through later edits, as a face handle does:
    `resolve(part)`, `spec(part)`, `side(part)`, `faces(part)`, `axis(part)`, `band(part)` (a tuple:
    where it starts and stops along the axis) and `length(part)`.

  - For `model_threads` and `bore_clearance`, each input selects one annotation. Several faces of a
    split cylinder can share one annotation. To select several annotations from a single handle,
    pass `thread.resolve(part)` as the list.

  - `part.model_threads()` cuts every recorded thread, `part.model_threads([thread])` only those
    given, in one edit; `part.with_threads_modelled()` gives a cut copy and leaves the part as it
    is. Find the annotations consumed by modelling in `edit.changes().removed().threads()`. An edit
    that removes all of a thread's cylinder drops its record: `edit.changes().dropped_threads()`
    lists it. A cut with a threaded tool, such as a bolt, records the fitting thread in the part:
    `edit.threads_made()` lists it.

  - `spec.clearance_diameter(fit=ClearanceFit.Medium)` gives the clearance hole for a bolt (`Fine`,
    `Medium` or `Coarse`): ISO 273's for metric (M6 is 6.4, 6.6 or 7), ASME B18.2.8's close, normal
    or loose for unified (1/4 is 0.266, 0.281 or 0.297 inch). `ExtraCoarse` is JIS B 1001's class 4,
    for cast-in holes, metric M4 to M39 only (M6 is 7.8). Other threads and sizes the standard does
    not list are refused. `spec.tap_drill_diameter()` gives the tap drill.

  - `part.bore_clearance(threads, fit=ClearanceFit.Medium, diameter=None)` opens internal threads to
    clearance holes in one edit: every narrower cylinder on the thread's axis is bored out, and the
    records are listed in `edit.changes().dropped_threads()`. `diameter` must be larger than the
    major diameter, for threads of one size.

  - A bolted joint: a bolt clamps only the parts it passes through freely. Tap the hole in every
    part (or cut it with the bolt), then open it with `bore_clearance` in every part but the last:

    ```python
    top = Part.cuboid(30, 30, 10, Location.translation(0, 0, 15))  # z = 10 to 20
    base = Part.cuboid(30, 30, 10, Location.translation(0, 0, 5))  # z = 0 to 10
    top.tapped_hole([Location.translation(0, 0, 20)], "M8")
    base.tapped_hole([Location.translation(0, 0, 10)], "M8")
    top.bore_clearance(top.threads())  # a 9 mm hole: the bolt clamps top to base
    bolt = Part.threaded_rod("M8", 16, Location.translation(0, 0, 12))
    ```

    A build's reply (`warnings`) and `golf contacts` warn when a bolt's thread fits threads in two
    or more parts.

  - A SolidWorks part read with `import_cad_file` has a thread on each bore of its Hole Wizard
    tapped holes, with the hole's designation and depth, and on each face of its other cosmetic
    threads, internal or external. A thread golf cannot read or place keeps its callout as a face
    note, which `possible_threads()` reads. So does a thread whose size does not fit its cylinder,
    with a warning such as `M1.6 thread on a Ø3 face does not fit`: any file's threads are checked
    as `part.thread` checks them.

  - `part.possible_threads()` checks every owner, including tools outside the product. It lists the
    plain cylinders that may be threads, as most programs write threads to STEP files: a
    `PossibleThread` with `faces()`, `side()`, `axis()`, `diameter()`, `length()` and `guesses()`,
    the strongest first. Each `ThreadGuess` has `spec()`, `strength()`
    (`ThreadGuessStrength.Strong`, `Likely` or `Possible`), `reasons()` (each a `ThreadReason` with
    `kind()`, a `ThreadReasonKind`, and a line of `text()`) and `length()` (a callout's depth, or
    `None`). The reasons are the diameter (the thread's minor diameter, tap drill or major
    diameter), a 45° chamfer or a drill point at an end, and what the file said: a callout or a name
    naming the thread, Solid Edge's thread colour, the program that wrote it; a clearance hole's
    diameter counts against. Accept a `Strong` guess without asking, with
    `part.thread(t.faces(), t.guesses()[0].spec())`; check `Likely` and `Possible` guesses against
    the design documents or the user first. Cylinders with a thread are not listed, so an accepted
    one drops out. A found `Hole`'s `possible_thread()` is the `PossibleThread` on its faces.
    `assembly.possible_threads()` returns one `PlacedThreadReport` per placement in
    `iter_placed_parts()` order. Use `assembly.resolve_occurrence(report.occurrence_ref).part` with
    the face handles in `report.threads`. Only placed bodies supply candidates or mating evidence.
    An empty placement gives an empty list. A bolt and the hole it sits in that both fit one thread
    get `MatingPart` evidence and a `Strong` guess.

  - `ThreadSpec.named("Tr20x4", left_handed=True, starts=2)`, `.with_class("6g")`,
    `.with_allowance(0.2)` for printed parts, `.pitch()`, `.lead()`,
    `.major_diameter(ThreadSide.External)`, `.hand()` (`ThreadHand.Right` or `Left`),
    `ThreadSpec.listed(ThreadSeries.Metric)`. By size: `ThreadSpec.metric(8, 1)`,
    `ThreadSpec.metric_coarse(8)`, `ThreadSpec.unified(0.25, 20)`, `ThreadSpec.trapezoidal(20, 4)`,
    and `ThreadSpec.iso_form(7, 0.9)` for an ISO profile at a size no standard lists; each also
    takes `left_handed` and `starts`. `.with_starts(2)` sets the starts of any thread.
    `ThreadSpec.custom(part, chain, pitch)` makes a groove of your own for `cut_thread`: a `Chain`
    from x = 0 to x = 0, x the depth into the material and y along the axis. `.with_taper(angle)`
    puts a custom groove on a cone `angle` degrees from the axis, narrowing from the start end
    (widening for a negative angle); `cut_thread` cuts it into such a cone.

  - Taper threads (`R`, `Rc`, NPT) go on a cone of 1 in 16 on the diameter:
    `Part.threaded_rod("R1/2", 16)` makes one, small end at the bottom, or
    `part.thread(cone_faces, "Rc1/2")` records one on a conical hole. At the gauge plane (the gauge
    length from an external thread's small end, at an internal thread's wide end) the cone's
    diameter must be the crest's within a turn of the taper; the message says what it needs. The
    thread's `axis()` points to the cone's wide end. `tapped_hole` refuses taper threads: cut the
    conical hole first. A cut with a taper-threaded tool records no mating thread. A groove that
    cuts through a wall is refused when it is cut, and the part is unchanged.

- `part.move_by(location)` and `part.align(x, y, z)` edit the part. Use `Align.Min`, `Align.Centre`
  or `Align.Max` for alignment. `placed_at(locations)` gives a new part at each location.
  `sketch.moved(location)`, `plane.moved(location)` and `axis.moved(location)` return new values.

- `volume()`, `area()`, `centre()`, `bounding_box()` (a `BoundingBox`: `min()`, `max()`, `size()`,
  `centre()`), `converged()` (whether every face's integrals for those agreed). These, `mesh`,
  `distance_to`, `overlap`, `diff`, STEP export and placing the whole part read only the part's
  product.

- A part's product is the owners that make it up: by default all its bodies, otherwise all its
  sheets, otherwise all its wireframes. `part.set_product(bodies, sheets, wireframes)` chooses them,
  for example to keep a cutting tool in the part without exporting or measuring it; give each list,
  `[]` where none of that kind is wanted. The choice follows its owners through splits and merges,
  and a body an edit makes joins only when chosen. Three empty lists make an empty product: no area
  or volume, no box, centre or distance. `set_automatic_product()` returns to the default.
  `product_is_automatic()`, `product_bodies()`, `product_sheets()` and `product_wireframes()` read
  it. `align`, `projection_of` and holes without a depth use every owner. `volume()`, `centre()`,
  `overlap()` and `diff()` use only the product's bodies, and `area()`, the box and STEP all of it;
  a product of sheets alone has no volume or centre (`InvalidArgumentError`) and no diff
  (`UnsupportedError`).

- `validate()` gives a list of `Issue`s (`kind()`, an `IssueKind`; `message()`; `entities()`), empty
  for a valid part; `is_valid()`.

- `mesh(chord, angle)` returns a `Mesh`. Read `open_edges()` and `issues()` before relying on
  closure. `mesh.face(i)` gives triangle *i*'s face handle. For many triangles, read
  `unique_faces()` once and index it with `triangle_face_indices()`. Recompute the mesh after
  editing the part. `closed_mesh(chord, angle)` raises on an open surface. Each `MeshIssue` exposes
  `kind()` (a `MeshIssueKind`), `message()`, `position()`, `faces()` and `edges()`. A missing handle
  leaves a slot empty. The corresponding `debug_face_keys()` or `debug_edge_keys()` entries retain
  the exact diagnostic keys.

- `body.mesh(part, chord, angle)` and `sheet.mesh(part, chord, angle)` mesh that one body or sheet
  alone, in the part's frame, whether or not it is in the product. The mesh's issues, single
  precision included, are checked on that mesh alone, as in a file written from it. Use it to write
  one body to STL, or to check that one body closes. `body.closed_mesh(part, chord, angle)` and
  `sheet.closed_mesh(part, chord, angle)` raise unless that mesh is a closed surface. A body or
  sheet that an edit split or removed raises, as other handle calls do. A wireframe has no meshes.

- `part.match_faces(other, tolerance)` compares two parts in the same place, such as two reads of
  one design: a list of `FaceMatch`, each with its `change()` (a `FaceChange`: `Identical`,
  `Reshaped`, `Flipped`, `Split`, `Merged`, `Regrouped`, `Added` or `Removed`) and the face handles
  `faces(0)` (this part's) and `faces(1)` (`other`'s). Faces on one surface within `tolerance` mm
  with overlapping boxes form groups. A hole can make the actual regions disjoint. Leave out the
  tolerance to use golf's base tolerance, or more for a very large model.

- `distance_to(other)` gives a `Distance`: `distance()`, the nearest `points()` and the `faces()`
  they are on, measured on the faces. Use `face.distance_to(part, other, other_part=None)` or
  `face.closest_point(part, p)` for a face.

- `part.difference_at(location, other, other_location)` and
  `part.intersection_at(location, other, other_location)` return independent exact Boolean parts at
  the supplied placements. They read both inputs and change neither.

- `solids()` gives each solid as a part of its own, and `num_solids()` how many there are. Each is
  its own product, keeps the marks of its faces and holds none of the part's sketches or chains.
  `num_sheets()` and `num_wireframes()` count sheets and wireframes.

- A part can contain several bodies. A solid with a cavity is one body. A cut that separates two
  pieces leaves two bodies in the same part. `part.bodies()` returns their `Body` handles in
  ascending body-key order. Use `body.stable_id()` to name a body and `body.colour(part)` to read
  its own colour. Use `body = body.move_by(part, location)` to move only that body; the old handle
  still names it. The move keeps the face and edge IDs. Read them against the edited part for their
  new positions. After a split, `body.resolve(part)` gives the pieces. A fork has its own body
  handles.

- Every body is a closed solid. A sheet is a connected set of faces, open or closed, with no inside,
  such as a STEP surface model or an open STL mesh reads as; a wireframe is a wire or a lone point.
  `part.sheets()` and `part.wireframes()` give their `Sheet` and `Wireframe` handles beside
  `part.bodies()`; `part.sheet(id)` and `part.wireframe(id)` find one by id. A sheet gives
  `faces(part)`, `edges(part)`, `vertices(part)`, `area(part)`, `bounding_box(part)`,
  `is_closed(part)` (no free edges), `mesh(part, chord, angle)`, `closed_mesh(part, chord, angle)`,
  `placement(part)`, `colour(part)` and `move_by(part, location)`; a wireframe the same but faces,
  area, `is_closed` and the meshes. Solid operations leave sheets alone, but for `offset`, and
  Booleans refuse a part that holds one. Show a part with sheets with `sheets=n`, as `solids=n` for
  solids; a sheet's free edges are not findings. A part with bodies and sheets shows, measures and
  exports only its bodies unless `set_product` chooses the sheets too.

- `body.into_sheet(part)` turns a body into sheets in its part. Its `SheetsEdit` gives `sheets()`.
  `part.remove_body(body)` takes a body out of the part. `Sheet.from_faces(part, faces)` gives a new
  part holding copies of faces of `part` as sheets, one for each set of faces that join; the copies
  keep the faces' ids and `part` is unchanged. The new part has the automatic product; a sheet of
  `part` resolves in it to the sheets made of its faces, a body to nothing.

- `Part.sew(parts, tolerance)` gives a new part of the sheets that every face of `parts` sews into:
  edges and vertices within `tolerance` become one, each set of joined faces is one sheet facing one
  way, and a closed sheet faces out. An edge on one face is first split at each vertex within
  `tolerance` of a point inside it, so a face's side that meets the middle of another face's edge
  joins it. `Part.sew_solid(parts, tolerance)` sews and splits as `sew` does and makes each sheet a
  solid. `Part.sew_limited(parts, tolerance, vertices, edges)` sews as `sew` does, but two vertices
  join only if one of them is in `vertices`, and two edges only if one is in `edges`; what joins a
  listed one counts as listed after; only an edge in `edges` is split at a vertex. Pass every vertex
  or edge of `parts` to leave that kind unlimited. `sheet.into_solid(part, tolerance)` sews a
  sheet's free edges as `sew` does and makes it a solid in its part. Its `SolidEdit` gives `body()`.
  Where the result does not close, both raise `OpenedError`; for `into_solid` its `part` is the part
  as it was, its `sheets` the sheet, and `part` is unchanged. More than two faces on one edge is
  refused.

- A tolerance argument (`sew`, `sew_solid`, `into_solid`, `match_faces`) is a number of millimetres
  or a `Tolerance`. Leave it out, or pass `Tolerance.DEFAULT`, to let golf pick it: its base
  tolerance, or more for a very large model. `Tolerance.given(mm)` is the same as passing `mm`.
  Zero, a negative number, NaN, infinity and any other value raise `InvalidArgumentError`.

- `part.thicken(distance)` replaces each sheet of the part with a solid between the sheet and its
  faces moved `distance` along their normals, against them where negative; solids stay as they are.
  `part.offset(distance)` moves each sheet `distance` along its normals, and it stays a sheet. Where
  faces meet at a crease, as at the corner of a box's faces, both round the moved faces about the
  crease where they move apart and trim them where they move into each other; a corner where a
  crease that opens meets one that closes is refused. `thicken` also needs boundary edges that are
  lines or circles on planes, cylinders or cones, or any edges on planes, and refuses a part with no
  sheets.

- `sheet.trim(part, sketch, keep)` trims the sheet along the curves of `sketch`, of `part`,
  projected as by `project`, keeping the side joined to the face nearest the point `keep`. It
  returns a `SheetsEdit` whose `sheets()` gives the revised sheet containing that face.

- `part.fuse_sheets(other)`, `part.cut_sheets(other)` and `part.intersect_sheets(other)` combine
  flat sheets: every face of both parts' sheets must lie in one plane. They replace the part's
  sheets with one sheet of one face for each separate area, and keep its solids as they are. Sheets
  in more than one plane raise `UnsupportedError`. Each returns a `BooleanEdit`. `sketch.face(part)`
  adds sheets to combine.

- An operation whose result would leave a body open raises `OpenedError`, a `FailedError`: its
  `part` is that result with each open body turned into sheets, and its `sheets` are those sheets.
  The part operated on is unchanged.

- `revision_id()` gives the part version as three hex fields joined by dots: the build, the part and
  the version. Record sources name their part by it. `part_stream()` gives the first two fields,
  which edits keep and a fork or load changes.

- `name()`, `set_name(name)`; `colour()`, `set_colour((r, g, b))` or `(r, g, b, opacity)`, from 0 to
  1, or `None` to clear it; `set_face_colour(face, colour)` colours one face.

- A mark is a curve on a face that bounds nothing, such as a scribed line or a circle to drill on:
  it is in none of the face's loops, so the face's area, mesh and edges do not include it.
  `part.add_mark(face, chain)` and `part.add_mark_sketch(face, sketch)`, with a chain or sketch of
  the part, edit the part: they add the parts of its curves that lie inside `face` as marks and
  return them. The curves must lie on the face's surface; they are split where they cross the face's
  edges or other marks. A chain with no part inside the face raises `InvalidArgumentError`.
  `part.marks()` gives every mark and `face.marks(part)` a face's, in the face's order. A `Mark` is
  a handle like a `Face`'s: it has `stable_id()`, `resolve(part)` (one mark where an edit kept it,
  its pieces where an edit cut it, none where it was removed), `face(part)`, `point_at(part, t)`
  (`t` from 0 to 1), `ends(part)` and `is_closed(part)`, and saves its tracking identity. An edge
  made from a mark has the mark's id in its record's `sources()`.

- Operations carry marks with their faces: a move, `placed_at`, `scaled` or `mirror_by` moves them;
  a Boolean, `split`, `shell`, `thicken` or `sew` keeps them on faces on the same surface, cut to
  what is left of the face; a fillet or chamfer cuts them where it trims their face. A mark on a
  face that is removed or moved off its surface, as by `offset`, is dropped, and so is one that
  becomes part of a new edge. Marks are written to STEP files as curves, not linked to their faces.

- Use the operation result to follow an edit. `changes.removed()` holds handles that resolve to
  nothing. Check `changes.unresolved()` separately. A face can lose its record key and survive. For
  diagnostics, `part.debug_record()` gives a `Record` or `None`. Read `made_keys()` and
  `changed_keys()` on the output revision and `removed_keys()` on the input. Follow `sources()`.
  Each `RecordSource` gives its `entity()`, the source part's `revision_id()` as `part()`, and
  `from_entity()`. Use `made_handles()` and `changed_handles()` for the aligned optional handles.
  `source_handle(operand)` needs the exact input revision. Prefer the operation result for edits. A
  rename or part colour edit replaces the previous record with an empty entity report. A face
  recolour advances the part version and lists the face under its existing id. Face and shell
  handles stay valid. For a Boolean result, `target_bodies()` and `tool_bodies()` list the source
  bodies in operand order. Each row names its result body and the contributing input body.
  `dropped_marks()` lists the faces whose marks the operation dropped, as `RecordSource`s, and
  `dropped_mark_counts()` how many each lost, in the same order.

## Sketches, in their plane (XY unless placed)

A sketch is kept by a part, as its bodies are, as construction geometry: it is in no body, so the
part's volume, mass, mesh, renders, STEP and transfer files leave it out, and it is saved with the
part. `Sketch` and `Chain` are handles, like `Body`; each method takes the part first.

- For a boss or a pocket, draw the outline in the part and extrude it onto the body in one edit:

  ```python
  part = Part.cuboid(40, 30, 10)
  body = part.bodies()[0]
  boss = Sketch.circle(part, 6).move_by(part, Location.translation(0, 0, 5))
  (added,) = boss.extrude_add(part, body, 8).regions()  # added.body(), .start_faces(), .end_faces(), .walls()
  pocket = Sketch.rectangle(part, 10, 6).translate(part, 12, 0).move_by(part, Location.translation(0, 0, 5))
  (cut,) = pocket.extrude_cut(part, added.body(), -4).regions()  # cut.end_faces() is the pocket's floor
  ```

  `extrude_add(part, body, d)` refuses a region that would not touch `body`, and `extrude_cut` one
  that would remove nothing, naming the region (`region 0`, ...) in the `InvalidArgumentError`; the
  part is then unchanged. A cut through the body has no end faces.

- `Sketch.rectangle(part, w, h)`, `rounded_rectangle(part, w, h, r)`, `circle(part, r)`,
  `polygon(part, [(x, y), ...])`, `regular_polygon(part, r, sides)`,
  `slot(part, centre_distance, width)`, `slot_overall(part, length, width)`,
  `trapezoid(part, w, h, left_angle, right_angle)` add a sketch to `part` and return its handle. A
  polygon's repeated corners are left out. `Part.empty()` is a part with nothing in it.

- `Sketch.text(part, "NIST", font="DejaVu Sans", height=12.7)` adds one line of left-to-right Latin
  text. The baseline starts at the XY origin. The positive, finite height sets the capital height in
  millimetres. If the font omits that metric, Golf uses the height of H. The spacing uses character
  advances and simple horizontal kerning pairs. Golf does no complex shaping.

  Give an installed family name or a font file path as a string. For repeatable builds, use the same
  font file on each machine. Golf prefers the regular face of a family and uses the first face of a
  file. A missing family or character raises `NotFoundError`. Golf JS takes the font bytes as a
  `Uint8Array` in `Sketch.text(part, "NIST", fontBytes, 12.7)`.

  To engrave a plate, centre the visible outlines on its top plane and cut into the body.

  ```python
  from golf_py import Align, Part, Plane, Sketch

  part = Part.cuboid(60, 24, 6)
  label = Sketch.text(part, "NIST", font="DejaVu Sans", height=12.7)
  label.align(part, Align.Centre, Align.Centre)
  label.place_on(part, Plane.XY.offset(3))
  engraving = label.extrude_cut(part, part.bodies()[0], -0.8)
  ```

  For raised letters, use `label.extrude_add(part, part.bodies()[0], 0.8)` in place of the cut. For
  separate solids, use `label.extrude(part, 2)`. Each connected region makes one body. The centre of
  O stays open. The dot and stem of i make two bodies.

- `Sketch.from_curves(part, [curve, ...])`: the regions closed loops of `SketchCurve`s bound, on XY.
  Curves join where their ends meet; loops that cross or touch are refused.
  `SketchCurve.line(a, b)`, `arc(centre, start, angle)` (anticlockwise, clockwise where negative),
  `arc_through(a, b, c)`, `circle(centre, r)`, `spline(points, tangents=None)`, all with `(x, y)`
  points. For endpoints and a known centre, use
  `SketchCurve.arc_between(start, end, centre, clockwise)`. Give three distinct points. The two
  radii must agree within rounding. Use `clockwise=False` for an anticlockwise arc.

- Edits change the sketch in place, keep its id (`Sketch(1v1)`) and return its handle, so every
  handle to it sees them; a failed edit leaves it as it was: `translate(part, x, y)`,
  `rotate(part, angle)`, `move_by(part, location)`, `align(part, x, y)`, `place_on(part, Plane.XZ)`,
  `place_at(part, locations)`, and `fuse(part, tool)`, `cut(part, tool)`, `intersect(part, tool)`,
  `fuse_all(part, tools)`, `cut_all(part, tools)`, whose tools are sketches of the same part and
  stay in it. `sketch.copy(part)` adds a copy with an id of its own; `sketch.copy_to(part, other)`
  adds one to another part. `part.sketches()` lists them; `part.remove_sketch(sketch)` removes one.

- `fillet_corners(part, r)` rounds every corner of the outlines and holes; `offset(part, d)` grows
  by `d`, with round corners, or shrinks where `d` is negative;
  `split(part, (x, y), (dx, dy), Keep.Above)` keeps the part left of the line through `(x, y)` along
  `(dx, dy)` (`Keep.Below` the right). Corners beside splines round too; an offset moves a spline as
  a cubic within 1e-6 mm.

- `offset_with(part, d, Corners.Extend)` keeps corners sharp: each corner the outline moves away
  from gets two lines on along the moved sides to where they meet (`Corners.Round` is `offset`).
  `outline(part, width, OutlineSide.Inside, corners)` is the band `width` wide inside the outlines
  and holes, `OutlineSide.Outside` outside them, `OutlineSide.Both` on each side: a wall or a frame
  drawn from its profile. Where the sketch shrunk by `width` leaves nothing, the band inside is the
  whole sketch.

- `plane(part)`, `curves(part)`, `area(part)`, `bounds(part)` (lowest and highest corners in the
  plane).

- The builders add to the same part and leave the sketch in it, so it can be extruded again.
  `extrude(part, distance)` adds a body for each region. The `Extrusion` result has one `changes()`
  for the whole edit. Call `regions()` for an `Extruded` per resulting body, with `.body()`,
  `.start_faces()` (on the sketch's plane), `.end_faces()` (`distance` along its normal, against it
  where negative) and `.walls()`. `extrude_both_ways(part, d)`, `extrude_along(part, direction, d)`
  (the direction may lean from the normal but cannot lie in the plane),
  `revolve(part, axis, angle=360)` and `sweep(part, path, frame=None)` return a `Made` result. Use
  `bodies()` for the new solids and `changes()` for the edit history. Lofts and open sweeps also
  return `Made`. Use `sheets()` for those that create sheets.

- `sweep` turns the sketch to face along the path at its start, then carries it along each piece of
  the path in the frame that piece's kind needs. Along a helix the sketch keeps its angle to the
  helix's axis, so a spring's square wire stays square to the axis and every corner follows a helix.
  Along a tapered helix a Frenet frame carries it, and along a spline a frame that turns as little
  as it can. `frame=FrameMode.Frenet` or `frame=FrameMode.RotationMinimizing` uses that frame along
  every helix and spline instead; `RotationMinimizing` twists a profile along a helix. A Frenet
  sweep along a spline is refused where the spline may straighten, or where the frame may turn the
  sketch round the path faster than along it; the error names the place. Sweep that spline with the
  default frame.

- `sweep_helical(part, axis, pitch, height)` turns the sketch about an axis in its plane while it
  advances `pitch` along the axis each turn, until it has advanced `height`: a thread's ridge or
  groove, an auger's blade, a worm. A negative pitch is left-handed. The plane through the axis cuts
  the solid in the sketch, so draw the form there as the drawing shows it; no helix radius, start or
  frame is needed. The sketch must lie on one side of the axis without touching it, and be shorter
  along the axis than the pitch. `sweep_helical_tapered(part, axis, pitch, height, angle)` also
  moves every point in towards the axis at `angle` degrees to it (out where negative).
  `sweep_helical_open(part, axis, pitch, height)`, on a sketch or a `Chain`, adds the sides alone,
  as sheets.

- `sweep_translated(part, path)` carries the sketch along the path without turning it: each point
  follows the path moved to start there. The path must keep rising along the sketch's normal, or
  keep falling; a helix may turn about an axis that leans from that normal if it still rises at
  every point. `sweep_translated_open(part, path)`, on a sketch or a `Chain`, adds its faces without
  the sketch at the path's ends, as sheets.

- `face(part)` adds one sheet for each region: the flat face it bounds, with its holes.

- `extrude_open(part, distance)`, `revolve_open(part, axis, angle=360)`,
  `sweep_open(part, path, frame=None)` and `part.loft_open(sections, match_curves=False)` add the
  same faces without the caps. Use `sheets()` on the result. A full turn, or a sweep along a closed
  path, gives each region closed sheets.

- `part.loft([sketch, ...], match_curves=False, ruled=False)` adds the solid through sketches of the
  part, matching the outlines at equal shares of their lengths, or with `match_curves=True` curve to
  curve (lines to lines and arcs to arcs; every sketch needs as many curves). Through more than two
  sketches the sides follow a smooth spline; `ruled=True` rules them from each sketch to the next,
  with edges between.

- `Chain.polyline(part, points)` or `Chain.from_curves(part, curves)` adds an open chain of curves,
  which bounds no area; curves that close a loop are refused. It is edited and copied as a sketch is
  (`place_on`, `move_by`, `translate`, `rotate`, `copy`, `copy_to`; `part.chains()`,
  `part.remove_chain(chain)`), and `extrude_open`, `revolve_open` and `sweep_open` sweep it into one
  sheet. The edges a chain's ends sweep stay open, also all the way round, unless the end is on the
  axis of a revolution. `part.loft_open_chains(chains, match_curves=False)` lofts a sheet through
  chains.

- `chain.offset(part, d, Corners.Round)` adds the chain moved `d` to its LEFT, seen from the side
  its plane's normal points to (above XY), or to its right where `d` is negative;
  `chain.offset_both(part, d, corners)` moves it both ways (`d` positive). Each corner the moved
  curves part at gets an arc, or two lines to where they meet for `Corners.Extend`; the chain's ends
  get no caps. The moved curves are cut where they cross, parts nearer the chain than `d` are left
  out. A `ChainOffset` gives the edit's `changes()`, `chains()` for the open chains, which run the
  chain's way, and `.loops()`, a `Sketch` for each part that closes on itself (a pocket behind a
  neck narrower than `2 * d`). Where the offset touches itself without crossing, as across a neck
  exactly `2 * d` wide, it splits there: the part between its two passes through the touch is a
  loop, and the rest stays a chain, or is a loop too if it closes. Where it lies on itself along a
  stretch, as along a slot exactly `2 * d` wide, that stretch bounds nothing and is left out. An
  offset that still crosses itself is an error. Both lists are empty where nothing is left. A path
  for a slot of width `w` along a chain: `chain.offset_both(part, w / 2, Corners.Round).chains()`.

- `trim_offsets(part, curves, chains, d)` keeps the parts of `SketchCurve`s, in the chains' plane's
  coordinates, at least `d` from every curve of the chains, chains of `part`, each curve cut where
  it crosses itself or another.

- `extrude_tapered(part, distance, angle)` leans the sides in by `angle` degrees, out where
  negative; splines taper too, and a loop of one spline gets two side faces, one for each half.
  `extrude_tapered_rounded(part, distance, angle)` fills each corner the sides move apart at with a
  cone whose tip is at the corner, so a rectangle leaning out has round corners at the top; corners
  the sides close in at stay sharp.

- `revolve_about(part, axis, start, angle=360)` turns a profile drawn on XY, x out from the axis and
  y along it, about an `Axis` anywhere, starting towards `start`: a bore's profile, for example.

## Features

`part.features(chord=0.1, angle=15.0, occlusion=True)` analyzes the selected product in the part's
local coordinates. Positive finite chord (mm) and angle (degrees) control mesh preparation. The
returned `Features` records the effective `chord()`, `angle()` and `occlusion_enabled()` settings.
It has `holes()`, `thin_walls()`, `threads()`, `pockets()`, `fillets()`, `chamfers()`, `blends()`,
`occluded()` and `sharp_corners()` lists, `skipped()` descriptions and `preparation_skipped()`
diagnostics. Read `recognition_skipped()` for `FeatureSkipped` rows. Each row and each preparation
diagnostic has an optional `entity()` and an exact `debug_record_key()`. Tool bodies excluded from
the product are outside the search. An empty product yields empty findings.

Check `status()` for the overall search and `occlusion_status()` for region occlusion coverage. The
`FeatureStatus` values are `Complete`, `Partial`, `Disabled` and `Failed`. Require `Complete` for
the relevant check before using an empty result as evidence of absence. For partial occlusion
coverage, `occluded()` warns and returns verified regions. For disabled or failed region occlusion,
`occluded()` raises `FeatureUnavailableError`. A partial or failed search retains available results
and diagnostics. Python emits a filterable `IncompleteFeatureWarning`. JavaScript reports incomplete
coverage with a console warning. Use `part.features(0.1, 15.0, false)` in JavaScript to skip region
occlusion.

Generated STEP targets use `params = { occlusion = false, whitelist = [] }`, so their initial saved
report is empty. For named definitions, recognition with `occlusion=False` skips the visibility
mesh; hole entry and exit checks still run. If a product face lacks ray geometry, all hole checks on
that definition have unknown flags because the missing face might block a ray. If only an individual
ray is inconclusive, only its flag is unknown. Reading an unknown flag raises
`FeatureUnavailableError`. In `golf features` JSON that flag is `null`. Bore measurements remain
available.

A direct `part.features()` enables region occlusion by default. To enable it for selected STEP
definitions, set `params = { occlusion = true, whitelist = ["Bracket"] }` on the model target, using
exact definition names. Omit `whitelist` only if searching every definition is intended. For a
single definition, call `part.features(occlusion=True)` in an analysis. The extra meshing can cost
time and memory on large assemblies. See
[the STEP workflow](workflow.md#use-features-from-a-step-import).

`features.is_current(part)` and the same method on individual feature results check the definition
and recognition revision. This method replaces `belongs_to(part)`. After an edit, the old
measurements describe the earlier revision. Call `part.features()` for current measurements. Use
`face.resolve(part)` to follow earlier faces to the current geometry. The existence of a descendant
face does not establish that the recognized hole or other feature survived. For stage sections and
highlights, run `golf features` on the displayed revision. See
[the Cinema JS API](../../golf-pages/reference/cinema-api.md).

A `Hole` has `faces()` (faces of its part), `axis()` (an `Axis` pointing inward), `entry()` (the
axis origin), `depth()` and `diameter()` in millimetres, `kind()` (`Through`, `BlindFlat`,
`BlindCone` or `Complex`) and ordered `steps()`. Each `HoleStep` has `kind()`, `faces()`, optional
`min_radius()`, `max_radius()` and `depth()` in millimetres, and optional `half_angle()` and
`tip_angle()` in radians. `start()` gives a step's distance from the entry along the axis;
`length()` gives its axial extent, including cone tips and countersinks. A `Hole` also has
`entry_occluded()` and `exit_occluded()`, `thread()`: the cosmetic `Thread` that taps it, or `None`,
and `possible_thread()`: the `PossibleThread` on its faces, with the guesses at its thread, or
`None`. `part.thread(hole, "M6")` threads its narrowest cylinder step. A `ThinWall` has `faces()`
(two faces of its part), `thickness()` in millimetres and `nearest_points()` (the matching two
points).

A `Thread` gives `kind()` (`ThreadKind.Modelled` in the faces, or `ThreadKind.Cosmetic`, a thread
the part records), `axis()`, `major_diameter()`, `minor_diameter()`, `major_faces()`,
`minor_faces()`, `flanks()` and `faces()`, with `side()` (`ThreadSide.External` or `Internal`),
`taper()` (diameter growth per millimetre along the axis), `length()` and `cosmetic()`: the part's
`CosmeticThread` record, or `None` for a modelled thread. A thread golf made with `sweep_helical`
also gives `hand()` (`ThreadHand.Right` or `Left`), `pitch()`, `starts()`, `flank_angle()` in
radians, `pitch_diameter()` and `designation()`, the standard thread it matches, such as `"M6"` or
`"1/2-14 NPT"`, or `None`. An imported thread gives them too where its NURBS flanks are helicoids
within their tolerance; otherwise they are `None`. Its axis starts at the end of the flanks where
the diameters are least. A `Pocket` gives `region()`, `floors()`, `up()` and `faces()`. A `Fillet`
gives `faces()`, `min_radius()`, `max_radius()` in millimetres, `is_convex()`, `is_concave()` and
`is_current(part)`. A `Chamfer` gives `faces()`, `width()` in millimetres and `is_current(part)`. A
`Blend` gives `fillets()`, `chamfers()`, `others()`, `faces()` and `is_current(part)`: `blends()`
covers every fillet chain and chamfer once, with joining corner or fillet-end patches, so callers
can pass `part.remove_faces(blend.faces())` to try removing a connected blend group in one call. A
`Blend` group is a candidate selection rather than a promise that removal succeeds: S-blends with no
step wall and half cylinders are expected refusals, and a group can miss a face that removal needs,
in which case `remove_faces` refuses naming that face. A `SharpCorner` gives `vertices()`, `edges()`
and `faces()`. An occluded `FeatureFaces` result has `faces()`. These geometry accessors now return
typed handles in Python and JavaScript. Code that passed the old string IDs to another API must use
the handle methods or obtain a record ID for the required revision. A pocket's `region()` is a
number local to a report. `FeatureDiagnostic` gives `stage()`, `entity()` and `message()`.
Diagnostic entity IDs refer to the analyzed revision. `stage_failures()` gives `FeatureStageFailure`
entries for failures without a single entity. Each entry gives `stage()` and `message()`.
`FeatureStage` identifies the operation, for example `Product`, `VisibilityMesh` or `Approaches`.

### Saved feature reports

Python's `FeatureReport` holds `Features` entries. Call `report.add(part.features(...))` once per
unique definition. A second entry for the same definition raises `InvalidArgumentError`. Distinct
definitions can have the same shape and name. The report stores measurements, diagnostics and
handles. The assembly owns its geometry through its placements. Adding a detached result keeps it
detached.

`report.for_part(part)` reads the original entry for that definition, including after a matching
Golf worker load. An absent entry raises `NotFoundError`. A completed search with no findings still
has an entry. An edit to the same definition emits `StaleFeatureWarning` at lookup and returns the
historical entry. Name, colour and product edits all count. A placement move leaves the definition
current. To use it on a fork, get the entry from the source first and resolve the individual handles
against the fork.

With ordinary Python pickle, call `report.resolve(part)` to read a detached entry for a matching
restored definition saved at or after capture. It returns an entry bound to the supplied part and
leaves the report detached. An incompatible part raises `WrongPartError`. Several matching entries
raise `AmbiguousError`. `resolve()` uses restore history and stops at explicit forks. Use
`for_part()` for Golf worker loads, with the part and report from the same load.

An extracted component can keep its own `Features` and part. Check `features.is_current(part)`
before treating its measurements as current. That check is independent of coverage. A report entry
covers the definition's product. For a placement with a different body selection, get
`local = occurrence.placed()` and call `local.features(occlusion=False)`. Keep `local` to measure or
resolve those handles.

## Placement

- `Location.translation(x, y, z)`, `rotation(x, y, z)`, `about(axis, angle)`, `grid(...)`,
  `polar(radius, count)`; `a * b` (or `a.mul(b)`) applies `b` within `a`. `location.position()`,
  `matrix()`, `inverse()`, `point(p)` and `vector(v)` (`v` turned, not moved).
- `rotation(x, y, z)` turns by `x` degrees about the x axis, then `y` about the turned y axis, then
  `z` about the turned z axis. `about(axis, angle)` turns anticlockwise, looking against the axis's
  direction (right-handed).
- `Axis.X`, `Axis.Y`, `Axis.Z`, `Axis(origin, direction)`; `axis.origin()`, `direction()`,
  `moved(location)`, `position_of(p)`, `closest_point(p)` and `angle_to(other)` (degrees, 0 when
  parallel either way): `face.axis(part).angle_to(Axis.Z) < 0.01` finds vertical bores. An axis's
  origin can be anywhere along it, so compare two axes by the `closest_point` of the same point, not
  by their origins. A face's `centre(part)` moves when its trim changes (a countersink added to a
  bore), so compare holes by their axes and radii.
- `Plane.XY`, `Plane.XZ`, `Plane.YZ`, `Plane(origin, x_dir, z_dir)`,
  `Plane.from_location(location)`; `plane.origin()`, `x_dir()`, `y_dir()`, `z_dir()`, `location()`,
  `offset(d)`, `moved(location)`, `moved_local(location)` (in the plane's coordinates),
  `to_world(p)` and `to_local(p)`.

## Selecting faces, edges and vertices

A handle belongs to its issuing part. After forking, resolve it explicitly before measuring:

```python
fork = part.fork()
(fork_face,) = face.resolve(fork)  # zero or multiple successors need separate handling
area = fork_face.area(fork)
```

- `part.faces()`, `edges()`, `vertices()` give a `FaceList`, `EdgeList` or `VertexList`, which index
  and slice like lists; `len(selection)` gives how many there are, and `stable_ids()` their tracking
  IDs. (A part's `num_faces()`, `num_edges()` and `num_vertices()` count the whole part.)
- `parallel_to(part, Axis.Z)`, `parallel_to_plane(part, Plane.XY)`,
  `of_kind(part, SurfaceKind.Cylinder)` or `of_kind(part, CurveKind.Circle)`,
  `highest(part, Axis.Z)`, `lowest(part, Axis.Z)`, `sort_along(part, Axis.Z)`,
  `group_along(part, Axis.Z)`, `reversed()`.
- `part.edges().between(part, faces_a, faces_b)` selects edges shared by two distinct faces, one
  from each set. For a chamfer, use
  `rim = part.edges().between(part, boss.end_faces(), boss.walls())`, then `part.chamfer(rim, 1)`.
  The selector expands splits and keeps each matching edge once. For deleted handles, use
  `part.resolve(handles)` first to keep only the surviving faces.
- `filter_by(part, filter)` keeps, and `filter_out(part, filter)` drops, what a filter matches. A
  filter is a `Filter`: `Filter.parallel(axis)`, `Filter.parallel_to_plane(plane)`,
  `Filter.surface(SurfaceKind.Plane)`, `Filter.curve(CurveKind.Line)`; or a function of one shape,
  such as `edges.filter_by(part, lambda e: e.length(part) > 5)`. Edit the part after the filter
  returns.
- `sort_by(part, by)` sorts, lowest first, and `group_by(part, by)` gives groups whose values agree
  to six decimals, by a `SortBy`: `SortBy.LENGTH`, `AREA`, `RADIUS` (those with none left out),
  `DISTANCE` (of the centre from the origin), or `SortBy.axis(axis)`.
- `a + b` (or `a.union(b)`) joins two selections: `a`'s shapes, then `b`'s not already in it.
  `a - b` (or `a.difference(b)`) keeps `a`'s shapes that are not in `b`.
- `highest` and `lowest` keep every shape at the extreme, so an inner edge level with an outer one
  is kept too; narrow it with `filter_by_position(part, axis, min, max)`.
- `part.resolve(handles)` and `selection.resolve(part)` expand splits and discard duplicates and
  deleted entities. Compare current handles on one definition. Keep the original group for later
  edits. See [selection identity and debugging](ids.md).
- A `Face` has `stable_id()`, `kind(part)`, `area(part)`, `centre(part)`, `normal(part)`,
  `normal_at(part, p)`, `plane(part)`, `radius(part)`, `axis(part)`, `colour(part)`, `edges(part)`,
  `vertices(part)`, `bounding_box(part)`, `marks(part)`. An `Edge` has `stable_id()`, `kind(part)`,
  `length(part)`, `point_at(part, t)` and `tangent_at(part, t)` (`t` from 0 to 1), `ends(part)`,
  `centre(part)` (half way along the curve; a circle's centre is `axis(part).origin()`),
  `radius(part)`, `axis(part)`, `faces(part)`, `vertices(part)`, `is_boundary(part)` (one face uses
  it once, as along the edge of a sheet; a seam is not a boundary) and `is_free(part)` (no face uses
  it, as for a wire's edge). `edge.moments(part)` gives a `CurveMoments`: its `length()`, and the
  integrals along it of its point, `first()`, of x², y² and z², `squares()`, and of yz, zx and xy,
  `products()`; so `first()` over `length()` is a wire's centre of mass. They are the centre line's:
  times `pi * r**2` they put all of a rod of radius `r` on its centre line, which leaves out its
  section's own inertia, `pi * r**4 / 4` per unit length about the centre line, and the shift of its
  centroid where the edge bends. `converged()` is false where the integrals did not agree. A
  `Vertex` has `stable_id()`, `point(part)`, `edges(part)`.
- To read a face's shape: `extent_along(part, axis)` gives `[lowest, highest]` of its points along
  an axis, from the axis's origin, so a bore's depth is the difference; `angular_range(part)` how
  far round its axis a round face turns, in degrees (360 for a whole bore, 90 for a quarter-round
  fillet); `curvature(part)` a `Curvature`: `Flat`, `Convex` (a boss), `Concave` (a bore or an
  inside fillet), `Saddle` or `Varies`. `face.is_coaxial(part, other, other_part=None)` says whether
  two round faces share an axis, and `edge.is_coaxial(part, other, other_part=None)` whether two
  circles do, both within the faces' or edges' tolerances.

## Measurements

Use `part.measure([face, edge])` for the properties of selected geometry and the relations between
selections. Pass tracked handles from the supplied definition. A handle that branches into several
entities needs explicit resolution before measuring one. Resolve a handle on a fork before using it
there.

Measure placed geometry through the assembly. The order of `occurrences` defines the input slots.
Each slot resolves to the current definition, placement and body selection.

```python
from golf_py import MeasurementSelection

first, second = list(frame.iter_placed_parts())
report = frame.measure(
    [MeasurementSelection.part(0), MeasurementSelection.part(1)],
    [first.occurrence_ref, second.occurrence_ref],
)
print(report.minimum_distance, report.minimum_distance_points)
```

Use the module-level `measure` for independent parts or world-space datums. Every input names its
part and can supply a location, a portable occurrence reference and selected bodies. The same
definition can appear in several input slots. A bare face, edge or vertex selects slot 0 when there
is one input. For queries with multiple inputs, give each handle an explicit slot with
`MeasurementSelection.face(handle, slot)`, `edge(handle, slot)` or `vertex(handle, slot)`. A bare
handle in a multi-input query raises `InvalidArgumentError`.

```python
from golf_py import Location, MeasurementInput, MeasurementOptions, MeasurementSelection, measure

report = measure(
    [MeasurementSelection.face(bore, 0), MeasurementSelection.part(1)],
    MeasurementOptions(
        inputs=[
            MeasurementInput(bracket),
            MeasurementInput(pin, location=Location.translation(0, 0, 12)),
        ],
    ),
)
for value in report.pairs()[0].measurements():
    print(value.field(), value.value(), value.unit(), value.status())
```

- `MeasurementSelection.face`, `edge` and `vertex` take handles. `edge_point(edge, u, slot)` and
  `face_point(face, uv, slot)` use the curve's or surface's own parameters. `point`, `axis`, `plane`
  and `path` accept datums. A datum without an input slot is in report coordinates.
- With exactly two selections, the default measures one pair. Set `pairs=[(0, 2), (2, 0)]` to name
  pairs by selection index in the order to measure them. Pass `pairs=[]` to measure only individual
  properties.
- `MeasurementSettings` controls accuracy targets, numerical limits and reported values.
  `maximum=True` adds maximum distance. `properties=False` skips individual properties.
  `integrals=False` skips area, volume and centre integrals. Set `trusted_solid=True` on an input
  that is closed, outward and correctly nested to get `Volume`. Other inputs can report an unchecked
  `SignedVolume`.
- `MeasurementReport` gives `items()`, `totals()`, `pairs()` and `diagnostics()`. Its
  `minimum_distance`, `minimum_distance_points` and `angle` properties require exactly one pair and
  an available result. Several pairs raise `AmbiguousError`. A missing result raises
  `NotFoundError`. Read the detailed pair's `measurements()` for status and uncertainty.
- A `MeasurementItem` describes one selection, including its `MeasurementShapeKind` and any
  `endpoints()`. For each `MeasurementPair`, `selections()` gives the two indices in query order.
  Read `search_used()` and `integrations()` on the report to check work done. A
  `MeasurementDiagnostic` identifies the problem by `MeasurementDiagnosticKind`. Check each value's
  `MeasurementStatus` before interpreting its `MeasurementField`.
- Each `Measurement` gives `field()`, `value()`, `unit()`, `estimated_error()`, `status()`,
  `sources()` and `witnesses()`. Values can be unavailable or incomplete. Angles and angular
  tolerances are in degrees. Estimates keep their floating-point precision.
- Each `MeasurementWitness` gives the input slot with `occurrence()` and its portable identity with
  `occurrence_ref()` when supplied. `entity()` returns a tracked face, edge or vertex when known.
  `point()` is in report coordinates and `local()` is in the part's coordinates. The report records
  the geometry as measured. Run the query again after an edit or placement move. Check `derived()`
  and `boundary_by_construction()` for how the witness was obtained. When present, `loop_index()`,
  `coedge()` and `triangle()` locate it within that geometry.

Use `viewer.inspect` for measurements in Cinema and `golf inspect` for the CLI's model lookup.

## Files

Read a STEP assembly with `import_step_file(path).assembly` or `import_step(data).assembly`. For a
model from `golf init model.step`, use `model.assembly` and `model.report`. The low-level STEP
importers read geometry and import diagnostics. Read an STL as a mesh part with
`import_stl_file(path)` or `import_stl(data)`.

For an `Assembly` named `frame`, the tuple `frame.placements` contains its direct children in order.
Each `Placement` holds a part or assembly. Use `frame.remove(index)` to detach one. Use
`frame.reorder(index, new_index)` to move a placement within the tuple. Editing a shared part
updates every placement. Moving one placement changes its local transform. Assign
`placement.target = placement.target.fork()` before editing just that instance. An assembly fork
copies its direct placements and shares their targets.

```python
frame = Assembly("frame")
left = frame.place(bolt, "left")
right = frame.place(bolt, "right", Location.translation(12, 0, 0))
valid = all(part.is_valid() for part in frame.iter_unique_parts())
centres = [(use.path, use.location.point(use.placed().centre())) for use in frame.iter_placed_parts()]
```

`frame.place(part, bodies=[body])` places only the chosen bodies of `part`, in place of its product;
`placement.bodies` reads or changes the choice, and `None` returns to the product. A placement
places what each chosen body became as the part is edited: both pieces after a split, and none after
the body is removed. STEP export writes the chosen bodies as their own product, and saving, loading
and the viewer keep the choice. A body of another part is `WrongPartError`, and choosing bodies for
an assembly placement is `TypeError`.

Each `PlacedPart` gives the part, its composed location, its path and the bodies it places (`None`
for the part's product). `use.placed()` is what the occurrence places, to measure: the part itself
for its product, otherwise a read-only copy with only the placed bodies, which
`part.with_only_bodies(bodies)` also gives. `use.part` is the shared part, and its measurements are
of its whole product. The path is a tuple of indices from the traversed assembly. Reordering
placements changes their paths. You can return both `frame` and `bolt` from a build. Saving and
loading that return preserves their shared reference.

On a returned `StepImport`, `is_complete()` reports whether conversion and the STEP reader kept the
source geometry. If it returns false, read `warnings()` for details. A complete import and an empty
`part.validate()` do not establish that every face meshes. Check `part.mesh(chord, angle).issues()`:
`FaceNotMeshed` names the face that failed, including when its boundary crosses itself.

`import_cad_file(path)` gives a `StepImport` from golf's native reader for Parasolid (`.x_t`,
`.x_b`, `.xmt_txt`, `.xmt_bin`), SolidWorks parts (`.sldprt`) and assemblies (`.sldasm`), Solid Edge
parts (`.par`, `.psm`) and NX parts (`.prt`, recognized by the file header). Assemblies read
component files from their folder. Faces that could not be built and components that could not be
read are left out and named in `warnings()`. Use `import_step_file` for STEP and `import_stl_file`
for STL.

`import_cad_file(path)` also accepts self-contained CADIR v11 files ending in `.cadir.json`. Use
`import_cadir_file(path)` for any filename or `import_cadir(data)` for bytes (up to 256 MiB). All
three return a `StepImport`. Check `warnings()` and `is_complete()` for omissions from the supplied
model. Check for losses during conversion separately. Golf reads no neighbouring files for CADIR.

Reading a STEP file can repair it: a face narrower than the file's tolerance is collapsed to an
edge, or kept at a tighter tolerance where collapsing it would not join its neighbours; an edge
shorter than the tolerance is kept at a tighter tolerance, or left out where it is too short for
that; a gap is covered by a larger tolerance. The `StepImport` gives `warnings()` and counts of what
was read and repaired: `num_faces()`, `faces_skipped()`, `num_edges()`, `recognised()`,
`surfaces_recognised()`, `largest_recognised()`, `tolerances_raised()`, `largest_gap()`,
`tolerances_raised_to_faces()`, `largest_face_gap()`, `tolerances_capped()`,
`largest_stated_tolerance()`, `edges_lowered()`, `slivers_collapsed()`, `widest_sliver()`,
`slivers_kept()`. The run's `warnings` has a line for each file read with warnings, `step_imports`
gives each file's parts, warnings by kind and those counts, and `step_imports.json` in the version's
folder lists every warning with the STEP instance (`#n`) it names. A repaired part can still be
valid: its validation report says.

A part read from a STEP file keeps what the file said about it. `part.source()` gives a
`PartSource`: its `name()` (the product or solid name) and `program()` (the program the file's
header names), and `face.notes(part)` gives each `FaceNote` (`kind()`, `FaceNoteKind.Callout` or
`Name`, and `text()`) for callouts that point at the face and were not read as a thread, and the
face's name. Edits keep the notes of the faces they keep. `part.possible_threads()` reads them.

A STEP file with absurd sizes reads in seconds rather than hours: a length, radius or coordinate
over 10 km is left out with a warning naming its instance, and a solid whose search for a nearest
point on a surface examines more than 100,000 parts of it is left out with a warning. Pass
`max_length=` (in millimetres) or `search_limit=` to `import_step_file` or `import_step` to change
these limits for a file that needs it.

`export_transfer(assembly, chord=0.1, angle=15.)` returns bytes containing exact geometry, meshes,
shared definitions and local placements. Keep an explicit fork when comparing successive edits.

```python
before = part.fork()
saved = Assembly("before")
saved.place(before)
model = export_transfer(saved)
part.move_by(Location.translation(10, 0, 0))
updated = apply_transfer_change(model, transfer_change(before, part))
```

An unedited fork can supply the earlier state of its source stream. For an independent Boolean such
as `after = Part.difference(before, [tool])`, pass its recorded input and result before editing the
result again. A rename or recolour replaces the Boolean record and ends that input/result pair.

`import_transfer(data)` returns a `TransferImport`. Its `assembly` property holds the editable
assembly. Its `warnings()` method lists import warnings and `display()` returns display JSON or
`None`. For an imported placement, `entity_rows(occurrence.path)` returns pairs of the literal file
ID and its tracked handle in the imported definition. Keep all rows when one file ID names more than
one entity. Resolve saved handles against the part you want to use. Pass `preserve_ids=True` to
`export_transfer` to retain exact record keys for diagnostics.

For a `PlacedPart`, `ref = placed.occurrence_ref` gives an `OccurrenceRef`. Its `root` identifies
the assembly and its `path` records each placement along the way. Save the reference alongside a
definition-local handle. Call `assembly.resolve_occurrence(ref)` to recover the part and its current
transform, then resolve the handle on that part and check the placement's selected bodies.
Reordering and moving a placement preserve its reference. A fork keeps inherited references.
Removing a placement makes it unresolvable on that branch. Retargeting keeps the placement reference
and requires resolving the handle on the new part. Assembly transfers preserve occurrence references
regardless of `preserve_ids`.

`export_step(value)` returns STEP bytes. `export_step_file(value, path)` writes them to disk. Both
accept an assembly, a part or a sequence of parts. For a part or sequence of parts,
`step_text(parts)` returns STEP text. Each writes cosmetic threads as notes on plain cylinders,
which `import_step` reads back as threads (`threads=ThreadOutput.Cosmetic`, the default);
`threads=ThreadOutput.Modelled` writes them cut. Use `golf export step` for a saved build.

`record_operations()` starts recording each call that makes a part or sketch or edits a part.
`take_operations()` stops it and gives the calls as JSON: for each, its `owner` class (or "" for a
function), `name`, `args`, the script's `file` and `line`, `millis`, `made` or `error`, and the
parts it took (`inputs`) and made (`output`) as indexes into `recorded_parts()`. A failed edit has
no output. Each call to `recorded_parts()` gives fresh editable forks of the recorded states.

Errors raise `GolfError` with `kind`, `operation` and three aligned lists. For each diagnostic,
`entities` gives the handle or `None` when its history is unknown, `debug_record_keys` gives the
exact record key and `operand_indices` gives the zero-based input index or `None`. Each kind has its
own subclass: `InvalidArgumentError`, `UnsupportedError`, `FailedError`, `WrongPartError`,
`NotFoundError`, `AmbiguousError` (a handle that resolves to more than one entity), `UntrackedError`
(an edit could not say what the entity became), `IoError`, and from `apply_transfer_change`
`WrongBaseError` (the change is from a version the model does not have) and `RefreshRequiredError`
(the change alters the owners of a part the model places body by body); for both, export the full
model again.

Return geometry explicitly, directly or in an assembly. Keep named handles in a separate feature
dataclass, as in `Plate(part, PlateFeatures(top))` in the
[plate example](../SKILL.md#build-and-inspect). Handles store identity alone. Sketches, chains,
extrusion results, offsets, imprints and face, edge and vertex selections can also be saved.

Builder inputs are editable copies. Analysis inputs keep the saved revision and are read-only. Check
`assembly.read_only` or `placement.read_only` before editing a placement. A handle saved with its
own part binds to that part. For a temporary change, fork the part. An assembly fork copies its
immediate placements and shares their targets. Fork and reassign each target along the edited path
before changing it.

To use a face from a [render pick](live-commands.md#pick-from-a-render), call
`part.face_by_id(selection["id"])` on the saved definition. Use `edge_by_id` or `vertex_by_id` for
the other kinds. For a placement, use `placed, handle = assembly.resolve_selection(selection)`. Keep
the full selection for CLI calls. Use the returned handle on the explicit part in Python. Resolve
that handle on a fork to follow an edit.

Using it directly on another load or a fork raises `WrongPartError`. Call `handle.resolve(part)` on
each individual handle, including those inside result objects. An inherited selection saved with a
fork carries no parent geometry. Resolve each handle in the selection, for example
`[face for h in selection for face in h.resolve(fork)]`. Check for zero or multiple matches before
using a single face. Plain Python pickle restores detached handles even when the same pickle
contains the part.

A placement's `bodies` are the bodies it was given, kept through saves. Setting its `target` to a
fork places what they became in the fork. `iter_placed_parts()` gives what they are now, each body
once. An edit given the same part twice where it edits one of them, such as
`sketch.copy_to(part, part)`, raises `InvalidArgumentError`; use `copy(part)` for a copy in the same
part.

`golf_py.compat` keeps build123d's names over golf, to run an existing build123d script with
`from golf_py.compat import *`. It follows the same explicit `fork()` and `fillet_cut` rules. New
scripts use golf's names above.

## Paths, for sweeps

- `Path.line(a, b)`, `polyline(points)`, `arc(centre, axis, start, angle)`, `arc_through(a, b, c)`,
  `helix(pitch, height, radius)`, `helix_placed(radius, pitch, height, location)`,
  `helix_about(axis, start, radius, pitch, height)`, `spline(points, tangents=None)`; `a.then(b)` or
  `a + b` joins any of them end to end. A negative pitch makes a left-handed helix. `start()`,
  `end()`, `start_direction()`.
- `helix_tapered(pitch, height, start_radius, end_radius)`,
  `helix_tapered_placed(start_radius, end_radius, pitch, height, location)` and
  `helix_tapered_about(axis, start, start_radius, end_radius, pitch, height)` are the helices above
  with a radius that changes linearly with the angle, from the start to the end. A tapered helix
  reports `CurveKind.Helix`, as a helix does.
- `Path.spline_from(builder)` with a `PathSplineBuilder()`, set by `point(p)`, `points(ps)`,
  `point_at(p, parameter)`, `degree(n)`, `spacing(Spacing.Uniform)` (or `ChordLength`,
  `Centripetal`), `knots(Knots.AtParameters)` (or `Averaged`), and `start(c)` / `end(c)` with
  `EndCondition.FREE`, `ESTIMATED` or `derivative(v)`; `parameters()` gives each point's.

Show visual results on the renderer stage. For differences, publish a revision analysis and use its
slider.

## Images

`render(parts, *, views=None, size=(800, 600), sheet=None, highlight=(), faint=(), hidden=(), opaque=(), frame=None, frame_box=None, show_hidden_edges=False, section=None, section_ghost=False, show_features=(), renderer=None, path=None)`
returns an `Image`. Pass one part, a list of parts, or a dictionary of named parts. Use
`highlight=[face, edge]` with handles from the parts being drawn. To highlight a whole part, pass
its name to `render`. With a session, supply handles in `run.show(part, highlight=[face])`.

`Image.png` is a PNG byte string. `Image.views` lists the view labels. `Image.renderer`,
`Image.warnings` gives information about the render. `Image.resolved_render` gives the effective
render options, including the numeric section plane. `image.save(path)` writes the PNG.
`_repr_png_()` is the notebook representation.

`views=["top", "front"]` selects named views. Several views tile into one PNG by default.
`sheet=True` with no views draws top, front, right and iso. With no views and the default sheet
setting, it draws one iso view. `sheet=False` accepts one view only. If a section has no `views`,
golf draws views towards the plane and at an angle. `path` also writes the PNG.

Images from `render` are drawn on the CPU by `Renderer.cpu()`; `Image.renderer` is
`{"name": "golf_render"}`. `Renderer.unavailable()` draws none. `default_renderer()` takes `cpu` or
`none` from `GOLF_RENDERER`, then `GOLF_LIVE_RENDERER`, else `cpu`. Use
`set_default_renderer(renderer)` to replace it, or pass `renderer=` for one call. The `golf render`
command draws with Cinema JS instead (see [live commands](live-commands.md)).

`render(parts, section=...)` accepts a plane or four numbers `[nx, ny, nz, d]`. Each plane keeps
material where `n·p ≥ d`. `section_ghost=True` draws the excluded material faintly.

For low-level rendering, `rendered = run.render(request, renderer)` returns a `Rendered` result. Its
`views()` method gives a `RenderedView` for each view. Use `label()` and `png()` on each view. Use
`rendered.sheet_png()` to tile those views into one PNG.

## Assembly comparison

Use [the assembly recipe](../../golf-review/reference/compare.md#assembly-identity-and-movement) for
independent assembly builds. A modifier that retains handles can follow them directly.

`before.compare_parts(after, assignments=None, *, automatic=True, frame=None, anchor=None, anchor_local=None, before_import=None, after_import=None, options=None)`
returns `PartMatches`. Pass the two `Assembly` values and each STEP import's `evidence()`. Bare
assemblies describe only the supplied geometry. A definition uses the placement's selected bodies or
the part's product. Placements that share it reuse the fit. By default world coordinates agree. Pass
either an after-world to before-world `Location` or an anchor pair of occurrence references. For a
non-unique anchor fit supply `anchor_local` from after-local to before-local coordinates.

Use `PartAssignments()` to reserve known pairs before search. `match_parts(old, new, local=...)`
covers definitions. `match_placements(old_ref, new_ref, local=...)` covers only those uses. Omit
`local` to fit the pair. Supply it to skip the fit. Use `split_parts(old, news)`,
`merge_parts(olds, new)`, `added_part(new)` or `removed_part(old)` for known relationships. For
repeated groups confirm the exact uses with `split_placement(old_ref, new_refs)` or
`merge_placements(old_refs, new_ref)`. Their optional `transform` replaces the comparison frame for
that group. A group hypothesis alone never authorises a material difference.

- Check `matches.complete`, `matches.issues`, `matches.work` and `matches.unmatched()`.
  `matches.parts()` gives definition relationships. `matches.placements()` gives occurrence groups
  with `before`, `after`, `statuses`, `translation` in mm and `angle` in radians. Respect
  `orientation_uncertain` on symmetric parts.
- For a placement match, `pair.compare_entities(before, after)` gives member comparisons with
  handles on the input parts. `pair.diff(before, after)` returns a material difference. Both
  `pair.diff` and `matches.report` accept `method="auto"`, `"exact"` or `"mesh"`, plus `chord` in mm
  and `angle` in degrees as keyword arguments. These control the material comparison. Movement
  thresholds use radians. A failed detail leaves the overview available. `delta.removed`,
  `delta.common` and `delta.added` are body selections on `delta.part`. A pair uses before-local
  coordinates. A group uses before-world coordinates and counts overlapping material on either side
  once. Check `delta.method`, `deviation`, `fallback`, `ignored`, `unmaterialised` and `balance`
  alongside the volumes in mm³.
- A saved match holds evidence without geometry. Pass both original assemblies for details.
  Recompute after editing a part, changing a selection or moving a placement. Pure reordering
  preserves occurrence references. In an analysis, return
  `matches.report(before, after, details="changed")` for two saved display roots; this prepares
  details for every matched part whose shape changed. Pass a list of placements for focused detail,
  or omit details for the overview alone. If the analysis arguments have other names, specify
  `inputs=("old", "new")`. Old assembly reports are refused; rerun `golf analyse NAME`.

### Reading comparison results

- `ImportEvidence` keeps import warnings, completeness and skipped faces. Its `repairs` count
  identifies warnings for validated repairs that kept all geometry. Set
  `PartMatchOptions(position_tolerance=..., angle_tolerance=..., max_fits=...)` to change the
  movement thresholds (mm and radians) or limit the number of pose fits. Read `matches.frame.source`
  on the `ComparisonFrame` to see whether a transform came from an anchor, an explicit frame or
  identity.
- Each `PartMatch` describes one relationship. Check `shape` for a pair, split or merge, `geometry`
  for sparse evidence of change, and `reasons` for limits or competing candidates. An
  `underconstrained` fit leaves some motion unknown. Matching edges and vertices cannot prove
  identical material.
- A `PlacementMatch` gives the chosen local fit and `movement`, a `Location` in before-world
  coordinates after removing the common frame. For example, `pair.movement.position()` gives its
  displacement vector when movement is present; `pair.translation` (mm) and `pair.angle` (radians)
  are the scalar magnitudes. Check `assigned` for a manual choice and `confirmed` before requesting
  group detail. For a split or merge, `group_transform` can override the frame. `member_fits()`
  gives the resulting local fit for each member pair. Use `added_placement(ref)` or
  `removed_placement(ref)` to reserve a single use.
- `matches.hypotheses()` returns each proposed `GroupHypothesis` with its members and reasons. Check
  each `Unmatched` record's kind and `reason` before claiming an addition or removal. A result's
  `row` indexes its own list within this comparison only.
- On a `MaterialDiff`, `delta.totals()` gives region volumes just as `d.totals()` does for a `Diff`;
  `delta.volumes` contains the before and after union volumes. Each `MaterialRegion` gives its
  `role`, optional body, packing error and count of `unattributed` faces. Inspect
  `region.unattributed_reasons` if a source could not be identified. The solid remains visible. For
  each `MaterialFace`, follow its sources to the original face. On a `SourceFace`,
  `source.occurrence_ref` identifies the exact use on `source.side`. Resolve it on that assembly and
  use `source.face` on the resulting part. `source.member` indexes the references on that side of
  the group. See [worked examples](../../golf-review/reference/compare.md#select-and-show-a-change).

## Entity correspondence

For an original and its modifier, follow saved handles with `resolve(part)`. For
[independent revisions](../../golf-review/reference/compare.md#match-independent-step-parts),
`before.compare_entities(after, transform=None, tolerance=Tolerance.DEFAULT, all_owners=False, include_freeform=False)`
returns `EntityMatches`. The default scope is the product of each part. Set `all_owners=True` to
include construction geometry and retained tools.

- Automatic alignment chooses the best supported rigid transform. `matches.transform()` maps points
  **from after into before**. Both parts keep their placements. Supply `transform=Location.IDENTITY`
  for a known shared frame, or a specific `Location` to skip fitting.
- Automatic fitting uses vertices and analytic geometry. If a part has few straight or circular
  edges and the fit fails or looks wrong, retry with `include_freeform=True`. This slower search
  includes freeform curves and surfaces. Both modes compare all geometry in scope after fitting.
- Check `matches.ambiguous()` for ties or unconstrained motion. An ambiguous fit emits a warning and
  uses one pose. An `AlignmentError` means Golf could not establish a pose.
- The default distance tolerance starts at `1e-6` mm and accounts for coordinate rounding. A
  positive finite distance in mm overrides it. Local geometry tolerances still apply.
- `matches.forward_faces(face)`, `forward_edges(edge)` and `forward_vertices(vertex)` map before to
  after. Use `reverse_faces`, `reverse_edges` and `reverse_vertices` for the other direction. Pass a
  handle, a list or a selection. Each call returns a deduplicated `FaceList`, `EdgeList` or
  `VertexList`. A split can give several results. A confirmed absence gives none.
- Faces must share a surface, normal direction and area inside both trims. Edges must share a curve
  and a length in common, in either direction. Vertices match by position.
- `unmatched_before()` and `unmatched_after()` return `UnmatchedEntities`. Use `faces()`, `edges()`
  and `vertices()` for confirmed absences. A changed feature can still have a match.
- Check `complete()` and `issues()`. Each `MatchIssue` has `code()`, `message()`, `side()` and
  affected selections. An `IncompleteMatchError` means uncertainty could change the requested
  answer. Other lookups can still succeed.
- Results describe the comparison at the time it ran. Resolve returned handles on the edited part to
  follow their descendants. Run a fresh comparison to check overlap after edits. For later
  measurements, return the parts explicitly alongside the matches. Golf binds each side to its
  matching definition in the saved model. With plain Python pickle, save the input handles alongside
  the matches. Both load detached. Look up the saved handle on its own side, then use
  `face.resolve(after)` on each result before measuring it.

## Differences

- `a.diff(b)` or `diff(a, b)` gives a `Diff`: `removed()` (in `a`, not `b`), `added()` (in `b`, not
  `a`) and `common()` (in both), each a list of `DiffRegion`s, largest first, with `points()`,
  `triangles()` (a closed mesh), `volume()`, `centre()`, `bounding_box()`, `depth()` and `part()`.
  `totals()` gives a `DiffTotals`. With `totals = d.totals()`, `totals.added()`, `totals.removed()`,
  `totals.common()` and `totals.net()` give added, removed, common and added minus removed volume.
  `is_same()` is true where nothing is removed, added or `ignored()`; `summary()` (also `str(d)`)
  lists it all.

- It tries `cut` and `intersect` first and checks their results and volumes. Where they fail it uses
  Booleans of the parts' meshes, which work where the parts share most of their faces. `method()`
  says which (`"exact"` or `"mesh"`), and `fallback()` why the exact ones were not used.

- The mesh Booleans are accurate to about `deviation()`, how far the meshes may be from the faces. A
  change thinner than about twice that can be missing. A region no deeper than `deviation()`, a
  region of no volume, and a removed and an added region that fill the same space are left out, and
  `ignored()` counts these regions. Use `view = region.part_with_sources()` once to get a
  `MaterializedRegion`. Each `RegionFace` in `view.sources()` gives a `face()` on `view.part()` and
  the contributing face handles on each operand in `sources(0)` and `sources(1)`. A fresh
  materialisation has its own history. An exact region has no source rows. A surface shared by both
  parts is one region face. If face matching fails, every source face remains separate and
  `d.face_matching_fallback()` gives the reason.

- `method="exact"` or `"mesh"` forces one; `chord` and `angle` set the meshes. `chord` defaults to a
  thousandth of the larger part's box diagonal, from 0.001 to 0.25.

Return volume totals from an analysis that takes both saved models.

```python
def analyse(before, after):
    totals = before["bracket"].diff(after["bracket"]).totals()
    return {"added": totals.added(), "removed": totals.removed(), "common": totals.common()}
```

Totals support the explanation. They do not replace the revision report and its slider.

## Overlaps

- `a.overlap(b)` gives a `Clash`, what two parts enclose together, such as a clash in an assembly:
  `regions()` (each a `DiffRegion`, largest first), `volume()`, `method()` (`"exact"` or `"mesh"`),
  `fallback()` and `uncertainty()`. It takes the exact intersection where it passes the kernel's
  checks, and otherwise intersects the parts' meshes, at `chord`, by default 3e-5 of the larger
  part's box diagonal, from 0.001 to 0.05. A mesh region's `sources()` gives the face of either part
  each of its faces lies on. Parts whose faces only lie on each other enclose nothing: no regions
  and a volume of 0.

- A recorded thread's cylinder is plain: a shaft's at the major diameter, a hole's at the minor. A
  bolt in its tapped hole is not a clash. `thread_fits()` lists each `ThreadFit` in place of
  regions: `threads()` (the first part's `CosmeticThread` and the second's), `regions()` and
  `volume()`. Threads fit where one is on a shaft and one in a hole, of one form, size, pitch,
  starts and hand (classes may differ), on one axis within 1e-7 mm over the length both run. What
  the cylinders enclose past either thread's ends stays a clash region. An M6 rod in an M8 hole,
  M6x0.75 in M6, a left-hand rod in a right-hand hole, or a rod off the axis clashes. For the mesh
  method a region is a thread fit only where all of it is within that length. `show(clash, name)`
  shows only the clash's regions, as `name[0]` and so on; the run's reply lists the clash under
  `clashes` with `thread_fits`, each its `threads` (stable IDs in operand order) and `volume`.

- `uncertainty()` is how far the volume may be from what the faces enclose: none for the exact
  method; for the mesh method, each triangle's area times its face's mesh deviation, none for flat
  faces and faces of triangles. A finer `chord` lowers it on curved faces. `contacts` estimates an
  overlap whose intersection fails the same way.

## Engineering simulations

These classes are Python-only and bundled in `golf_py`. Public lengths use millimetres, angles use
degrees, mass uses kilograms, and time uses seconds. Rapier remains internal.

```python
robot = Simulation()
robot.add_part("base", Part.cuboid(5, 5, 5), SimulationBody.fixed())
robot.add_part("arm", Part.cuboid(80, 5, 5), SimulationBody.dynamic(0.2), Location.translation(50, 0, 0))
robot.add_joint("shoulder", "base", "arm", SimulationJoint.revolute(Axis.Z, -90, 90))
robot.drive_joint("shoulder", 60, SimulationMotor(10))
motion = robot.run_for(2)
motion.check_joint_position("shoulder", 60, 0.1)
motion.check_no_collisions()
```

`SimulationSettings(timestep_seconds=1/240, gravity_mm_s2=(0, 0, 0))` sets the timestep and gravity.
`with_meshing(chord_mm, angle_degrees)` and `with_contact_error(contact_error_mm)` return modified
settings. Pass these to `Simulation(settings=None)`. Gravity defaults to zero.

`SimulationBody.fixed()` creates a fixture. `SimulationBody.dynamic(mass_kg)` creates a moving body.
`SimulationJoint.revolute(axis, minimum_degrees, maximum_degrees)` defines a hinge.
`SimulationJoint.prismatic(axis, minimum_mm, maximum_mm)` defines a slider. Axes use world
coordinates at joint creation. The initial relative placement defines zero. Limits must include
zero; hinge limits stay strictly inside -180 to 180 degrees.

`SimulationMotor(max_effort, response_hz=5, damping_ratio=1)` sets the motor's effort and response.
Effort uses N m for hinges and N for sliders.
`SimulationInsertion(part, displacement_mm, clearance_mm=0)` defines a straight assembly move.

| Simulation method                                                        | Result                                                                                   |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| `add_part(name, part, body, location=None, collision_shape="automatic")` | Adds a CAD snapshot at the supplied location; `None` uses identity.                      |
| `part(name)`                                                             | Returns an independent source CAD snapshot.                                              |
| `add_joint(name, parent, child, joint)`                                  | Connects two named parts.                                                                |
| `drive_joint(name, target, motor)`                                       | Commands a joint position within its limits.                                             |
| `allow_contact(first, second)`                                           | Exempts a pair from collision reports; physical contact remains active.                  |
| `frame()`                                                                | Returns the current `MotionFrame`.                                                       |
| `run_for(seconds)`                                                       | Advances physics and returns a `MotionReport`.                                           |
| `check_assembly(steps)`                                                  | Returns an `AssemblyReport` without changing the simulation.                             |
| `motion_recording(report)`                                               | Returns CinemaJS recording JSON with CAD geometry, poses, joints, and collision markers. |
| `assembly_recording(report, seconds_per_step=1)`                         | Returns recording JSON with insertion endpoints and obstruction markers.                 |

Automatic physics shapes use surface meshes for fixtures and convex decomposition for dynamic parts.
`collision_shape` also accepts `"convex_decomposition"` or `"convex_hull"`. These approximations can
fill holes or gaps. Assembly checks always use the CAD surface meshes and detect initial
containment. Assembly checks sweep straight translations with clearance; they do not simulate
insertion forces, friction, rotation, joint constraints, or automatic path planning.

| Report type           | Methods                                                                                                                                     |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `MotionReport`        | `append(next)`, `frames()`, `collisions()`, `check_no_collisions()`, `check_joint_position(name, target, tolerance)`                        |
| `AssemblyReport`      | `completed_steps()`, `obstruction()`, `frames()`, `check_clear()`                                                                           |
| `MotionFrame`         | `time_seconds()`, `parts()`, `joints()`                                                                                                     |
| `AssemblyFrame`       | `step()`, `path_fraction()`, `parts()`                                                                                                      |
| `PartPose`            | `name()`, `location()`                                                                                                                      |
| `JointPosition`       | `name()`, `kind()`, `position()`, `target()`, `max_effort()`, `response_hz()`, `damping_ratio()`, `motor_effort()`, `anchor_mm()`, `axis()` |
| `SimulationCollision` | `time_seconds()`, `first()`, `second()`                                                                                                     |
| `AssemblyObstruction` | `step()`, `part()`, `obstacle()`, `path_fraction()`                                                                                         |

`motion.frames()` includes the initial frame and each completed integration step. `frame.parts()`
returns named `PartPose` values for motion and assembly frames. `frame.joints()` returns
`JointPosition` values; `kind()` is `"revolute"` or `"prismatic"`. `assembly.obstruction()` returns
`None` for a clear procedure. Steps use zero-based indices. The assertion methods raise existing
golf errors with the failed part or joint and measured result. Motion collision reports include
recorded overlaps and solver contacts; they do not certify every intermediate rotational pose.

For a `MotionReport` value, `append(next)` adds a consecutive segment without duplicate boundary
samples. Nonempty segments must meet at the same time. The method changes the receiving report and
leaves `next` unchanged.

For a `JointPosition` value, `motor_effort()` gives signed motor force in N for sliders or torque in
N m for hinges. Positive effort acts on the child along the positive joint axis. It samples the
final solver substep and returns `None` before the first step or without a motor. It does not report
constraint reactions. `anchor_mm()` and `axis()` give the joint's world-space anchor and unit
direction. `target()`, `max_effort()`, `response_hz()`, and `damping_ratio()` describe the motor
command in that frame. They return `None` without a motor. Targets use mm for sliders and degrees
for hinges.

CinemaJS `loadSimulation(viewer, JSON.parse(recording))` loads exported recordings. Its playback
provides `play(speed=1)`, `pause()`, `seek(seconds)`, and `dispose()`. It interpolates positions and
quaternion rotations for display without adding collision checks. Assembly timing describes
presentation timing, not physical movement.

## System models

`SystemModel.compile(spec_json)` checks a `golf_simulation::system` model spec, given as JSON, and
compiles it. `metadata_json()` gives the hierarchy, variables, units, parameters, connections,
owners and digests as JSON. `model_digest()` is the digest of the spec without its parameter values,
and `parameter_digest()` is the digest of the parameter values.

`SystemRun(model)` runs a compiled model. A call runs to its end without releasing the interpreter,
so advance in bounded chunks where the host must stay responsive. `advance(seconds)` and
`advance_steps(steps)` return the progress as JSON; `time()` gives seconds. `values(ids)` gives
variables in their declared units. `set_input(id, value)` holds until set again.
`set_parameter(id, value)` returns `"live"`, or `"reinitialized"` when the change reset the run.
`reset()` returns to time 0 and keeps the current parameters and inputs. `checkpoint()` gives the
state as JSON, including recordings, events, monitors and the optional initial operating point.
`restore(checkpoint)` restores that snapshot and discards any later observations. Checkpoints from
an older schema, with inconsistent recording history, or whose parameter digest is not that of their
parameter values are not accepted.

Read results with `monitors_json()`, `recording_json()`, `events_json()`, `energy_json()`,
`diagnostics_json()` and `status_json()`; `parameter_digest()` gives the run's parameter digest.
`operating_point(spec_json)` solves for an operating point without changing the run, and
`apply_operating_point(point_json, initial=False)` puts the result into the run; with `initial`,
`reset()` puts it in again.

`export_json(spec_json)` gives the run so far as a system recording file (JSON, format
`golf-system-recording`, version 2): the metadata, the recording, the monitors, the energy, and the
spec's `parts`, `bodies` and `views`. The recording has `interval`, `timestep` and `end_time` (the
run's time at export) in s; each series is a list of `segments`
`{start, min, max, last, min_step, max_step}`, value k for interval `start + k`, with the extremum
at `(start + k)·interval + step·timestep`. Series are for display; record a variable at full rate
for exact values. In `golf_py.system`,
`Run.export(path=None, parts=(), bodies=(), views=None, precision=None, compact=True)` builds the
spec and returns the JSON text; with `path` it also writes the file, replacing it whole. `precision`
rounds recorded values to that many significant figures. A part is `(name, transfer)`,
`{"name", "transfer"}` with the transfer file as bytes or base64 text, or `{"name", "transfer_url"}`
with a URL relative to the file. A body is `Body(part, motions, parent=None)`: the motions apply in
order after the placement of the parent, which must be an earlier body.
`Motion.translate(variable, axis, offset=0)` needs a variable in m and
`Motion.rotate(variable, axis, origin_mm=(0, 0, 0), offset=0)` one in rad; the file converts them to
mm and rad. Each variable that a motion or scope reads must be recorded by `System.record`, as a
series or at full rate. `System.record(vars, interval, full_rate, windows=())` records the full-rate
variables only inside the `(start, end)` windows when they are given, and records a variable named
twice once.

Version 2 compresses numeric columns without changing recorded values. CinemaJS reads versions 1 and
2\. For an older viewer, set `compact=False` in Python or `compact: false` in the export spec.
Playback follows elapsed wall time, independent of sample count. Delayed refreshes skip intermediate
states. Plots retain the recorded samples and extrema. The viewer loads the complete recording
before playback.

`views` has `scopes`, `measures`, `traces` and `exaggeration`; each entry is an object or a
dictionary of its arguments. `Scope(title, variables=(), series=(), unit=None, limits=())` plots
`variables`, or `series` of `ScopeSeries(variable, label=None, style=None, colour=None)` with style
`"solid"` or `"dashed"` and any CSS colour text, such as `light-dark(#000, #fff)` or `var(--x)`.
`limits` are `Limit(value, label=None)` or numbers, in the scope's unit; without `unit`, the
variables must share one unit. A measure is a dictionary of `label`, `monitor`, `limit` and `sense`
(`"max"` or `"min"`). `Trace(part, point_mm, label=None)` draws the path of a point fixed in a
body's part. `Exaggeration(label, motions, factor, about=0.0)` names `(part, motion index)` pairs
whose values the page may scale, up to `factor`: at factor k a motion shows
`about + (value - about)·k`, then applies its offset and scale. `about` is in each motion's variable
unit, such as a spring's rest position; the offset only places the part. The metadata's `groups`
list the mechanical nodes that ideal transformers join, and those that each lock joins. A monitor
without a unit reports in the unit of the variable it reads when its expression is that variable,
its negation or its absolute value.

In `golf_py.system`, an event action takes `after` and `name`. `after` is seconds, or a quantity or
expression of time that is evaluated when the event fires, so a parameter changed during the run
changes later delays. A negative delay fails the run. The value of a delayed assignment is evaluated
when that action fires, not when the event queues it. A delayed action is logged when it fires under
`<event>.<name>`, or under the event's id without a name. Its record's `scheduled_by` names the
event, and the queued entry's `queued_as` gives that id.

Components with arguments for these cases:

- `Dissipator(parent, name, a, b=None, value=..., ra=None, rb=None)` is a force or torque whose
  power is booked as dissipation. `value` is an expression, or a function of the relative velocity w
  = ra·v_a − rb·v_b.
- `Rope(..., preload=None)` gives F = max(0, k·d + c·ḋ + preload).
- `Transmission(..., base=node)` acts on ratio·pos_in − (pos_out − pos_base), with +F on the output
  and −F on the base, for a drive whose housing moves. It needs `stiffness`.
- `Brake(..., delay, release_delay, damping=None)`: the delays are seconds, quantities (live
  parameters) or expressions. `damping` is the friction brake's presliding damping.
- `Friction(..., reaction=False)` acts on `a` only, at the slip velocity relative to `b`. The
  network counts the work of the reaction that `b` does not carry as external work. In
  `element(..., terms=[(node, ratio, False)])` the same applies to any force element.

## Compare STEP bytes

Python-only
`golf_py.compare_assemblies_json(old: bytes, new: bytes, corrections: str | None = None, options: str | None = None) -> str`
returns the complete `golf_matching` report as JSON from the original STEP bytes. Corrections and
options are JSON objects encoded as strings; corrections replace the complete set for that request.
This byte API has no project path checks. For file comparisons and their limits, read
[comparison guidance](../../golf-review/reference/compare.md).
