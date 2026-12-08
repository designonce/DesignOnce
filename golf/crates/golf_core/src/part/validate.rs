/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Checks of a part's records against each other.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::geometry::EdgeKey;
use crate::geometry::FaceKey;
use crate::geometry::VertexKey;
use crate::geometry::check_parameter_range;

/// A way a part's records disagree with each other or do not make valid shapes, found by
/// [`Part::validate`](crate::part::Part::validate) and the other `validate_` methods of
/// [`Part`](crate::part::Part). Each variant names the records where the problem is.
#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    /// A closed shell's faces point the wrong way for its role, or its facing cannot be determined.
    ShellOrientation {
        /// The body that has the shell.
        body: crate::part::BodyKey,
        /// The shell.
        shell: crate::part::ShellKey,
    },
    /// A body that requires closed face shells has a sheet, wire or point.
    OpenBody {
        /// The body.
        body: crate::part::BodyKey,
        /// The shell that is not a closed face shell.
        shell: crate::part::ShellKey,
    },
    /// A bounding shell and void, or two voids, touch, cross or have the wrong containment.
    ShellContainment {
        /// The body that has both shells.
        body: crate::part::BodyKey,
        /// The first shell.
        first: crate::part::ShellKey,
        /// The second shell.
        second: crate::part::ShellKey,
    },
    /// One direction of a stored adjacency has no matching inverse.
    Adjacency {
        /// The record used by `parent`.
        child: crate::part::Entity,
        /// The record that uses `child`.
        parent: crate::part::Entity,
    },
    /// A curve on a surface that the part does not have under the curve's key for it, or holds
    /// another record of.
    CurveSupport {
        /// The curve.
        curve: crate::geometry::CurveKey,
    },
    /// A face's kept edges or domain records name an edge or vertex the face does not use, or that
    /// the part holds another record of.
    FaceCacheReferences {
        /// The face.
        face: FaceKey,
    },
    /// The derived table holds no prepared values for a face the part holds, or holds them for a
    /// face it does not.
    PreparedRow {
        /// The face.
        face: FaceKey,
    },
    /// An edge holds another curve or vertex record than the part has under that key.
    StaleEdgeHandle {
        /// The edge.
        edge: EdgeKey,
    },
    /// A shell holds another face record than the part has under that key.
    StaleShellHandle {
        /// The shell.
        shell: crate::part::ShellKey,
    },
    /// The index of shells by face disagrees with the shells.
    ShellIndex {
        /// The face whose entry in the index is wrong.
        face: FaceKey,
    },
    /// A face holds another surface or edge record than the part has under that key.
    StaleFaceHandle {
        /// The face.
        face: FaceKey,
    },
    /// An edge refers to a curve the part does not have.
    NoCurve {
        /// The edge.
        edge: EdgeKey,
        /// The key of the missing curve.
        curve: crate::geometry::CurveKey,
    },
    /// A face refers to a surface the part does not have.
    NoSurface {
        /// The face.
        face: FaceKey,
        /// The key of the missing surface.
        surface: crate::geometry::SurfaceKey,
    },
    /// A curve lies on a surface the part does not have.
    NoSupportingSurface {
        /// The curve.
        curve: crate::geometry::CurveKey,
        /// The key of the missing surface.
        surface: crate::geometry::SurfaceKey,
    },
    /// The index of faces by edge has an entry for an edge the part does not have.
    DeadEdgeIndex {
        /// The key of the missing edge.
        edge: EdgeKey,
    },
    /// The index of edges by vertex, once made, disagrees with the edges.
    VertexIndex {
        /// The vertex whose entry in the index is wrong.
        vertex: VertexKey,
    },
    /// An edge refers to a vertex the part does not have.
    NoVertex {
        /// The edge.
        edge: EdgeKey,
        /// The key of the missing vertex.
        vertex: VertexKey,
    },
    /// A face's loop uses an edge the part does not have.
    NoEdge {
        /// The face.
        face: FaceKey,
        /// The key of the missing edge.
        edge: EdgeKey,
    },
    /// An edge's range does not increase, or leaves its curve.
    Range {
        /// The edge.
        edge: EdgeKey,
    },
    /// The curve at an end of an edge's range is further from the vertex there than their
    /// tolerances allow.
    VertexOff {
        /// The edge.
        edge: EdgeKey,
        /// The end of the edge: 0 for the start of its range, 1 for the end.
        end: usize,
        /// The distance, in millimetres, from the curve's point to the vertex.
        distance: f64,
        /// The largest distance allowed, in millimetres: the sum of the vertex's and the edge's
        /// tolerances.
        allowed: f64,
    },
    /// A coedge of a face's loop does not start at the vertex where the one before it ends.
    Unjoined {
        /// The face.
        face: FaceKey,
        /// The index of the loop among the face's loops.
        r#loop: usize,
        /// The index of the coedge in the loop that the next one does not start from.
        after: usize,
    },
    /// The index of faces by edge disagrees with the faces' loops.
    Index {
        /// The edge whose entry in the index is wrong.
        edge: EdgeKey,
    },
    /// An edge used more than twice, or a body's edge used other than twice. A closed part has
    /// none.
    Unpaired {
        /// The edge.
        edge: EdgeKey,
        /// How many coedges of the part's faces use the edge.
        uses: usize,
    },
    /// An edge used twice, both times the same way along it, so the faces either side face
    /// opposite ways.
    SameWay {
        /// The edge.
        edge: EdgeKey,
    },
    /// A shell names a face the part does not have.
    NoFace {
        /// The shell.
        shell: crate::geometry::ShellKey,
        /// The key of the missing face.
        face: FaceKey,
    },
    /// A sheet's shell is not a face shell with at least one face.
    SheetShell {
        /// The sheet.
        sheet: crate::part::SheetKey,
        /// The sheet's shell.
        shell: crate::part::ShellKey,
    },
    /// A sheet's faces do not all join through edges they share.
    DisconnectedSheet {
        /// The sheet.
        sheet: crate::part::SheetKey,
        /// The sheet's shell.
        shell: crate::part::ShellKey,
    },
    /// A wireframe's shell is not a wire or point shell.
    WireframeShell {
        /// The wireframe.
        wireframe: crate::part::WireframeKey,
        /// The wireframe's shell.
        shell: crate::part::ShellKey,
    },
    /// Marks are held for a face the part does not have.
    MarkFace {
        /// The key of the missing face.
        face: FaceKey,
    },
    /// A mark, by its place in the face's marks, leaves the face's domain or meets its loops
    /// other than at its ends.
    MarkOutside {
        /// The face.
        face: FaceKey,
        /// The index of the mark among the face's marks.
        mark: usize,
    },
    /// A mark runs along an edge of its face's loops.
    MarkAlong {
        /// The face.
        face: FaceKey,
        /// The index of the mark among the face's marks.
        mark: usize,
        /// The edge the mark runs along.
        edge: EdgeKey,
    },
    /// A mark could not be checked against its face, for the reason given.
    MarkUnchecked {
        /// The face.
        face: FaceKey,
        /// The index of the mark among the face's marks.
        mark: usize,
        /// The error that stopped the check, as text.
        error: String,
    },
    /// Two marks of a face meet other than at their ends, or run along each other.
    MarksCross {
        /// The face.
        face: FaceKey,
        /// The index of the first mark among the face's marks.
        first: usize,
        /// The index of the second mark among the face's marks.
        second: usize,
    },
}

