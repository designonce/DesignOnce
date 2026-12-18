# golf_facets contract

- `FacetBody::new` takes points and triangles, each anticlockwise about its outward side, and
  refuses a point that is not finite and an index past the points; `with_groups` gives each triangle
  a face id.
- `open_edges` lists the edges not used once each way by two triangles; a body with none is closed.
- `volume`, `area` and `centre` are summed over the triangles, the volume and centre by the
  divergence theorem about the middle of the box of the body's points, so that a body far from the
  origin loses no digits. The volume and centre of an open body are errors, and a body that encloses
  no more volume than the sum's rounding, such as an empty body or a sheet of two sides, has no
  centre. `volume_rounding` gives that rounding.
- `closest` gives the body's point nearest a point, through a box tree over the triangles, made when
  first needed; `distance` between two bodies is between their nearest triangles, zero where they
  touch or cross, and infinite where either has none. `nearest` gives the two nearest triangles and
  their nearest points, one point where they cross, and `None` where either body has no triangles;
  `near` lists each pair of triangles, one of each body, within a distance, in order of the first
  body's triangle and then the second's.
- `winding` counts, through the box tree, where a ray from the point crosses a closed body, out as
  one and in as minus one, trying other rays where one meets a triangle at an edge or along its
  plane; for an open body it is the generalised winding number. The winding about a point that is
  not finite is NaN. `contains` is the winding above one half.
- `outward` turns over each shell of a closed body that faces the wrong way for the number of other
  shells it lies inside, as `issues` finds them, so that the body winds once about the points it
  encloses.
- `read_stl` reads binary and text STL, sharing equal points, with -0 read as 0, and refuses a text
  loop that does not have three vertices; `read_obj` reads points and faces, splitting polygons by
  `ear_clip` in their own plane, counting negative indices back from the last point, and giving each
  name a `g` or `o` gives its own face id. `ear_clip` leaves out a corner equal to the one before
  it, splits a polygon of no area as a fan, and one whose area is within rounding of zero as a fan
  where no triangle of the fan turns against the polygon's normal or no corner can be cut, and gives
  no triangles for a polygon of fewer than three distinct corners, which `read_obj` skips. Both
  readers turn the body `outward`, and refuse text with no vertices.
- `boolean(a, b, op)` fuses, cuts or shares two closed bodies with `boolmesh`, refusing an open one,
  one inside out, with a volume below zero by more than the sum's rounding, and one of more than one
  shell with a shell facing the wrong way for its nesting, as `issues` finds them, naming the
  operand. It also refuses an operand with an edge that more than two triangles share when points at
  the same place count as one, which `boolmesh` cannot take. `checked_boolean` also refuses a body
  with any of its `issues`. An empty body is closed and encloses nothing, so it can be an operand,
  and an empty cut or common is an empty body. A result that is open, has a volume that is not
  positive, or is an empty fuse of bodies that are not, is an error, as is a panic in `boolmesh`,
  which is caught, though the panic hook still reports it (except on wasm, where a panic aborts).
  Each result triangle has its source from `boolmesh` itself: the input triangle it was made from,
  whether the result turns it over, and whether its corners lie on that triangle's plane within 1e-9
  of the bodies' size, which a triangle `boolmesh` merged across a curved surface may not.
  `untraced` counts the triangles with none.
- `issues` reports proper crossings from the mesh alone: an edge passes strictly through the other
  triangle, with its endpoints on opposite sides farther than `coordinate_rounding_depth(body)` from
  that triangle's plane. Both triangles must extend beyond that bound on both sides of the other's
  plane; meeting only along a side is a touch. The bound is
  `64 * f64::EPSILON * max(1 mm, largest absolute body coordinate)`, not a chord or a geometric
  tolerance. Endpoint contact, coplanar overlap and passage no deeper than that bound are touches,
  not crossing issues. Shared corners alone are excluded; pairs sharing two point indices are not
  compared. Contact and distance queries use the same intersection decision, without rounding a
  positive gap down to zero.
- Where no triangles properly cross and the body is closed, `issues` reports each shell, triangles
  joined through shared edges, facing the wrong way for its nesting: out inside an even number of
  shells, in inside an odd number. A shell enclosing no more than the sum's rounding faces neither
  way. Issues are found once and kept with the body.
- Repeated Booleans of the same bodies give the same result.
- `solids` gives the triangles of each solid of a closed body, in the order of their first
  triangles: a shell that faces out, or encloses no more than rounding, with each shell facing in
  whose smallest outer shell around it is that one. A shell facing in with no outer shell around it
  is a solid of its own. `keep_triangles` gives a body of some triangles alone, with the points they
  use and their face ids.
- `convex_hull` gives the convex hull of points as a closed body of the points on it, each triangle
  anticlockwise from outside, with no point above any triangle's plane: which side of a triangle a
  point is on is decided exactly. Points on the hull's surface between its corners are left out, and
  its flat sides are split into triangles in no set way. It refuses a point that is not finite, and
  points in one plane, fewer than four distinct points among them, as `Flat`.
