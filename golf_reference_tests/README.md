# golf_reference_tests

Tests of `golf`'s records, queries and geometry, written against the public `golf` crate as code
outside the kernel uses it.

## Contract

The tests use `golf` and the standard library only. Every test reads a `Part`. They check that:

- attaching a query checks the part, the key and the record;
- a record's own queries need no part;
- what is kept on records (domains, face meshes, edge parameter plans) is shared by copies, stays
  with the part when a copy of a record is updated, and is dropped by `release` without changing
  other copies or versioned keys; a face's domain is made again from an updated copy's inputs;
- an edge between planes is convex by the line between its vertices, and an edge at its middle by
  its tangent; smooth and sharp tell parallel normals that point the same way from those that point
  either way; and these need the edge to have two faces;
- outward normals keep the face's sense, and a failed projection and a point with no normal are
  different errors;
- a face with no colour of its own takes the part's colour;
- two parts with the same face key keep their own values for it, a failure in one and a success in
  the other, read in either order;
- a part's records copied into the tests' own form and into a new part give the same areas, colours
  and curve points, and hold none of the values kept on the originals.
