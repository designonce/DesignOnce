# golf_bvh contract

- A stored box always holds the box it was made from, however far it is from the origin. Boxes may
  be infinite, or empty with `min` above `max`.
- `Aabb::intersection` gives the box of the points both boxes hold, and `None` exactly where
  `overlaps` is false.
- `visit_within`, `overlapping` and `pairs` report every item whose stored box meets the query, so
  every item whose own box does, and no item whose stored box does not.
- `find` gives an item whose box `accept` accepts and that passes the test, and tests no item after
  it; `None` where no such item passes.
- `nearest` gives the item whose stored box is nearest the point; `nearest_by` the nearest by the
  caller's distance, given that it is never less than the distance to the item's stored box. A NaN
  distance counts as infinite. Neither gives an item whose stored box is empty.
