/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! One decision per pair of original edges. The parameters on the second edge
//! stay paired with those on the first, including across reversed overlaps.

use super::*;

#[derive(Default)]
pub(super) struct Events {
    pub(super) pairs: HashMap<[OperandEdge; 2], Pair>,
}

#[derive(Default)]
pub(super) struct Pair {
    pub(super) strict: Vec<Meet<Point3>>,
    pub(super) crossings: Vec<[f64; 2]>,
    pub(super) reach: f64,
    overlap: Vec<Meet<Point3>>,
    transverse: Vec<[f64; 2]>,
}

/// Two curves may enter a common tolerance band from opposite sides
/// without sharing a span. Measure the normal displacement in 3D so
/// reversing either curve or turning the common plane has no effect.
pub(super) fn transverse(
    a: SpaceCurveRef<'_>,
    b: SpaceCurveRef<'_>,
    ra: (f64, f64),
    rb: (f64, f64),
    base: f64,
) -> Option<Meet<Point3>> {
    let offset = |t, u| {
        let delta = b.point(Umm(u)) - a.point(Umm(t));
        let along = a.tangent(Umm(t)).normalize_or_zero();
        delta - along * along.dot(delta)
    };
    let start = offset(ra.0, rb.0);
    let end = offset(ra.1, rb.1);
    if start.dot(end) >= 0. || start.length().min(end.length()) <= base {
        return None;
    }
    let across = (end - start).normalize_or_zero();
    let (mut lo, mut hi) = (ra.0, ra.1);
    let within = rb.0.min(rb.1)..=rb.0.max(rb.1);
    let mut candidate = None;
    for _ in 0..f64::MANTISSA_DIGITS {
        let t = lo + (hi - lo) * 0.5;
        if t == lo || t == hi {
            break;
        }
        let point = a.point(Umm(t));
        let seed = rb.0 + (rb.1 - rb.0) * ((t - ra.0) / (ra.1 - ra.0));
        let u = in_range(
            b.project(&point, Some(Umm(seed))).ok()?.0,
            (*within.start(), *within.end()),
            b.period(),
        );
        if !within.contains(&u) {
            return None;
        }
        let distance = (point - b.point(Umm(u))).length();
        if distance <= base {
            let normal = a
                .tangent(Umm(t))
                .normalize_or_zero()
                .cross(b.tangent(Umm(u)).normalize_or_zero());
            // Below square-root roundoff, a squared turn is at the
            // precision of a unit tangent.
            let minimum_sine = f64::EPSILON.sqrt();
            if normal.length() > minimum_sine {
                candidate = Some(Meet::Point {
                    a: t,
                    b: u,
                    point,
                    distance,
                    touching: false,
                });
            }
        }
        if offset(t, u).dot(across) < 0. {
            lo = t;
        } else {
            hi = t;
        }
    }
    candidate
}

impl Pair {
    pub(super) fn solve(
        tolerances: Tolerances,
        own: [Own; 2],
        mut query: impl FnMut(f64) -> Vec<Meet<Point3>>,
    ) -> Self {
        let [a, b] = own.map(|o| tolerances.reach(o));
        let cap = own[0].most.min(own[1].most).max(tolerances.base());
        let strict_reach = tolerances.merge().min(cap);
        let overlap_reach = a.min(b).min(cap);
        let reach = (a + b).min(cap);
        let strict = query(strict_reach);
        let overlap = if strict_reach == overlap_reach {
            strict.clone()
        } else {
            query(overlap_reach)
        };
        let wide = if reach == overlap_reach {
            &overlap
        } else if reach == strict_reach {
            &strict
        } else {
            &query(reach)
        };
        let crossings = wide
            .iter()
            .filter_map(|m| match *m {
                Meet::Point {
                    a,
                    b,
                    touching: false,
                    ..
                } => Some([a, b]),
                _ => None,
            })
            .collect();
        Self {
            strict,
            crossings,
            reach,
            overlap,
            transverse: Vec::new(),
        }
    }

    pub(super) fn along(&self, reversed: bool, curve: SpaceCurveRef<'_>) -> Vec<Meet<Point3>> {
        self.overlap
            .iter()
            .map(|&m| match m {
                _ if !reversed => m,
                Meet::Point {
                    a,
                    b,
                    distance,
                    touching,
                    ..
                } => Meet::Point {
                    a: b,
                    b: a,
                    point: curve.point(Umm(b)),
                    distance,
                    touching,
                },
                Meet::Overlap { a, b } if b.1 < b.0 => Meet::Overlap {
                    a: (b.1, b.0),
                    b: (a.1, a.0),
                },
                Meet::Overlap { a, b } => Meet::Overlap { a: b, b: a },
            })
            .collect()
    }
}

