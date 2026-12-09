# golf_visibility contract

## The mesh

- `MeshedBody::new(part, tolerance)` meshes each owner of the part with `golf_core::mesh::mesh` and
  joins the meshes with `join_owners`. A chord that is not positive and finite is
  `VisibilityError::Chord`, and a part the mesher cannot read or plan is `VisibilityError::Mesh`.
  `MeshedBody::from_mesh` takes a `PartMesh` made elsewhere, with the tolerance it was made for,
  whose chord must also be positive and finite; it is not checked against the part, and each
  triangle is taken for the face whose key it carries. `tolerance`, `triangles` and `failed` give
  the tolerance, each triangle's face and corners, and the faces left without triangles.
- `deviation` is how far the mesh may stray from the part: the bound the joined mesh gives (none
  where any owner's has none), or the chord where it gives none or one that is not finite. `margin`
  is twice the deviation, and a billionth of the diagonal of the mesh's box. Every comparison below
  allows for the margin, so that a face's own neighbours, whose triangles stray from the part by up
  to the deviation where they meet it, do not hide it.
- A face the mesher leaves without triangles is in `skipped` with the mesher's error, and hides
  nothing.

## The view

- `visibility(direction)` looks back along `direction` from far away. A direction that is zero or
  not finite is `VisibilityError::Direction`.
- `View` is the direction, made unit, and two axes `x` and `y` of the plane square to it:
  `direction` is `x × y`, and `x` is the world axis least along the direction moved into the plane.
  `project` gives a point's coordinates on those axes, and `depth` how far it is along the
  direction, towards the viewer; of two points over one point of the plane, the one of greater depth
  hides the other.

## Triangles

- Each triangle's outward side is the side of the face's outward normals at its corners. A triangle
  is edge-on where it projects no wider than the margin (twice its projected area over its longest
  projected side) and the mean of the face's unit normals at its corners has a component along the
  direction of at most 1e-4 either way, as a wall or a bore seen along it is. Otherwise it faces the
  viewer where its outward side does, and faces away elsewhere.
- A triangle facing the viewer is hidden where another triangle facing the viewer, of any face, the
  same one included, lies over it and in front of it by more than the margin, the two compared as
  planes over the view plane. What is left of it is kept as convex pieces, leaving out pieces
  narrower than a billionth of the diagonal of the mesh's box, and a triangle whose overlap with a
  piece is narrower than that neither cuts it nor is among the faces that hide it. Where more than
  256 pieces are left, the share of it left is that of the middles of a grid of 256 equal triangles
  over it, and the faces that hide it are those of the triangles over a middle that is not seen.
- An edge-on triangle is seen at the middles of a grid of equal triangles over it, at most 16 rows
  and about a 256th of the diagonal of the mesh's box apart. A point is seen where the point of the
  view plane the margin beside it, along the mean of the face's normals at the triangle's corners
  projected, has no triangle facing the viewer over it in front of the point by more than the
  margin. Triangles facing away hide nothing, as on a closed part the material in front of a point
  is always bounded by a triangle facing the viewer; a sheet seen from its back hides nothing.

## Faces

- `Facing` is `Toward` where every triangle of the face faces the viewer, `Away` where every one
  faces away, `Across` where every one is edge-on or the face has none, and `Partly` otherwise.
  Triangles with no area are left out.
- `projected_area` is the projected area of the face's triangles facing the viewer, and
  `visible_area` the part of it not hidden. `edge_on_area` is the area of its edge-on triangles, and
  `edge_on_seen` the part of it seen.
- `visible_share` is the visible area as a share of the projected area, or for a face that projects
  to no area, the edge-on area seen as a share of the edge-on area; `None` where both are zero.
- `blocked_by` is the faces of the triangles that hide some of it, in key order, the face itself
  among them where one of its triangles hides another.