#[derive(Clone, Copy)]
pub(in crate::part) struct Checks {
    structure: bool,
    geometry: bool,
    closure: bool,
    solid: bool,
}

impl Checks {
    pub const ALL: Self = Self {
        structure: true,
        geometry: true,
        closure: true,
        solid: true,
    };
    pub const STRUCTURE: Self = Self {
        structure: true,
        geometry: false,
        closure: false,
        solid: false,
    };
    pub const GEOMETRY: Self = Self {
        structure: false,
        geometry: true,
        closure: false,
        solid: false,
    };
    pub const CLOSURE: Self = Self {
        structure: false,
        geometry: false,
        closure: true,
        solid: true,
    };

    fn includes(self, issue: &Issue) -> bool {
        match issue {
            Issue::VertexOff { .. }
            | Issue::ShellContainment { .. }
            | Issue::ShellOrientation { .. }
            | Issue::OpenBody { .. }
            | Issue::MarkOutside { .. }
            | Issue::MarkUnchecked { .. }
            | Issue::MarkAlong { .. }
            | Issue::MarksCross { .. } => self.geometry,
            Issue::MarkFace { .. } => self.structure,
            Issue::Unpaired { .. } | Issue::SameWay { .. } => self.closure,
            Issue::Adjacency { .. }
            | Issue::CurveSupport { .. }
            | Issue::FaceCacheReferences { .. }
            | Issue::PreparedRow { .. }
            | Issue::StaleEdgeHandle { .. }
            | Issue::StaleShellHandle { .. }
            | Issue::ShellIndex { .. }
            | Issue::StaleFaceHandle { .. }
            | Issue::NoCurve { .. }
            | Issue::NoSurface { .. }
            | Issue::NoSupportingSurface { .. }
            | Issue::DeadEdgeIndex { .. }
            | Issue::VertexIndex { .. }
            | Issue::NoVertex { .. }
            | Issue::NoEdge { .. }
            | Issue::Range { .. }
            | Issue::Unjoined { .. }
            | Issue::Index { .. }
            | Issue::NoFace { .. }
            | Issue::SheetShell { .. }
            | Issue::DisconnectedSheet { .. }
            | Issue::WireframeShell { .. } => self.structure,
        }
    }
}