impl Builder<'_> {
    pub(in crate::boolean) fn discover_pair(
        &self,
        a: OperandEdge,
        b: OperandEdge,
        solve: impl FnMut(f64) -> Vec<Meet<Point3>>,
    ) {
        debug_assert!(a < b);
        let own = [a, b].map(|e| self.found.owns.edge(e.0, e.1));
        self.events
            .borrow_mut()
            .pairs
            .entry([a, b])
            .or_insert_with(|| {
                let mut pair = Pair::solve(self.tolerances, own, solve);
                let [Ok(x), Ok(y)] = [a, b].map(|e| self.operands[e.0].edge_record(e.1)) else {
                    return pair;
                };
                let shared = own
                    .map(|o| self.tolerances.reach(o))
                    .into_iter()
                    .fold(f64::INFINITY, f64::min);
                for meetings in [&mut pair.strict, &mut pair.overlap] {
                    for m in meetings.iter_mut() {
                        // A strict point can be hidden by the loose rim's boundary
                        // test too. Check the common extent on both sides of the root.
                        if let Meet::Point {
                            a: t,
                            b: u,
                            touching: false,
                            ..
                        } = *m
                        {
                            let da = x.curve_local().tangent(Umm(t)).normalize_or_zero();
                            let db = y.curve_local().tangent(Umm(u)).normalize_or_zero();
                            let sine = da.cross(db).length();
                            if sine > 0. && sine < BESIDE_TURN {
                                let lengths = |r: &golf_core::part::Edge, t: f64| {
                                    let at = r.curve_local().point(Umm(t));
                                    [r.range().0, r.range().1]
                                        .map(|v| (at - r.curve_local().point(v)).length())
                                };
                                let [a, b] = lengths(x, t);
                                let mut other = lengths(y, u);
                                if da.dot(db) < 0. {
                                    other.reverse();
                                }
                                let ends = [a.min(other[0]) * sine, b.min(other[1]) * sine];
                                if ends[0].min(ends[1]) > self.tolerances.base()
                                    && ends[0].max(ends[1]) > shared
                                {
                                    pair.transverse.push([t, u]);
                                }
                            }
                        }
                        if let Meet::Overlap { a: ra, b: rb } = *m
                            && (x.curve_local().point(Umm(ra.0)) - y.curve_local().point(Umm(rb.0)))
                                .length()
                                .max(
                                    (x.curve_local().point(Umm(ra.1))
                                        - y.curve_local().point(Umm(rb.1)))
                                    .length(),
                                )
                                > shared
                            && let Some(root) = transverse(
                                x.curve_local(),
                                y.curve_local(),
                                ra,
                                rb,
                                self.tolerances.base(),
                            )
                        {
                            if let Meet::Point { a, b, .. } = root {
                                pair.transverse.push([a, b]);
                            }
                            *m = root;
                        }
                    }
                }
                pair
            });
    }

    pub(super) fn strip_crossings(&self, a: OperandEdge, b: OperandEdge) -> Vec<[f64; 2]> {
        let key = if a < b { [a, b] } else { [b, a] };
        let mut result = Vec::new();
        let events = self.events.borrow();
        if let Some(pair) = events.pairs.get(&key) {
            for &[t, u] in &pair.transverse {
                let hit = if a < b { [t, u] } else { [u, t] };
                if !result.iter().any(|old: &[f64; 2]| {
                    [a, b].into_iter().enumerate().all(|(i, e)| {
                        old[i] == hit[i]
                            || self
                                .stop(e, old[i])
                                .zip(self.stop(e, hit[i]))
                                .is_some_and(|(x, y)| x.0 == y.0)
                    })
                }) {
                    result.push(hit);
                }
            }
        }
        result
    }

    pub(in crate::boolean) fn overlaps(
        &self,
        a: OperandEdge,
        b: OperandEdge,
        curve: SpaceCurveRef<'_>,
    ) -> Option<Vec<Meet<Point3>>> {
        let key = if a < b { [a, b] } else { [b, a] };
        self.events
            .borrow()
            .pairs
            .get(&key)
            .map(|pair| pair.along(a > b, curve))
    }

    pub(super) fn breaks(
        &self,
        edge: OperandEdge,
        other: OperandEdge,
        stops: &mut Vec<f64>,
        crossed: &mut Vec<(f64, OperandEdge, f64, f64)>,
    ) {
        let i = usize::from(edge > other);
        let key = if i == 0 { [edge, other] } else { [other, edge] };
        // A carried section or a standalone sheet operation can request a pair
        // outside the original face candidates.
        if !self.events.borrow().pairs.contains_key(&key) {
            let [Ok(a), Ok(b)] = key.map(|e| self.operands[e.0].edge_record(e.1)) else {
                return;
            };
            let range = |e: &golf_core::part::Edge| (e.range().0.0, e.range().1.0);
            self.discover_pair(key[0], key[1], |reach| {
                intersections(
                    &a.curve_local(),
                    range(a),
                    &b.curve_local(),
                    range(b),
                    reach,
                )
            });
        }
        let events = self.events.borrow();
        let pair = &events.pairs[&key];
        for m in &pair.strict {
            if i == 0 {
                stops.extend(m.on_a())
            } else {
                stops.extend(m.on_b())
            }
        }
        crossed.extend(
            pair.crossings
                .iter()
                .map(|p| (p[i], other, p[1 - i], pair.reach)),
        );
    }
}

