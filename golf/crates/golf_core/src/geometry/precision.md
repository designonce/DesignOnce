# Precision

What the records hold about how far apart things that should coincide were found to be, and what
reads it. The values are in `geometry::precision`.

## Tolerance and precision

A record's **tolerance** is how far its geometry may be from where it is meant to be, as a whole:
one number for a vertex, an edge or a face, raised by whoever finds its geometry further off.

**Precision** is what was measured, between two named things. An edge can lie exactly on one of its
faces and a measurable distance off the other; its tolerance has to cover both, and its precision
says which is which. Precision is measured, never set. Nothing makes a tolerance at least what was
measured; a reader that uses both takes the smaller.

## The values

| Value                               | Between                                                                                         | Kept on                                                   |
| ----------------------------------- | ----------------------------------------------------------------------------------------------- | --------------------------------------------------------- |
| `EdgePrecision::curve_to_vertex`    | the edge's curve, at each end of its range, and the vertex there                                | `Edge`, through `Edge::precision`                         |
| `CoedgePrecision::curve_to_surface` | the edge's curve over its range, and the surface of the face that uses it                       | the face's `FacePrepared`, through `FaceQuery::precision` |
| `CoedgePrecision::pcurve_to_curve`  | the coedge's pcurve, raised onto the face's surface, and the edge's curve at the same parameter | as `curve_to_surface`; `None` where there is no pcurve    |

Each is a distance in millimetres, never negative. `curve_to_vertex` is the distance between two
points. The coedge values are found at samples, so they are estimates. A curve that lies on the
face's surface by construction is zero from it. A coedge value is `None` where any of its samples
has no nearest point on the surface or is not finite; `CoedgePrecision::measured` then says it was
tried.

- Where the face's domain fitted the coedge's pcurve and the edge's range is the whole interval the
  fit sampled, `curve_to_surface` is the largest distance the fit found between the curve and the
  surface at its own samples, each nearest point found to the precision of the fit's target.
- Otherwise `curve_to_surface` is the largest distance at 33 evenly spaced parameters over the
  edge's range, both ends included, each nearest point found to `1e-9 mm`
  (`precision::measure_coedge`).
- `pcurve_to_curve` is the largest distance at the same 33 parameters, between the pcurve the domain
  fitted or was given and the edge's curve. It describes the pcurve before closing the domain moves
  it onto its covertices, splits it at period cuts or leaves out a seam.
- Where both come from `measure_coedge`'s samples, `pcurve_to_curve` is at least `curve_to_surface`,
  since a pcurve lies on the surface. A fit's gap and the 33 samples are different samples, so the
  two are not made consistent.

## Where they are measured

- `Edge::new` measures `curve_to_vertex` from the curve and the vertices it is given, so every edge
  a part installs, moved or not, has it measured again.
- A face's coedge values are made with its domain (`FacePrepared::of`), one row for each of the
  record's loops and one value for each coedge, both uses of a seam included. They are made even
  where the domain fails: a coedge whose pcurve was not fitted is measured.
- The `part` module makes them when it installs a face, and keeps them with the face's domain: where
  the face is unchanged, or moved rigidly with its boundary, or replaced with the same domain
  inputs. Otherwise they are made again, as for a new, mirrored or split face. A face on a mesh has
  none measured.

So every coedge of a face that is not on a mesh has its values, whatever made it.

## The rule for values kept by key

Everything here depends only on a record and the records below it: an edge's curve and vertices; a
face's surface, its coedges' pcurves and their edges. So anything kept under a record's key may read
these values. A value that depends on records above or beside one, such as how far an edge is from
every face that uses it, is not kept here.

## What reads them

The Boolean. A face's tolerance in a Boolean (`golf_ops`, `boolean::tolerances::Owns`) is its own
where that is a maximum. Otherwise it is the larger of its own tolerance and each edge's share,
where an edge's share is the edge's tolerance, or its `curve_to_surface` on this face where that is
less. An edge on this face and off its other face then gives this face no more than it is off this
one. Where tracing the meeting of a pair of faces to that tolerance fails, or leaves a piece that is
neither complete nor where the faces touch, the pair is traced again to the tolerance the faces'
edges' tolerances alone give; the first trace stands where the second fails.

A coedge value that is `None` is taken to be what the edge's tolerance allows.