struct Issues {
    values: Vec<Issue>,
    checks: Checks,
}
impl Issues {
    fn push(&mut self, issue: Issue) {
        if self.checks.includes(&issue) {
            self.values.push(issue);
        }
    }
    fn extend(&mut self, issues: impl IntoIterator<Item = Issue>) {
        let checks = self.checks;
        self.values
            .extend(issues.into_iter().filter(|issue| checks.includes(issue)));
    }
}

struct Validator<'a> {
    source: &'a crate::part::Part,
    checks: Checks,
}
impl std::ops::Deref for Validator<'_> {
    type Target = crate::part::Part;
    fn deref(&self) -> &crate::part::Part {
        self.source
    }
}

pub(in crate::part) fn validate(source: &crate::part::Part, checks: Checks) -> Vec<Issue> {
    Validator { source, checks }.run()
}

impl Validator<'_> {
    fn run(&self) -> Vec<Issue> {
        let mut issues = Issues {
            values: Vec::new(),
            checks: self.checks,
        };
        if self.checks.structure || self.checks.geometry {
            for (e, edge) in self.edges() {
                if self
                    .curve(edge.curve.key)
                    .ok()
                    .is_some_and(|stored| !std::ptr::eq(stored, Arc::as_ptr(&edge.curve.pointer)))
                    || edge.ends.iter().any(|handle| {
                        self.vertex(handle.key).ok().is_some_and(|stored| {
                            !std::ptr::eq(stored, Arc::as_ptr(&handle.pointer))
                        })
                    })
                {
                    issues.push(Issue::StaleEdgeHandle { edge: e });
                }
                for v in edge.ends() {
                    if self.vertex(v).ok().is_none() {
                        issues.push(Issue::NoVertex { edge: e, vertex: v });
                    }
                }
                let Some(curve) = self.curve(edge.curve.key).ok() else {
                    issues.push(Issue::NoCurve {
                        edge: e,
                        curve: edge.curve.key,
                    });
                    continue;
                };
                if check_parameter_range(curve.span(), curve.period(), edge.range).is_err() {
                    issues.push(Issue::Range { edge: e });
                    continue;
                }
                if self.checks.geometry {
                    let ends = [edge.range.0, edge.range.1].map(|u| edge.curve_local().point(u));
                    for (end, (v, p)) in edge.ends().iter().zip(ends).enumerate() {
                        let Some(vertex) = self.vertex(*v).ok() else {
                            continue;
                        };
                        let distance = (vertex.point_local - p).length();
                        let allowed = vertex.tolerance + edge.tolerance;
                        if distance > allowed {
                            issues.push(Issue::VertexOff {
                                edge: e,
                                end,
                                distance,
                                allowed,
                            });
                        }
                    }
                }
            }
        }
        if self.checks.structure || self.checks.closure {
            let mut uses: BTreeMap<EdgeKey, usize> = self.edges().map(|(e, _)| (e, 0)).collect();
            let mut ways: BTreeMap<EdgeKey, Vec<bool>> = BTreeMap::new();
            // The faces whose loops use each edge, each once.
            let mut expected: BTreeMap<EdgeKey, Vec<FaceKey>> = BTreeMap::new();
            for (f, face) in self.faces() {
                if self
                    .surface(face.surface.key)
                    .ok()
                    .is_some_and(|stored| !std::ptr::eq(stored, Arc::as_ptr(&face.surface.pointer)))
                    || face.loops.iter().flatten().any(|coedge| {
                        self.edge_record(coedge.edge.key)
                            .ok()
                            .is_some_and(|stored| {
                                !std::ptr::eq(stored, Arc::as_ptr(&coedge.edge.pointer))
                            })
                    })
                {
                    issues.push(Issue::StaleFaceHandle { face: f });
                }
                if self.surface(face.surface.key).ok().is_none() {
                    issues.push(Issue::NoSurface {
                        face: f,
                        surface: face.surface.key,
                    });
                }
                for c in face.loops.iter().flatten() {
                    // The way along its edge the coedge runs; a face's loops run the same way round
                    // its outward side whatever its sense on its surface.
                    ways.entry(c.edge.key).or_default().push(c.reversed);
                    let faces = expected.entry(c.edge.key).or_default();
                    if faces.last() != Some(&f) {
                        faces.push(f);
                    }
                    match uses.get_mut(&c.edge.key) {
                        Some(n) => *n += 1,
                        None => issues.push(Issue::NoEdge {
                            face: f,
                            edge: c.edge.key,
                        }),
                    }
                }
                if let Err(crate::part::OperationError::Record(
                    crate::part::PartError::Unjoined { r#loop, after },
                )) = crate::part::input::check_loops(self.source, &face.loops)
                {
                    issues.push(Issue::Unjoined {
                        face: f,
                        r#loop,
                        after,
                    });
                }
            }
            for (&e, &n) in &uses {
                let mut expected = expected.remove(&e).unwrap_or_default();
                let mut indexed = match self.edge_faces(e) {
                    Ok(indexed) => indexed.iter().copied().collect::<Vec<_>>(),
                    Err(_) => {
                        issues.push(Issue::Index { edge: e });
                        continue;
                    }
                };
                expected.sort();
                indexed.sort();
                if expected != indexed {
                    issues.push(Issue::Index { edge: e });
                }
                if n > 2 || (self.checks.solid && n != 2 && self.source.paired_edge(e)) {
                    issues.push(Issue::Unpaired { edge: e, uses: n });
                }
                if let Some([a, b]) = ways.get(&e).map(Vec::as_slice)
                    && a == b
                {
                    issues.push(Issue::SameWay { edge: e });
                }
            }
        }
        if self.checks.structure {
            let indexes = match self.source.indexes() {
                Ok(indexes) => indexes,
                Err(issue) => {
                    issues.push(issue);
                    return issues.values;
                }
            };
            indexes.validate(&mut issues.values);
            for (shell, record) in self.shells() {
                for face in record.face_keys() {
                    if self.face_record(face).ok().is_none() {
                        issues.push(Issue::NoFace { shell, face });
                    }
                }
                let stale = match record.contents() {
                    crate::part::ShellContents::Wire(edges) => edges.iter().any(|edge| {
                        self.edge_record(edge.key)
                            .map_or(true, |r| !std::ptr::eq(r, Arc::as_ptr(&edge.pointer)))
                    }),
                    crate::part::ShellContents::Point(vertex) => self
                        .vertex(vertex.key)
                        .map_or(true, |r| !std::ptr::eq(r, Arc::as_ptr(&vertex.pointer))),
                    crate::part::ShellContents::Faces(_) => false,
                };
                if stale
                    || record.face_handles().iter().any(|handle| {
                        self.face_record(handle.key)
                            .ok()
                            .is_some_and(|face| !std::ptr::eq(face, Arc::as_ptr(&handle.pointer)))
                    })
                {
                    issues.push(Issue::StaleShellHandle { shell });
                }
            }
            let expected_shells = self.shells().fold(
                BTreeMap::<_, BTreeSet<_>>::new(),
                |mut expected, (key, shell)| {
                    shell.face_keys().for_each(|face| {
                        expected.entry(face).or_default().insert(key);
                    });
                    expected
                },
            );
            self.faces().for_each(|(face, _)| {
                let expected = expected_shells.get(&face).into_iter().flatten();
                if !self
                    .face_shells(face)
                    .is_ok_and(|keys| keys.iter().eq(expected))
                {
                    issues.push(Issue::ShellIndex { face });
                }
            });
            for (curve, record) in self.curves() {
                if let crate::geometry::StoredCurve::OnSurface { surface, .. } = record {
                    let stored = self.surface(surface.key).ok();
                    if stored.is_none() {
                        issues.push(Issue::NoSupportingSurface {
                            curve,
                            surface: surface.key,
                        });
                    }
                    if stored
                        .is_none_or(|stored| !std::ptr::eq(Arc::as_ptr(&surface.pointer), stored))
                    {
                        issues.push(Issue::CurveSupport { curve });
                    }
                }
            }
            let prepared = self.prepared_faces();
            issues.extend(
                prepared
                    .into_iter()
                    .flat_map(|table| table.iter())
                    .filter(|&(face, _)| self.face_record(face).is_err())
                    .map(|(face, _)| Issue::PreparedRow { face }),
            );
            for (face, record) in self.faces() {
                let row = prepared.map(|table| table.get(face));
                if matches!(row, Some(None)) {
                    issues.push(Issue::PreparedRow { face });
                }
                let kept_edges = self
                    .held_face_values(face)
                    .and_then(|values| values.edges.get());
                let geometry = row.flatten().and_then(|row| row.geometry.as_ref().ok());
                if kept_edges.is_none() && geometry.is_none() {
                    continue;
                }
                let edges = record
                    .loops
                    .iter()
                    .flatten()
                    .map(|coedge| coedge.edge.key)
                    .collect::<BTreeSet<_>>();
                let vertices = edges
                    .iter()
                    .filter_map(|key| self.edge_record(*key).ok())
                    .flat_map(|edge| edge.ends())
                    .collect::<std::collections::BTreeSet<_>>();
                let bad_bindings = geometry.is_some_and(|geometry| match &geometry.bindings {
                    Err(_) => true,
                    Ok(bindings) => {
                        !bindings.covers(&geometry.domain)
                            || bindings.edges.values().any(|handle| {
                                !edges.contains(&handle.key)
                                    || self.edge_record(handle.key).ok().is_none_or(|stored| {
                                        !std::ptr::eq(stored, Arc::as_ptr(&handle.pointer))
                                    })
                            })
                            || bindings.vertices.values().any(|handle| {
                                !vertices.contains(&handle.key)
                                    || self.vertex(handle.key).ok().is_none_or(|stored| {
                                        !std::ptr::eq(stored, Arc::as_ptr(&handle.pointer))
                                    })
                            })
                    }
                });
                if kept_edges.is_some_and(|keys| keys.iter().any(|key| !edges.contains(key)))
                    || bad_bindings
                {
                    issues.push(Issue::FaceCacheReferences { face });
                }
            }

            issues.extend(
                indexes
                    .edge_faces
                    .children()
                    .filter(|&key| self.edge_record(key).is_err())
                    .map(|edge| Issue::DeadEdgeIndex { edge }),
            );
            {
                let index = indexes.vertex_edges.children();
                let mut expected: BTreeMap<VertexKey, Vec<EdgeKey>> = BTreeMap::new();
                for (key, edge) in self.edges() {
                    for vertex in edge.ends() {
                        let edges = expected.entry(vertex).or_default();
                        if !edges.contains(&key) {
                            edges.push(key);
                        }
                    }
                }
                for vertex in expected
                    .keys()
                    .copied()
                    .chain(index)
                    .collect::<BTreeSet<_>>()
                {
                    let want = expected.get(&vertex).map_or(&[][..], Vec::as_slice);
                    if want.iter().ne(indexes.vertex_edges.parents(vertex)) {
                        issues.push(Issue::VertexIndex { vertex });
                    }
                }
            }
        }
        issues.values
    }
}