// A candidate can be used by either face of its edge. Inserting a point here
// does not split the edge. In particular a grazing tool leaves it reusable.
impl Builder<'_> {
    pub(super) fn index_events(&mut self) {
        let mut keys = self
            .events
            .get_mut()
            .pairs
            .keys()
            .copied()
            .collect::<Vec<_>>();
        keys.sort();
        // Original vertices take priority, then strict meetings, then isolated
        // wider witnesses. Both orders use one point, never a second projection.
        // An event on a third edge can link two reserved stops. Resolve
        // the equivalence classes before any of them can be activated.
        let mut parents = Vec::new();
        let mut budgets = Vec::new();
        fn root(parents: &[usize], mut i: usize) -> usize {
            while parents[i] != i {
                i = parents[i];
            }
            i
        }
        for wide in [false, true] {
            for &key in &keys {
                let pair = &self.events.get_mut().pairs[&key];
                let budget = if wide {
                    pair.reach
                } else {
                    pair.reach.min(self.tolerances.merge())
                };
                let meetings = if wide {
                    pair.crossings.clone()
                } else {
                    pair.strict
                        .iter()
                        .flat_map(|m| m.on_a().zip(m.on_b()).map(|(a, b)| [a, b]))
                        .collect()
                };
                for ts in meetings {
                    let id = key
                        .iter()
                        .zip(ts)
                        .find_map(|(&e, t)| self.stop(e, t).map(|(_, id)| id))
                        .unwrap_or_else(|| {
                            let id = self.active.len();
                            self.active.push(None);
                            parents.push(id);
                            id
                        });
                    for (e, t) in key.into_iter().zip(ts) {
                        budgets.push((e, id, budget));
                        if let Some((_, j)) = self.stop(e, t) {
                            let (a, b) = (root(&parents, id), root(&parents, j));
                            parents[a.max(b)] = a.min(b);
                        } else {
                            self.stops.entry(e).or_default().push((t, id));
                        }
                    }
                }
            }
        }
        for (_, i) in self.stops.values_mut().flatten() {
            *i = root(&parents, *i);
        }
        for (e, i, budget) in budgets {
            let limit = self.budgets.entry((e, root(&parents, i))).or_insert(budget);
            *limit = limit.min(budget);
        }
        let mut keys = self.crossings.keys().copied().collect::<Vec<_>>();
        keys.sort();
        for (e, f) in keys {
            for m in self.crossings[&(e, f)]
                .iter()
                .filter_map(CurveSurfaceMeeting::as_point)
            {
                if self.stop(e, m.t).is_none() {
                    let id = self.active.len();
                    self.active.push(None);
                    self.stops.entry(e).or_default().push((m.t, id));
                }
            }
        }
        for list in self.stops.values_mut() {
            list.sort_by(|x, y| x.0.total_cmp(&y.0));
        }
    }

    pub(super) fn active(&self, e: OperandEdge, t: f64) -> Option<usize> {
        let slot = self.stop(e, t)?.1;
        let id = self.active[slot]?;
        let limit = self
            .budgets
            .get(&(e, slot))
            .copied()
            .unwrap_or(self.tolerances.base());
        let p = self.operands[e.0]
            .edge_record(e.1)
            .ok()?
            .curve_local()
            .point(Umm(t));
        ((self.found.points.points[id] - p).length() <= limit).then_some(id)
    }

    // Dormant hits must not change a vertex's spread or attract a trace.
    pub(super) fn activate(&mut self, e: OperandEdge, t: f64, id: usize) -> f64 {
        let Some((native, slot)) = self.stop(e, t) else {
            return t;
        };
        let known = *self.active[slot].get_or_insert(id);
        if self.found.points.root(known) != self.found.points.root(id) {
            return t;
        }
        // A traced end can be a more accurate representative than the
        // curve-pair root on a grazing contact. Keep the parameter of that
        // point (notably at a periodic seam) when it is closer in space.
        let Ok(record) = self.operands[e.0].edge_record(e.1) else {
            return t;
        };
        let distance = |u| {
            (record.curve_local().point(Umm(u)) - self.found.points.points[id]).length_squared()
        };
        if distance(t) < distance(native) {
            t
        } else {
            native
        }
    }

    fn stop(&self, e: OperandEdge, t: f64) -> Option<(f64, usize)> {
        let stops = self.stops.get(&e)?;
        let range = self.operands[e.0].edge_record(e.1).ok()?.range();
        let near = Tolerances::same_parameter(range.1.0 - range.0.0);
        stops.iter().copied().find(|(s, _)| (s - t).abs() <= near)
    }
}

impl Builder<'_> {
    /// A split on one use of a shared curve is a split on every use. Each
    /// event visits each destination interval at most once. Project the
    /// representative, never the previous projection, to avoid drift.
    pub(super) fn propagate(&mut self) -> Result<(), OpError> {
        let mut work = self
            .found
            .splits
            .iter()
            .flat_map(|(&e, list)| list.iter().map(move |&(t, id)| (e, t, id)))
            .collect::<Vec<_>>();
        let mut seen = HashSet::new();
        while let Some((e, t, id)) = work.pop() {
            let Some(m) = self.found.mapping.edge(e.0, e.1) else {
                continue;
            };
            let candidates = m.along.clone();
            for span in candidates {
                let other = OperandEdge(1 - e.0, span.edge());
                let Ok(rec) = self.operands[other.0].edge_record(other.1) else {
                    continue;
                };
                let (a, b) = match span {
                    EdgeAlong::Whole { .. } => (rec.range().0.0, rec.range().1.0),
                    EdgeAlong::Part { own, other, .. } => {
                        let near = Tolerances::same_parameter(own.1 - own.0);
                        // Only interior splits need transferring. A span
                        // boundary already carries both native parameters.
                        if t <= own.0 + near || t >= own.1 - near {
                            continue;
                        }
                        other
                    }
                };
                let root = self.found.points.root(id);
                if !seen.insert((root, other, a.to_bits(), b.to_bits())) {
                    continue;
                }
                let p = self.found.points.points[root];
                let fail =
                    || OpError::Invalid("a split on a common edge cannot reach the other interval");
                let u = rec.curve_local().project(&p, None).map_err(|_| fail())?.0;
                let u = in_range(u, (a, b), rec.curve_local().period()).clamp(a, b);
                let reach =
                    [e, other].map(|x| self.tolerances.reach(self.found.owns.edge(x.0, x.1)));
                let cap = [e, other]
                    .map(|x| self.found.owns.edge(x.0, x.1).most)
                    .into_iter()
                    .fold(f64::INFINITY, f64::min)
                    .max(self.tolerances.base());
                let bound = reach[0]
                    .max(reach[1])
                    .max(self.found.points.joined_tolerance(root))
                    .min(cap)
                    + golf_spaces::rounding::of(golf_spaces::rounding::size_of([p]));
                if (rec.curve_local().point(Umm(u)) - p).length() > bound {
                    return Err(fail());
                }
                if let Some(i) = self.found.point_at(self.operands, other, u) {
                    if (p - self.found.points.points[i]).length() <= bound {
                        self.found.points.join(root, i);
                    }
                    if self.found.points.root(i) != self.found.points.root(root) {
                        return Err(fail());
                    }
                    continue;
                }
                // The loose copy cannot absorb a stop resolved on the tighter copy.
                let limit = reach[0].min(reach[1]).min(cap);
                self.split_with_limit(other, u, root, limit);
                let same = |i: usize| self.found.points.root(i) == self.found.points.root(root);
                if !self
                    .found
                    .point_at(self.operands, other, u)
                    .is_some_and(same)
                {
                    // split_with_limit can resolve to a receiving endpoint.
                    // Only an actual alias inside both reaches is a valid transfer.
                    if rec.ends().iter().any(|&v| {
                        self.found.vertices.get(&(other.0, v)).is_some_and(|&i| {
                            same(i) && (self.found.points.points[i] - p).length() <= limit
                        })
                    }) {
                        continue;
                    }
                    return Err(fail());
                }
                work.push((other, u, root));
            }
        }
        Ok(())
    }

    pub(super) fn reconcile(&self) {
        let mut limits = HashMap::new();
        for (&e, stops) in &self.found.splits {
            if self
                .found
                .mapping
                .edge(e.0, e.1)
                .is_none_or(|m| m.along.is_empty())
            {
                continue;
            }
            let reach = self.tolerances.reach(self.found.owns.edge(e.0, e.1));
            for &(_, id) in stops {
                let limit = limits.entry(self.found.points.root(id)).or_insert(reach);
                *limit = limit.min(reach);
            }
        }
        for (&e, list) in &self.found.splits {
            let Ok(record) = self.operands[e.0].edge_record(e.1) else {
                continue;
            };
            for (&end, t) in record
                .ends()
                .iter()
                .zip([record.range().0, record.range().1])
            {
                let Some(&v) = self.found.vertices.get(&(e.0, end)) else {
                    continue;
                };
                let Some(&(_, id)) = list
                    .iter()
                    .min_by(|a, b| (a.0 - t.0).abs().total_cmp(&(b.0 - t.0).abs()))
                else {
                    continue;
                };
                let pts = &self.found.points;
                if pts.root(v) == pts.root(id) {
                    continue;
                }
                let cap = self
                    .found
                    .owns
                    .edge(e.0, e.1)
                    .most
                    .min(self.found.owns.vertex(e.0, end).most)
                    .max(self.tolerances.base());
                if (pts.points[v] - pts.points[id]).length()
                    <= cap.min(limits.get(&pts.root(id)).copied().unwrap_or(cap))
                    && pts.near(v, id, record.tolerance())
                {
                    pts.join(v, id);
                }
            }
        }
        let pts = &self.found.points;
        let mut tips = BTreeMap::new();
        for section in &self.found.sections {
            if section.closed {
                continue;
            }
            for (face, _, pcurve) in &section.cuts {
                for (id, t) in section
                    .ends
                    .into_iter()
                    .zip([section.range.0, section.range.1])
                {
                    let opposite = if id == section.ends[0] {
                        section.ends[1]
                    } else {
                        section.ends[0]
                    };
                    tips.entry((*face, pts.root(id)))
                        .or_insert((0, pcurve, t, &section.curve, opposite))
                        .0 += 1;
                }
            }
        }
        for ((face, id), (count, pcurve, t, curve, opposite)) in tips {
            if count != 1 {
                continue;
            }
            let SectionCurve::Edge(e) = *curve else {
                continue;
            };
            let reach = self.edge_face_reach(e, face);
            if reach <= self.tolerances.merge() {
                continue;
            }
            let Some(g) = self.geometry(face) else {
                continue;
            };
            let at = g.surface.point(pcurve.point(Umm(t)));
            let boundary = self.edges_of(face);
            let other = boundary
                .into_iter()
                .flat_map(|edge| {
                    let vertices = self.operands[face.0]
                        .edge_record(edge.1)
                        .into_iter()
                        .flat_map(|r| r.ends())
                        .filter_map(|v| self.found.vertices.get(&(face.0, v)).copied());
                    vertices.chain(
                        self.found
                            .splits
                            .get(&edge)
                            .into_iter()
                            .flatten()
                            .map(|&(_, id)| id),
                    )
                })
                .filter(|&i| pts.root(i) != pts.root(opposite))
                .map(|i| (i, (pts.points[i] - at).length()))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((v, d)) = other
                && pts.root(v) != pts.root(id)
                && d <= reach
                && (pts.points[id] - at).length() <= reach
            {
                if pts.compatible(v, id) {
                    pts.join(v, id);
                } else if self.found.mapping.edge(e.0, e.1).is_some_and(|m| {
                    m.on_faces.contains(&face.1)
                        && m.on_faces.iter().any(|&second| {
                            second != face.1
                                && self.operands[face.0].face_record(second).is_ok_and(|r| {
                                    r.loops().iter().flatten().any(|c| {
                                        self.operands[face.0].edge_record(c.edge_key()).is_ok_and(
                                            |edge| {
                                                edge.ends().iter().any(|&key| {
                                                    self.found.vertices.get(&(face.0, key))
                                                        == Some(&v)
                                                })
                                            },
                                        )
                                    })
                                })
                        })
                }) && (pts.points[v] - pts.points[id]).length()
                    <= pts.most[id].min(pts.most[v]).max(self.tolerances.base())
                    && self.operands[e.0].edge_record(e.1).is_ok_and(|r| {
                        r.ends().iter().any(|&w| {
                            self.found
                                .vertices
                                .get(&(e.0, w))
                                .is_some_and(|&i| pts.root(i) == id)
                        })
                    })
                {
                    // Construction at the junction of two destination faces:
                    // the original edge lies on both, and its projected end
                    // reaches the corner. Neither a loose edge by itself nor a
                    // point in its interior can supply this evidence.
                    pts.combine(pts.root(v).max(pts.root(id)), pts.root(v).min(pts.root(id)));
                }
            }
        }
    }

    /// One edge can arrive as a known interval and again as a subsection
    /// of a trace. Use the final edge stops as the common partition.
    pub(super) fn partition(&mut self) {
        let pts = &self.found.points;
        for (&e, stops) in &mut self.found.splits {
            if let Ok(rec) = self.operands[e.0].edge_record(e.1) {
                let ends = rec
                    .ends()
                    .map(|v| self.found.vertices.get(&(e.0, v)).map(|&i| pts.root(i)));
                stops.retain(|&(_, i)| !ends.contains(&Some(pts.root(i))));
                stops.dedup_by(|x, y| pts.root(x.1) == pts.root(y.1));
            }
        }
        let mut seen = HashMap::new();
        let mut sections = Vec::new();
        for section in std::mem::take(&mut self.found.sections) {
            let SectionCurve::Edge(edge) = section.curve else {
                sections.push(section);
                continue;
            };
            let (a, b) = section.range;
            let tol = Tolerances::same_parameter(b - a);
            let cuts = self
                .found
                .splits
                .get(&edge)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&(t, _)| a + tol < t && t < b - tol);
            for piece in section.parts(cuts) {
                let [start, end] = piece.ends.map(|i| pts.root(i));
                if !piece.closed && start == end {
                    continue;
                }
                let ranges = seen
                    .entry((piece.cuts[0].0, edge, start, end))
                    .or_insert_with(Vec::<(f64, f64)>::new);
                if !ranges.iter().any(|&(lo, hi)| {
                    (lo - piece.range.0).abs() <= tol && (hi - piece.range.1).abs() <= tol
                }) {
                    ranges.push(piece.range);
                    sections.push(piece);
                }
            }
        }
        self.found.sections = sections;
    }
}

/// Late points on a new, interior loop are ordinary section vertices. A
/// missing point on an original edge instead means discovery was incomplete.
/// Retry without leaf pruning, using exactly the original edge/face budget.
/// A trace end can nominate a root but cannot supply its position.
#[derive(Clone, Copy, Debug)]
pub(super) struct Missing {
    pub faces: [FaceId; 2],
    pub at: Point3,
}

#[derive(Clone, Copy)]
pub(super) struct Verified {
    request: Point3,
    faces: [FaceId; 2],
    edge: OperandEdge,
    t: f64,
    point: Point3,
}

impl Builder<'_> {
    // A retraced segment can still miss the root along the boundary.
    // Use the verified parameter, not the foot of the displaced end.
    pub(super) fn verified_end(
        &mut self,
        faces: [FaceId; 2],
        edges: &[OperandEdge],
        p: Point3,
    ) -> Option<(Point3, usize)> {
        let reach = self
            .tolerances
            .reach(self.pair_tolerance(faces[0], faces[1]));
        let mut hits: Vec<_> = self
            .verified
            .iter()
            .copied()
            .filter(|h| h.faces == faces && (p - h.point).length() <= reach)
            .collect();
        if hits.is_empty() {
            let existing = self.nearest_stop(edges, faces, &p);
            for &edge in edges {
                let onto = faces[1 - edge.0];
                for m in self.crossings.get(&(edge, onto)).into_iter().flatten() {
                    if let Some(h) = m.as_point()
                        // A loose rim can already hold this exact stop, even
                        // when the trace drift exceeds the face-pair reach.
                        // Preserve that occurrence only, including at seams.
                        && ((p - h.point).length() <= reach
                            || existing.is_some_and(|(e, t, _)| edge == e && t == h.t))
                        && existing.is_none_or(|(_, _, id)| {
                            self.found
                                .point_at(self.operands, edge, h.t)
                                .is_some_and(|i| {
                                    self.found.points.root(i) == self.found.points.root(id)
                                })
                        })
                    {
                        hits.push(Verified {
                            request: p,
                            faces,
                            edge,
                            t: h.t,
                            point: h.point,
                        });
                    }
                }
            }
        }
        let hit = *hits.iter().min_by(|a, b| {
            (p - a.point)
                .length_squared()
                .total_cmp(&(p - b.point).length_squared())
        })?;
        // A loose attachment radius can cover more than one independent
        // crossing. Bind only the nearest group. Two indistinguishable
        // independent candidates require verification, never an arbitrary tie.
        let distance = (p - hit.point).length();
        let mut ambiguous = false;
        hits.retain(|h| {
            if h.request != hit.request {
                return false;
            }
            let same = (hit.point - h.point).length() <= self.tolerances.merge()
                || self
                    .stop(hit.edge, hit.t)
                    .zip(self.stop(h.edge, h.t))
                    .is_some_and(|(x, y)| x.1 == y.1);
            if !same && (p - h.point).length() <= distance + self.tolerances.merge() {
                ambiguous = true;
            }
            same
        });
        if ambiguous {
            self.missing.push(Missing { faces, at: p });
            return None;
        }
        let id = hits
            .iter()
            .find_map(|h| {
                self.found
                    .point_at(self.operands, h.edge, h.t)
                    .or_else(|| self.active(h.edge, h.t))
            })
            .unwrap_or_else(|| self.found.points.id(hit.point));
        for h in hits {
            let at = self.found.points.points[id];
            if (at - h.point).length() > self.edge_face_reach(h.edge, faces[1 - h.edge.0])
                || self
                    .found
                    .point_at(self.operands, h.edge, h.t)
                    .is_some_and(|other| {
                        self.found.points.root(other) != self.found.points.root(id)
                    })
            {
                self.missing.push(Missing { faces, at: p });
            } else {
                self.split_at(h.edge, h.t, id);
            }
        }
        Some((hit.point, id))
    }
}

impl Missing {
    pub(super) fn error(self) -> OpError {
        OpError::UntracedSection {
            faces: self.faces.map(|f| f.1),
            at: self.at,
        }
    }
}

type Hit = ((OperandEdge, FaceId), CurveSurfaceMeeting);

impl Builder<'_> {
    fn verify(&self, missing: Missing) -> Result<Vec<Hit>, OpError> {
        let [a, b] = missing.faces;
        let attach = self.tolerances.reach(self.pair_tolerance(a, b));
        let mut result: Vec<Hit> = Vec::new();
        for (from, onto) in [(a, b), (b, a)] {
            let Some(g) = self.geometry(onto) else {
                continue;
            };
            for edge in self.edges_of(from) {
                if self
                    .found
                    .mapping
                    .edge_on(self.operands, edge.0, edge.1, onto.1)
                {
                    continue;
                }
                let rec = self.operands[edge.0].edge_record(edge.1)?;
                let tol = self.edge_face_reach(edge, onto);
                if self
                    .edge_boxes
                    .proven
                    .get(&edge)
                    .is_some_and(|bounds| bounds.distance_squared(&missing.at) > attach * attach)
                {
                    continue;
                }
                let (lo, hi) = rec.range();
                for m in golf_core::intersect::section_events(
                    rec.curve_local(),
                    (lo.0, hi.0),
                    g.surface,
                    tol,
                ) {
                    let Some(hit) = m.as_point() else { continue };
                    if (hit.point - missing.at).length() > attach
                        || !g.contains_trim(&hit.point, tol)
                    {
                        continue;
                    }
                    for &((other, dest), previous) in &result {
                        let prior = previous.as_point().ok_or_else(|| missing.error())?;
                        let distance = (prior.point - hit.point).length();
                        if distance <= self.tolerances.merge() {
                            continue;
                        }
                        let budget = tol.min(self.edge_face_reach(other, dest));
                        // A loose face does not make two independent roots one.
                        // Require the paired parameters of a common event.
                        if distance > budget
                            || self
                                .stop(edge, hit.t)
                                .zip(self.stop(other, prior.t))
                                .is_none_or(|(x, y)| x.1 != y.1)
                        {
                            return Err(missing.error());
                        }
                    }
                    result.push(((edge, onto), m));
                }
            }
        }
        if result.is_empty() {
            return Err(missing.error());
        }
        Ok(result)
    }

    /// Discard all provisional splits and graph links, including those on
    /// neighbours of a shared span. Only verified geometry survives. A second
    /// request for recovery is an error, before any region has been built.
    pub(super) fn recover(mut self, pairs: &[(FaceId, FaceId)]) -> Result<Found, OpError> {
        let mut verified = Vec::new();
        for &missing in &self.missing {
            for (key, m) in self.verify(missing)? {
                let hit = m.as_point().ok_or_else(|| missing.error())?;
                verified.push(Verified {
                    request: missing.at,
                    faces: missing.faces,
                    edge: key.0,
                    t: hit.t,
                    point: hit.point,
                });
                let meetings = self.crossings.entry(key).or_default();
                if !meetings.contains(&m) {
                    meetings.push(m);
                }
            }
        }
        let mut next = Self::new(self.operands, self.tolerances, self.found.mapping)?;
        next.join_near_vertices()?;
        next.verified = verified;
        next.events = self.events;
        next.crossings = self.crossings;
        next.face_leaves = self.face_leaves;
        next.finish(pairs, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_crossings_near_a_loose_corner_are_not_one_event() {
        use golf_spaces::Isometry3;
        use golf_spaces::Rotation3;
        let mut block = crate::cuboid(10., 10., 10.).expect("block").0;
        let top = |part: &golf_core::part::Part| {
            super::super::tests::face_where(part, |p| (p.z - 10.).abs() < 1e-9)
        };
        let old = top(&block);
        block
            .edit(|op| {
                let mut batch = op.batch()?;
                let face = batch.face(old)?;
                batch.set_face_tolerance(face, 0.001, false)?;
                batch.materialize()
            })
            .expect("loose top");
        // The plane x+y=0.005 cuts the top beside the corner. Either
        // crossing lies inside the top's reach of the other one.
        let mut slab = crate::cuboid(2., 10., 10.).expect("slab").0;
        let turn = Rotation3::from_axis_angle(Vector3::Z, core::f64::consts::FRAC_PI_4);
        let origin = Point3::new(0.005, 0., 5.) - turn * (5. * Point3::Y);
        slab.edit(|op| {
            op.move_by(&Isometry3::from_parts(origin, turn))?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("position");
        let side = super::super::tests::face_where(&slab, |p| (p.x + p.y - 0.005).abs() < 1e-9);
        let faces = [FaceId(0, top(&block)), FaceId(1, side)];
        let mut b = Builder::new(
            [block.view(), slab.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("parts");
        let [a, c] = faces;
        let points = b.boundary_points(a, c);
        assert_eq!(points.len(), 2);
        let edges = [b.edges_of(a), b.edges_of(c)].concat();
        let mid = points[0].lerp(points[1], 0.5);
        assert!((points[0] - points[1]).length() < b.tolerances.reach(b.pair_tolerance(a, c)));
        assert!(matches!(
            b.verify(Missing { faces, at: mid }),
            Err(OpError::UntracedSection { .. })
        ));
        assert!(b.verified_end(faces, &edges, mid).is_none());
        assert_eq!(b.missing.len(), 1);
        b.missing.clear();
        let ids = points
            .iter()
            .map(|&p| b.verified_end(faces, &edges, p).expect("exact crossing").1)
            .collect::<Vec<_>>();
        assert_ne!(ids[0], ids[1]);
        assert!(b.missing.is_empty());
    }

    #[test]
    fn equal_capped_budgets_share_the_query_even_for_an_empty_result() {
        let base = golf_core::part::BASE_TOLERANCE;
        let mut queries = Vec::new();
        let pair = Pair::solve(
            Tolerances::new(base),
            [Own::of(0.01).at_most(base), Own::of(0.02)],
            |r| {
                queries.push(r);
                Vec::new()
            },
        );
        assert_eq!(queries, [base]);
        assert!(pair.strict.is_empty() && pair.crossings.is_empty());
    }

    #[test]
    fn a_loose_source_cannot_change_a_crossing_on_the_common_plane() {
        let base = golf_core::part::BASE_TOLERANCE;
        for loose in [base, 0.001] {
            let mut block = crate::cuboid(2., 2., 2.).expect("block").0;
            let side = block
                .faces()
                .find(|(_, f)| {
                    f.loops().iter().flatten().all(|c| {
                        block.edge_record(c.edge_key()).is_ok_and(|e| {
                            e.ends()
                                .iter()
                                .all(|&v| block.vertex(v).expect("vertex").point_local().y == 0.)
                        })
                    })
                })
                .expect("front")
                .0;
            block
                .edit(|op| {
                    let mut b = op.batch()?;
                    let f = b.face(side)?;
                    b.set_face_tolerance(f, loose, false)?;
                    b.materialize()
                })
                .expect("valid tolerance");
            let mut tool = crate::cuboid(2., 2., 2.).expect("tool").0;
            tool.edit(|op| {
                op.move_by(&golf_spaces::Isometry3::translation(1., -1., 0.))?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("move");
            for operands in [[block.view(), tool.view()], [tool.view(), block.view()]] {
                let found = sections(operands, Tolerances::new(base), Mapping::new())
                    .expect("closed boxes");
                let mut ids = Vec::new();
                for (e, stops) in &found.splits {
                    let rec = operands[e.0].edge_record(e.1).expect("edge");
                    for &(t, id) in stops {
                        if (rec.curve_local().point(Umm(t)) - Point3::X).length() <= base {
                            ids.push(found.points.root(id));
                        }
                    }
                }
                assert_eq!(ids.len(), 2, "one split per edge");
                assert_eq!(ids[0], ids[1]);
                for (i, s) in found.sections.iter().enumerate() {
                    if let SectionCurve::Edge(edge) = s.curve {
                        assert!(!found.sections[..i].iter().any(
                            |other| matches!(other.curve,SectionCurve::Edge(x) if x==edge)
                                && other.cuts[0].0 == s.cuts[0].0
                                && other.range.0 < s.range.1
                                && other.range.1 > s.range.0
                        ));
                    }
                }
            }
        }
    }
}
