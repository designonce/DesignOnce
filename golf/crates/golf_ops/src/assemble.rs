/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A new part put together from the curves round each of its faces: vertices where curves end,
//! one edge for each run of curve that faces share, and a shell for each set of faces joined by
//! edges.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::f64::consts::PI;
use std::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Pcurve;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::ShellKind;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::OpError;

/// A run of a curve round a face, from `from` to `to` of its `u`, with its pcurve on the face where
/// it is known.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub curve: Arc<SpaceCurve>,
    pub from: f64,
    pub to: f64,
    pub pcurve: Option<Arc<Pcurve>>,
    /// The edge of the operation's part that an edge made along the run continues.
    pub source: Option<EdgeKey>,
}

/// Adjacent representable cells on one coordinate axis, including the cell itself.
pub(crate) fn adjacent_cells(cell: i64) -> std::ops::RangeInclusive<i64> {
    cell.saturating_sub(1)..=cell.saturating_add(1)
}

/// The root of `i`'s set in a union-find of sets whose parents are `parent`, halving the paths it
/// passes along.
pub(crate) fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Joins the sets of `a` and `b` in the union-find of `parent`, under the lower root.
pub(crate) fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    parent[a.max(b)] = a.min(b);
}

impl Run {
    /// The run along the edge as the coedge runs it, with the coedge's pcurve, continuing the edge.
    pub fn along<L: golf_core::geometry::EdgeIdentity>(
        edge: &golf_core::part::Edge,
        c: &Coedge<L>,
    ) -> Run {
        let (from, to) = (edge.range().0.0, edge.range().1.0);
        Run {
            curve: edge.owned_curve_local(),
            from: if c.reversed { to } else { from },
            to: if c.reversed { from } else { to },
            pcurve: c.pcurve.clone(),
            source: Some(c.edge.edge_key()),
        }
    }

    pub fn start(&self) -> Point3 {
        self.curve.point(Umm(self.from))
    }

    pub fn end(&self) -> Point3 {
        self.curve.point(Umm(self.to))
    }

    pub fn middle(&self) -> Point3 {
        self.curve.point(Umm((self.from + self.to) / 2.))
    }

    /// The same run of curve, from its end to its start.
    pub fn reversed(&self) -> Run {
        Run {
            from: self.to,
            to: self.from,
            ..self.clone()
        }
    }
}

/// How many times an assembler's tolerance its points may be apart and still be one vertex, unless
/// it is made with its own merging distance.
const MERGE_FACTOR: f64 = 10.;

/// Loops of coedges, and how far each pcurve fitted for them was found from its edge.
pub(crate) type FittedLoops = (
    Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>,
    Vec<(BatchRef<golf_core::part::Edge>, f64)>,
);

type EdgesByEnds =
    HashMap<[BatchRef<golf_core::part::Vertex>; 2], Vec<(BatchRef<golf_core::part::Edge>, Point3)>>;

pub(crate) struct Assembler<'e, 'b> {
    pub edit: &'e mut Batch<'b>,
    /// How near points are to be one vertex.
    merge: f64,
    strict: bool,
    tolerance: f64,
    points: Vec<(Point3, BatchRef<golf_core::part::Vertex>)>,
    /// The points by the cell of a grid `merge` wide that they are in.
    cells: HashMap<[i64; 3], Vec<usize>>,
    /// The edges by their ends, with the point halfway along each.
    by_ends: EdgesByEnds,
    curves: HashMap<BatchRef<golf_core::part::Edge>, Run>,
    /// The tolerance of each edge: the part's own, or the largest asked of the runs along it.
    tolerances: HashMap<BatchRef<golf_core::part::Edge>, f64>,
}

impl<'e, 'b> Assembler<'e, 'b> {
    pub fn new(edit: &'e mut Batch<'b>, tolerance: f64) -> Self {
        Self::with_merge(edit, tolerance, tolerance * MERGE_FACTOR)
    }

    /// An assembler whose points within `merge` of each other are one vertex, and whose runs with
    /// trimmed curves agree within `merge` can share an edge.
    pub fn with_merge(edit: &'e mut Batch<'b>, tolerance: f64, merge: f64) -> Self {
        Self {
            edit,
            merge,
            strict: false,
            tolerance,
            points: Vec::new(),
            cells: HashMap::new(),
            by_ends: HashMap::new(),
            curves: HashMap::new(),
            tolerances: HashMap::new(),
        }
    }

    pub fn sewing(edit: &'e mut Batch<'b>, tolerance: f64) -> Self {
        Self {
            strict: true,
            ..Self::with_merge(edit, tolerance, tolerance)
        }
    }

    /// Starts from the part's own edges and the vertices `stays` accepts, so that runs along them
    /// use them. A vertex left out is not merged into.
    pub fn adopt_part(
        &mut self,
        part: &Part,
        stays: impl Fn(VertexKey) -> bool,
    ) -> Result<(), OpError> {
        for (v, rec) in part.vertices().filter(|&(v, _)| stays(v)) {
            let reference = self.edit.vertex(v)?;
            self.remember(rec.point_local(), reference);
        }
        for (e, rec) in part.edges() {
            let [a, b] = rec.ends();
            let ends = [self.edit.vertex(a)?, self.edit.vertex(b)?];
            let edge = self.edit.edge(e)?;
            let (from, to) = rec.range();
            let middle = rec.curve_local().point(Umm((from.0 + to.0) / 2.));
            self.by_ends.entry(ends).or_default().push((edge, middle));
            self.curves.insert(
                edge,
                Run {
                    curve: rec.owned_curve_local(),
                    from: from.0,
                    to: to.0,
                    pcurve: None,
                    source: None,
                },
            );
            self.tolerances.insert(edge, rec.tolerance());
        }
        Ok(())
    }

    fn cell(&self, p: &Point3) -> [i64; 3] {
        [0, 1, 2].map(|k| (p[k] / self.merge).floor() as i64)
    }

    fn remember(&mut self, p: Point3, v: BatchRef<golf_core::part::Vertex>) {
        let cell = self.cell(&p);
        self.cells.entry(cell).or_default().push(self.points.len());
        self.points.push((p, v));
    }

    /// The vertex at `p`, made or adopted, where there is one: the first within the merging
    /// distance.
    pub fn made_at(&self, p: &Point3) -> Option<BatchRef<golf_core::part::Vertex>> {
        self.nearest(p).map(|n| self.points[n].1)
    }

    /// The vertex nearest `p` within `within` of it, made or adopted, where there is one.
    pub fn made_within(
        &self,
        p: &Point3,
        within: f64,
    ) -> Option<BatchRef<golf_core::part::Vertex>> {
        self.points
            .iter()
            .map(|(q, v)| ((q - p).length(), *v))
            .filter(|&(gap, _)| gap <= within)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, v)| v)
    }

    fn nearest(&self, p: &Point3) -> Option<usize> {
        let [x, y, z] = self.cell(p);
        adjacent_cells(x)
            .flat_map(|i| {
                adjacent_cells(y).flat_map(move |j| adjacent_cells(z).map(move |k| [i, j, k]))
            })
            .flat_map(|c| self.cells.get(&c).into_iter().flatten().copied())
            .filter(|&n| (self.points[n].0 - p).length() <= self.merge)
            .min()
    }

    fn vertex(&mut self, p: Point3) -> Result<BatchRef<golf_core::part::Vertex>, OpError> {
        match self.nearest(&p) {
            Some(i) => {
                let (point, vertex) = self.points[i];
                let gap = point.distance(p);
                if gap > 0. {
                    self.edit.raise_vertex_tolerance(
                        vertex,
                        gap,
                        golf_core::part::Reason::Merge,
                    )?;
                }
                Ok(vertex)
            }
            None => self.new_vertex(p, self.tolerance),
        }
    }

    /// A new vertex at `p` with tolerance `tolerance`, which later runs may merge into.
    pub fn new_vertex(
        &mut self,
        p: Point3,
        tolerance: f64,
    ) -> Result<BatchRef<golf_core::part::Vertex>, OpError> {
        let v = self.edit.add_vertex(p, tolerance)?;
        self.remember(p, v);
        Ok(v)
    }

    /// Records each old vertex as the source of the vertex made at its new point, where that is
    /// another vertex.
    pub fn source_vertices(
        &mut self,
        part: &Part,
        points: &HashMap<VertexKey, Point3>,
    ) -> Result<(), OpError> {
        let mut found = points.iter().collect::<Vec<_>>();
        found.sort_by_key(|(v, _)| **v);
        for (&v, p) in found {
            if let Some(made) = self.made_at(p) {
                let original = self.edit.vertex(v)?;
                if made != original {
                    self.edit.add_continuation(
                        BatchEntity::Vertex(made),
                        part.source(Entity::Vertex(v))?,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The coedge along the run: on the edge another face's run along the same curve made, or on a
    /// new one.
    pub fn coedge(
        &mut self,
        run: &Run,
    ) -> Result<Coedge<BatchRef<golf_core::part::Edge>>, OpError> {
        let ends = [self.vertex(run.start())?, self.vertex(run.end())?];
        let (coedge, gap) = self.coedge_at(run, ends, self.tolerance)?;
        if gap > 0. {
            self.edit
                .raise_edge_tolerance(coedge.edge, gap, golf_core::part::Reason::Merge)?;
        }
        Ok(coedge)
    }

    /// Places a run between known vertices and returns the gap to the retained edge. Construction
    /// merges an estimated pair whose measured distance is within the merge distance; explicit
    /// sewing merges only a proven pair. A pair that cannot be measured stays separate.
    pub fn coedge_at(
        &mut self,
        run: &Run,
        ends: [BatchRef<golf_core::part::Vertex>; 2],
        tolerance: f64,
    ) -> Result<(Coedge<BatchRef<golf_core::part::Edge>>, f64), OpError> {
        self.coedge_joining(run, ends, tolerance, |_| true)
    }

    /// [`Self::coedge_at`], merging only into an edge that `joins` accepts.
    pub fn coedge_joining(
        &mut self,
        run: &Run,
        [a, b]: [BatchRef<golf_core::part::Vertex>; 2],
        tolerance: f64,
        joins: impl Fn(BatchRef<golf_core::part::Edge>) -> bool,
    ) -> Result<(Coedge<BatchRef<golf_core::part::Edge>>, f64), OpError> {
        let middle = run.curve.point(Umm((run.from + run.to) / 2.));
        let range = |r: &Run| (Umm(r.from.min(r.to)), Umm(r.from.max(r.to)));
        for (ends, reversed) in [([a, b], false), ([b, a], true)] {
            let found = self
                .by_ends
                .get(&ends)
                .into_iter()
                .flatten()
                .filter(|&&(edge, _)| joins(edge))
                .find_map(|&(edge, m)| {
                    let rec = &self.curves[&edge];
                    let reverse = if a == b {
                        self.against(edge, run) ^ reversed
                    } else {
                        reversed
                    };
                    use crate::curves::EdgeAgreement;
                    match crate::curves::agreement(rec, run, reverse, self.merge) {
                        EdgeAgreement::Within(gap) => Some((edge, gap, reverse)),
                        EdgeAgreement::Estimated
                            if !self.strict && (m - middle).length() <= self.merge =>
                        {
                            crate::curves::apart(
                                (rec.curve.borrowed(), range(rec)),
                                (run.curve.borrowed(), range(run)),
                            )
                            .filter(|gap| *gap <= self.merge)
                            .map(|gap| (edge, gap, reverse))
                        }
                        _ => None,
                    }
                });
            if let Some((edge, gap, reversed)) = found {
                let own = self.tolerances.entry(edge).or_insert(tolerance);
                *own = own.max(tolerance).max(gap);
                // A pcurve shares its own curve's `u`, so it holds only on an edge of that curve.
                let same = range(&self.curves[&edge]) == range(run)
                    && self.curves[&edge]
                        .curve
                        .borrowed()
                        .same_curve(&run.curve.borrowed());
                let coedge =
                    Coedge::new(edge, reversed).with_pcurve(run.pcurve.clone().filter(|_| same));
                return Ok((coedge, gap));
            }
        }
        let forward = run.to > run.from;
        let ends = if forward { [a, b] } else { [b, a] };
        let range = (Umm(run.from.min(run.to)), Umm(run.from.max(run.to)));
        let edge = self
            .edit
            .add_placed_edge(&run.curve, range, ends, tolerance)?;
        if let Some(source) = run.source {
            self.edit
                .add_local_continuation(BatchEntity::Edge(edge), Entity::Edge(source))?;
        }
        self.curves.insert(
            edge,
            Run {
                from: range.0.0,
                to: range.1.0,
                ..run.clone()
            },
        );
        self.by_ends.entry(ends).or_default().push((edge, middle));
        self.tolerances.insert(edge, tolerance);
        Ok((
            Coedge::new(edge, !forward).with_pcurve(run.pcurve.clone()),
            0.,
        ))
    }

    pub fn keep_pcurves<L: golf_core::geometry::EdgeIdentity>(
        &mut self,
        loops: Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>,
        before: &[Vec<Coedge<L>>],
    ) -> Result<Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>, OpError> {
        let before = before
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| self.edit.coedge(c).map_err(OpError::from))
                    .collect::<Result<Vec<_>, OpError>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(keep_pcurves(loops, &before))
    }

    pub fn exact_pcurves<'s>(
        &self,
        surface: impl Into<golf_core::geometry::PlacedOwnerRef<'s, golf_core::geometry::Surface>>,
        mut loops: Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>,
    ) -> Result<Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>, OpError> {
        let surface = surface.into();
        for c in loops.iter_mut().flatten().filter(|c| c.pcurve.is_none()) {
            let rec = &self.curves[&c.edge];
            let curve = rec.curve.borrowed();
            let Some((curve, isometry)) = curve.as_free() else {
                continue;
            };
            let view = golf_core::geometry::Placed::borrowing(curve.as_ref(), isometry);
            let found = match golf_core::geometry::exact_pcurve(
                surface.geometry,
                &surface.isometry,
                view,
                BASE_TOLERANCE,
            )
            .map_err(golf_core::geometry::DomainError::Fit)?
            {
                Some(f) => Some(f),
                None => golf_core::geometry::exact_pcurve_range(
                    surface.geometry,
                    &surface.isometry,
                    view,
                    (Umm(rec.from), Umm(rec.to)),
                    BASE_TOLERANCE,
                )
                .map_err(golf_core::geometry::DomainError::Fit)?,
            };
            c.set_pcurve(found.map(|f| Arc::new(f.pcurve)));
        }
        Ok(loops)
    }

    /// Fits a pcurve on `surface`, within its edge's tolerance, for each coedge of `loops` that has
    /// none and whose edge's curve has no free form, which the face's domain cannot fit from. Gives
    /// the loops and how far each fitted pcurve was found from its edge. `uncertainty` gives how
    /// far each edge's curve and the surface may be from where they are.
    pub fn fitted_pcurves<'s>(
        &self,
        surface: impl Into<golf_core::geometry::PlacedOwnerRef<'s, golf_core::geometry::Surface>>,
        mut loops: Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>,
        uncertainty: impl Fn(BatchRef<golf_core::part::Edge>) -> crate::curves::Uncertainty,
    ) -> Result<FittedLoops, OpError> {
        let surface = surface.into();
        let mut errors = Vec::new();
        for c in loops.iter_mut().flatten().filter(|c| c.pcurve.is_none()) {
            let rec = &self.curves[&c.edge];
            let curve = rec.curve.borrowed();
            if curve.as_free().is_some() {
                continue;
            }
            let (pcurve, error) = crate::curves::pcurve_over(
                surface,
                curve,
                (Umm(rec.from), Umm(rec.to)),
                self.tolerances[&c.edge],
                uncertainty(c.edge),
            )?;
            c.set_pcurve(Some(Arc::new(pcurve)));
            errors.push((c.edge, error));
        }
        Ok((loops, errors))
    }

    /// Whether `run` goes along `edge` against the edge's direction, at the run's middle.
    fn against(&self, edge: BatchRef<golf_core::part::Edge>, run: &Run) -> bool {
        let rec = &self.curves[&edge];
        let edge_way = rec.curve.tangent(Umm(rec.from));
        let run_way = run.curve.tangent(Umm(run.from)) * (run.to - run.from).signum();
        edge_way.dot(run_way) < 0.
    }
}

/// A use of an edge: the face, and the loop and the coedge in it.
type Use = (FaceKey, usize, usize);

/// The edges at a vertex that the faces' corners there join.
type Fan = Vec<EdgeKey>;

/// Each edge more than two faces use, as where solids touch along it, made one edge for each two
/// faces that enclose a solid between them: neighbours round the edge by the way each leaves it.
/// An edge whose faces do not alternate between enclosing a solid and not is left as it is.
pub(crate) fn part_shared_edges(
    operation: &mut Operation,
    origins: &mut crate::boolean::EdgeOrigins,
) -> Result<(), OpError> {
    operation.step(|operation| {
        loop {
            let part = operation.part()?;
            let uses = part
                .faces()
                .flat_map(|(f, rec)| {
                    rec.loops().iter().enumerate().flat_map(move |(l, row)| {
                        row.iter()
                            .enumerate()
                            .map(move |(c, coedge)| (coedge.edge_key(), (f, l, c)))
                    })
                })
                .fold(
                    std::collections::BTreeMap::<EdgeKey, Vec<Use>>::new(),
                    |mut uses, (e, at)| {
                        uses.entry(e).or_default().push(at);
                        uses
                    },
                );
            let mut selected = None;
            for (edge, uses) in uses
                .into_iter()
                .filter(|(_, uses)| uses.len() > 2 && uses.len() % 2 == 0)
            {
                if let Some(pairs) = enclosing_pairs(part, edge, &uses)? {
                    selected = Some((edge, pairs));
                    break;
                }
            }
            let Some((edge, pairs)) = selected else {
                return Ok(());
            };
            let rec = part.edge_record(edge)?.clone();
            let mut loops = pairs
                .iter()
                .skip(1)
                .flatten()
                .map(|&(f, _, _)| Ok((f, part.face(f)?.key_loops())))
                .collect::<Result<std::collections::BTreeMap<_, _>, OpError>>()?;
            let mut batch = operation.batch()?;
            let [a, b] = rec.ends();
            let ends = [batch.vertex(a)?, batch.vertex(b)?];
            let mut replacements = HashMap::new();
            let mut copies = Vec::new();
            for pair in pairs.iter().skip(1) {
                let made = copy_edge(&mut batch, &rec, ends, edge)?;
                copies.push((edge, made));
                for &(f, l, c) in pair {
                    replacements.insert((f, l, c), made);
                }
            }
            for (f, rows) in &mut loops {
                let rows = rows
                    .iter()
                    .enumerate()
                    .map(|(l, row)| {
                        row.iter()
                            .enumerate()
                            .map(|(c, coedge)| {
                                Ok(coedge
                                    .clone()
                                    .with_edge(match replacements.get(&(*f, l, c)) {
                                        Some(&made) => made,
                                        None => batch.edge(coedge.edge)?,
                                    }))
                            })
                            .collect::<Result<Vec<_>, OpError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let face = batch.face(*f)?;
                batch.set_face_loops(face, rows)?;
            }
            let result = batch.materialize()?;
            let copies = copies
                .into_iter()
                .map(|(old, made)| Ok((old, result.edge(made)?)))
                .collect::<Result<Vec<_>, OpError>>()?;
            origins.remap(result.changes(), copies)?;
        }
    })
}

/// Separates disconnected edge fans at a vertex into distinct vertices.
pub(crate) fn part_shared_vertices(
    operation: &mut Operation,
    origins: &mut crate::boolean::EdgeOrigins,
) -> Result<(), OpError> {
    operation.step(|operation| {
        loop {
            let part = operation.part()?;
            let Some((vertex, fans)) = shared_vertex(part)? else {
                return Ok(());
            };
            let rec = part.vertex(vertex)?.clone();
            let mut faces = std::collections::BTreeMap::new();
            let edges = fans
                .iter()
                .skip(1)
                .flatten()
                .map(|&edge| {
                    for &face in part.edge_faces(edge)? {
                        faces.insert(face, part.face(face)?.key_loops());
                    }
                    Ok((edge, part.edge_record(edge)?.clone()))
                })
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            let mut batch = operation.batch()?;
            let mut copies = HashMap::new();
            for fan in fans.into_iter().skip(1) {
                let made = batch.add_vertex(rec.point_local(), rec.tolerance())?;
                batch.set_vertex_tolerance(made, rec.tolerance(), rec.tolerance_is_maximum())?;
                batch.add_local_source(BatchEntity::Vertex(made), Entity::Vertex(vertex))?;
                for edge in fan {
                    let record = &edges[&edge];
                    let [a, b] = record.ends();
                    let ends = [
                        if a == vertex { made } else { batch.vertex(a)? },
                        if b == vertex { made } else { batch.vertex(b)? },
                    ];
                    copies.insert(edge, copy_edge(&mut batch, record, ends, edge)?);
                }
            }
            for (face, rows) in faces {
                let rows = rows
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|coedge| {
                                Ok(coedge.for_edge(match copies.get(&coedge.edge) {
                                    Some(&made) => made,
                                    None => batch.edge(coedge.edge)?,
                                }))
                            })
                            .collect::<Result<Vec<_>, OpError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let reference = batch.face(face)?;
                batch.set_face_loops(reference, rows)?;
            }
            let result = batch.materialize()?;
            let copies = copies
                .into_iter()
                .map(|(old, made)| Ok((old, result.edge(made)?)))
                .collect::<Result<Vec<_>, OpError>>()?;
            origins.remap(result.changes(), copies)?;
            origins.remap(operation.remove_unused()?.changes(), [])?;
        }
    })
}

/// The first vertex, in key order, whose edges are in more than one fan, with its fans.
fn shared_vertex(part: &Part) -> Result<Option<(VertexKey, Vec<Fan>)>, OpError> {
    // The edges each face's loop turns between at each vertex.
    let mut corners = HashMap::<VertexKey, Vec<(EdgeKey, EdgeKey)>>::new();
    for (_, rec) in part.faces() {
        for coedges in rec.loops() {
            for (i, a) in coedges.iter().enumerate() {
                let b = &coedges[(i + 1) % coedges.len()];
                let v = part.edge_record(a.edge_key())?.ends()[usize::from(!a.reversed)];
                corners
                    .entry(v)
                    .or_default()
                    .push((a.edge_key(), b.edge_key()));
            }
        }
    }
    let mut vertices = corners.keys().copied().collect::<Vec<_>>();
    vertices.sort();
    for v in vertices {
        let edges = part.vertex_edges(v)?.iter().copied().collect::<Vec<_>>();
        let index = |e: EdgeKey| edges.iter().position(|&x| x == e);
        let mut parent = (0..edges.len()).collect::<Vec<_>>();
        for &(a, b) in &corners[&v] {
            if let (Some(i), Some(j)) = (index(a), index(b)) {
                join(&mut parent, i, j);
            }
        }
        let mut fans: Vec<(usize, Fan)> = Vec::new();
        for (i, &e) in edges.iter().enumerate() {
            let r = root(&mut parent, i);
            match fans.iter_mut().find(|(k, _)| *k == r) {
                Some((_, fan)) => fan.push(e),
                None => fans.push((r, vec![e])),
            }
        }
        if fans.len() > 1 {
            return Ok(Some((v, fans.into_iter().map(|(_, fan)| fan).collect())));
        }
    }
    Ok(None)
}

fn copy_edge(
    batch: &mut Batch<'_>,
    rec: &golf_core::part::Edge,
    ends: [BatchRef<golf_core::part::Vertex>; 2],
    source: EdgeKey,
) -> Result<BatchRef<golf_core::part::Edge>, OpError> {
    let made =
        batch.add_placed_edge(&rec.owned_curve_local(), rec.range(), ends, rec.tolerance())?;
    batch.set_edge_tolerance(made, rec.tolerance(), rec.tolerance_is_maximum())?;
    batch.add_local_source(BatchEntity::Edge(made), Entity::Edge(source))?;
    Ok(made)
}

/// Angles about an edge closer than this, in radians, are along one tangent plane.
const TANGENT: f64 = 1e-9;

/// The step into each face that shows which way faces leaving an edge along one tangent plane
/// bend, as a share of the smallest face's size, or of 1 where that is smaller.
const STEP: f64 = 1e-5;

/// The length of the diagonal of the smallest face's box among `uses`, and at least 1.
fn smallest_face(part: &Part, uses: &[Use]) -> Result<f64, OpError> {
    let smallest = uses.iter().try_fold(f64::INFINITY, |least, &(f, _, _)| {
        let bounds = part.face(f)?.bounds_local()?;
        Ok::<_, OpError>(least.min((bounds.max - bounds.min).length()))
    })?;
    Ok(match smallest.is_finite() {
        true => smallest.max(1.),
        false => 1.,
    })
}

/// The uses of edge `e`, by face, loop and coedge, in pairs of neighbours round it that enclose a
/// solid between them; `None` where they do not alternate between enclosing one and not.
fn enclosing_pairs(
    part: &Part,
    e: EdgeKey,
    uses: &[Use],
) -> Result<Option<Vec<[Use; 2]>>, OpError> {
    let rec = part.edge_record(e)?;
    let (from, to) = rec.range();
    let middle = Umm((from.0 + to.0) / 2.);
    let at = rec.curve_local().point(middle);
    let Some(along) = rec
        .curve_local()
        .tangent(middle)
        .try_normalize_over(f64::MIN_POSITIVE)
    else {
        return Ok(None);
    };
    // For each use, the way its face leaves the edge, to the coedge's left about the face's
    // outward normal, and whether the solid is on the side turning anticlockwise about the edge.
    let mut ways = Vec::new();
    for &(f, l, c) in uses {
        let coedge = &part.face_record(f)?.loops()[l][c];
        let runs = if coedge.reversed { -along } else { along };
        let out = part.face(f)?.surface_normal_at_local(at)?;
        let Some(into) = out
            .cross(runs)
            .try_normalize_over(golf_spaces::rounding::of(1.))
        else {
            return Ok(None);
        };
        ways.push((into, along.cross(into).dot(out) < 0.));
    }
    let across = ways[0].0;
    let up = along.cross(across);
    // The angle about the edge from `across`, in [0, TAU), with angles just short of a turn as 0.
    let angle =
        |v: Vector3| match golf_spaces::real::atan2(v.dot(up), v.dot(across)).rem_euclid(TAU) {
            near_turn if near_turn >= TAU - TANGENT => 0.,
            angle => angle,
        };
    let leave = ways.iter().map(|w| angle(w.0)).collect::<Vec<_>>();
    let mut order = (0..uses.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| leave[a].total_cmp(&leave[b]));
    // A short step into each face from the edge, the same for every face so that their bends
    // compare.
    let step = STEP * smallest_face(part, uses)?;
    let landed = uses
        .iter()
        .zip(&ways)
        .map(|(&(f, _, _), &(into, _))| {
            let surface = part.face_record(f)?.surface_local();
            let local = surface.isometry.inverse_transform_point(at + into * step);
            let need = rec.tolerance().min(step * TANGENT);
            let uv = surface.geometry.project_for_or_within(
                &local,
                None,
                ProjectionRequest::Foot(need),
                0.,
            )?;
            Ok(surface.isometry * surface.geometry.point(uv))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    // Faces that leave along one tangent plane, or whose steps land within twice the edge's
    // tolerance of each other (their angles are then only as exact as the edge's place on each
    // surface, as where a cylinder touches a plane along a line), are ordered by the angle of the
    // point their step lands on, from the first of them round.
    let apart = 2. * rec.tolerance();
    let turned = |k: usize| leave[k] + (angle(landed[k] - at) - leave[k] + PI).rem_euclid(TAU) - PI;
    let tied = |a: usize, b: usize| {
        (leave[b] - leave[a]).rem_euclid(TAU) <= TANGENT
            || (landed[a] - landed[b]).length() <= apart
    };
    let surfaces = uses
        .iter()
        .map(|&(f, _, _)| Ok(part.face_record(f)?.surface_local()))
        .collect::<Result<Vec<_>, OpError>>()?;
    let n = order.len();
    // Starting after neighbours that are not tied, no group goes round past the end.
    if let Some(i) = (0..n).find(|&i| !tied(order[i], order[(i + 1) % n])) {
        order.rotate_left((i + 1) % n);
    }
    for group in order.chunk_by_mut(|&a, &b| tied(a, b)) {
        let first = turned(group[0]);
        let from_first = |k: usize| (turned(k) - first + PI).rem_euclid(TAU) - PI;
        group.sort_by(|&a, &b| from_first(a).total_cmp(&from_first(b)));
        // Of faces that lie on each other, as two copies of a cap facing apart, the one whose
        // solid is clockwise of it comes first: the other way round their solids would overlap.
        for coincident in group.chunk_by_mut(|&a, &b| surfaces[a].same_geometry(&surfaces[b])) {
            coincident.sort_by_key(|&k| ways[k].1);
        }
    }
    let keyed =
        |pairs: Vec<[usize; 2]>| pairs.into_iter().map(|[a, b]| [uses[a], uses[b]]).collect();
    if let Some(pairs) = alternating(&order, &ways) {
        return Ok(Some(keyed(pairs)));
    }
    // Each face passes within the edge's tolerance of the edge, so neighbours whose steps land
    // closer than twice that cannot be told apart, and the faces of each run of such neighbours
    // may go in any order that alternates between enclosing a solid and not. Of those orders, the
    // one that pairs the most uses of one face with each other is taken, keeping that face whole
    // across the edge; of those that pair as many, the one nearest the angles' order.
    let near = |a: usize, b: usize| (landed[a] - landed[b]).length() <= apart;
    // Starting after neighbours that can be told apart, no run goes round past the end.
    if let Some(i) = (0..n).find(|&i| !near(order[i], order[(i + 1) % n])) {
        order.rotate_left((i + 1) % n);
    }
    let runs = order.chunk_by(|&a, &b| near(a, b)).collect::<Vec<_>>();
    let whole = |pairs: &Vec<[usize; 2]>| {
        pairs
            .iter()
            .filter(|&&[a, b]| uses[a].0 == uses[b].0)
            .count()
    };
    let pairs = [true, false]
        .into_iter()
        .flat_map(|start| alternations(&runs, &ways, start))
        .filter_map(|taken| alternating(&taken, &ways));
    Ok(pairs.min_by_key(|p| std::cmp::Reverse(whole(p))).map(keyed))
}

/// Each order of the faces of `runs`, run by run, that alternates between enclosing a solid and
/// not, starting with one whose solid is anticlockwise of it where `solid`. Orders are listed by
/// the first place where they differ, the face earlier in its run first.
fn alternations(runs: &[&[usize]], ways: &[(Vector3, bool)], solid: bool) -> Vec<Vec<usize>> {
    let Some((run, rest)) = runs.split_first() else {
        return vec![Vec::new()];
    };
    within(run, ways, solid)
        .into_iter()
        .flat_map(|head| {
            let next = solid ^ (head.len() % 2 == 1);
            alternations(rest, ways, next)
                .into_iter()
                .map(move |tail| [head.as_slice(), &tail].concat())
        })
        .collect()
}

/// Each order of the faces of `run` that alternates between enclosing a solid and not, starting
/// as [`alternations`] does, listed as it lists them.
fn within(run: &[usize], ways: &[(Vector3, bool)], solid: bool) -> Vec<Vec<usize>> {
    if run.is_empty() {
        return vec![Vec::new()];
    }
    run.iter()
        .enumerate()
        .filter(|&(_, &k)| ways[k].1 == solid)
        .flat_map(|(i, &k)| {
            let left = [&run[..i], &run[i + 1..]].concat();
            within(&left, ways, !solid)
                .into_iter()
                .map(move |tail| [&[k][..], &tail].concat())
        })
        .collect()
}

/// The neighbours in `order` round an edge, by their place in `ways`, in pairs that enclose a
/// solid; `None` where they do not alternate between enclosing one and not.
fn alternating(order: &[usize], ways: &[(Vector3, bool)]) -> Option<Vec<[usize; 2]>> {
    // Each use whose solid is anticlockwise of it is paired with the next.
    let first = usize::from(!ways[order[0]].1);
    let n = order.len();
    let pairs = (0..n / 2)
        .map(|k| [order[(first + 2 * k) % n], order[(first + 2 * k + 1) % n]])
        .collect::<Vec<_>>();
    pairs
        .iter()
        .all(|&[a, b]| ways[a].1 && !ways[b].1)
        .then_some(pairs)
}

/// A shell for each set of faces joined by edges: a shell whose faces are such a set is kept, with
/// its kind, the others removed, and a shell made for each set left, in the order of its first
/// face. A part with one shell has an outer one; otherwise a new shell's kind is from nesting.
/// Sheets' shells and their faces are left as they are, and an edge with one face joins nothing.
pub(crate) fn shells(operation: &mut Operation) -> Result<golf_core::part::ChangeMap, OpError> {
    shells_with_groups(operation, None)
}

pub(crate) fn shells_with_groups(
    operation: &mut Operation,
    groups_by_face: Option<(
        &crate::boolean::body_groups::Groups,
        &HashMap<FaceKey, crate::boolean::body_groups::FaceOrigin>,
    )>,
) -> Result<golf_core::part::ChangeMap, OpError> {
    operation.step(|operation| {
        let edit = operation.part()?;
        let mut on_sheets = HashSet::new();
        for (_, sheet) in edit.sheets() {
            on_sheets.extend(edit.shell_record(sheet.shell)?.face_keys());
        }
        let faces = edit
            .faces()
            .map(|(f, _)| f)
            .filter(|f| !on_sheets.contains(f))
            .collect::<Vec<_>>();
        let index = faces
            .iter()
            .enumerate()
            .map(|(i, &f)| (f, i))
            .collect::<HashMap<_, _>>();
        let mut parent = (0..faces.len()).collect::<Vec<_>>();
        for (i, &f) in faces.iter().enumerate() {
            for e in edit.face(f)?.edges()?.iter().copied() {
                for g in edit.edge_faces(e)? {
                    if let Some(&j) = index.get(g) {
                        join(&mut parent, i, j);
                    }
                }
            }
        }
        let mut sets = BTreeMap::<usize, Vec<FaceKey>>::new();
        for (i, &f) in faces.iter().enumerate() {
            let r = root(&mut parent, i);
            sets.entry(r).or_default().push(f);
        }
        let mut sets = sets.into_values().collect::<Vec<_>>();
        let mut kept = Vec::new();
        let old = edit
            .shells()
            .filter(|(s, shell)| {
                matches!(shell.contents(), golf_core::part::ShellContents::Faces(_))
                    && edit.shell_sheet(*s).is_ok_and(|sheet| sheet.is_none())
            })
            .map(|(s, rec)| {
                let mut faces = rec.face_keys().collect::<Vec<_>>();
                faces.sort();
                (s, faces)
            })
            .collect::<Vec<_>>();
        let mut removed = Vec::new();
        let old_count = old.len();
        for (s, faces) in old {
            let same = sets.iter().position(|set| {
                let mut sorted = set.clone();
                sorted.sort();
                sorted == faces
            });
            match same {
                Some(i) => {
                    sets.remove(i);
                    kept.push(s);
                }
                None => removed.push(s),
            }
        }
        let kinds = match old_count - removed.len() + sets.len() {
            1 => vec![ShellKind::Outer; sets.len()],
            _ => sets
                .iter()
                .map(|set| {
                    golf_core::geometry::nesting_of_faces(edit.view(), set, BASE_TOLERANCE)
                        .map_err(OpError::from)
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        let mut roles = kept
            .iter()
            .map(|&key| {
                Ok((
                    key,
                    match edit.shell_kind(key)? {
                        Some(role) => role,
                        None => golf_core::geometry::nesting_of_faces(
                            edit.view(),
                            &edit.shell_record(key)?.face_keys().collect::<Vec<_>>(),
                            BASE_TOLERANCE,
                        )?,
                    },
                ))
            })
            .collect::<Result<Vec<_>, OpError>>()?;
        let mut batch = operation.batch()?;
        let mut added = Vec::new();
        for (set, kind) in sets.into_iter().zip(kinds) {
            let refs = set
                .into_iter()
                .map(|key| batch.face(key))
                .collect::<Result<_, _>>()?;
            added.push((batch.add_shell(refs)?, kind));
        }
        let installed = batch.materialize()?;
        let mut changes = installed.changes().clone();
        for (shell, kind) in added {
            roles.push((installed.shell(shell)?, kind));
        }
        roles.sort_unstable_by_key(|(key, _)| *key);
        let part = operation.part()?;
        let groups = golf_core::geometry::grouped_with_roles(part.view(), roles, BASE_TOLERANCE)?;
        let mut results = Vec::new();
        let mut uses = BTreeMap::<_, usize>::new();
        let current_bodies: HashMap<_, _> = part
            .bodies()
            .map(|(key, body)| (body.first_key.unwrap_or(key), key))
            .collect();
        for group in groups {
            let (owners, inputs) = if let Some((membership, by_face)) = groups_by_face {
                let mut ids = BTreeSet::new();
                let mut contributing = BTreeSet::new();
                let mut defaults = Vec::new();
                for &shell in &group {
                    for face in part.shell_record(shell)?.face_keys() {
                        let origin = by_face
                            .get(&face)
                            .ok_or(OpError::Invalid("Boolean result face has no input group"))?;
                        ids.insert(origin.group);
                        contributing.extend(origin.target);
                        if !origin.explicit {
                            defaults.push((face, origin.default_colour));
                        }
                    }
                }
                let members = ids
                    .iter()
                    .map(|id| &membership.members[*id])
                    .collect::<Vec<_>>();
                let owners = members
                    .iter()
                    .flat_map(|group| &group[0])
                    .filter(|member| {
                        contributing.is_empty() || contributing.contains(&member.first)
                    })
                    .filter_map(|member| current_bodies.get(&member.first.body()?).copied())
                    .collect::<Vec<_>>();
                let lists = [0, 1].map(|side| {
                    members
                        .iter()
                        .flat_map(|group| &group[side])
                        .flat_map(|m| m.sources.iter().cloned())
                        .collect::<Vec<_>>()
                });
                let colour = [0, 1]
                    .into_iter()
                    .flat_map(|side| members.iter().flat_map(move |group| &group[side]))
                    .find(|m| contributing.is_empty() || contributing.contains(&m.first))
                    .and_then(|m| m.colour);
                let effective = colour.or(part.colour());
                defaults.retain(|(_, c)| c.is_some() && *c != effective);
                (owners, Some((lists, colour, defaults)))
            } else {
                let mut owners = BTreeSet::new();
                for &shell in &group {
                    for face in part.shell_record(shell)?.face_keys() {
                        for &old_shell in part.face_shells(face)? {
                            owners.extend(part.shell_body(old_shell)?);
                        }
                    }
                }
                (owners.into_iter().collect(), None)
            };
            for owner in &owners {
                *uses.entry(*owner).or_default() += 1;
            }
            results.push((group, owners, inputs));
        }
        let previous = part
            .bodies()
            .filter(|(_, body)| {
                part.shell_record(body.bounding)
                    .is_ok_and(|s| matches!(s.contents(), golf_core::part::ShellContents::Faces(_)))
            })
            .map(|(key, body)| (key, body.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut retained = BTreeSet::new();
        let mut batch = operation.batch()?;
        let mut recorded = Vec::new();
        for (group, owners, inputs) in results {
            let (&first, rest) = group
                .split_first()
                .ok_or(OpError::Invalid("empty shell group"))?;
            let owner = owners.first().copied();
            if let Some((_, _, defaults)) = &inputs {
                for &(key, colour) in defaults {
                    let face = batch.face(key)?;
                    batch.set_face_colour(face, colour)?;
                }
            }
            if let Some(key) = owner
                && owners.len() == 1
                && previous[&key].bounding == first
                && previous[&key].voids.as_ref() == rest
                && uses[&key] == 1
            {
                retained.insert(key);
                if let Some((lists, _, _)) = inputs {
                    recorded.push((batch.body(key)?, lists));
                }
                continue;
            }
            let bounding = batch.shell(first)?;
            let voids = rest
                .iter()
                .map(|&key| batch.shell(key))
                .collect::<Result<_, _>>()?;
            let body = if let Some(key) = owner.filter(|key| uses[key] == 1) {
                retained.insert(key);
                let body = batch.body(key)?;
                batch.set_body_shells(body, bounding, voids)?;
                body
            } else {
                batch.add_body(
                    bounding,
                    voids,
                    inputs
                        .as_ref()
                        .map(|(_, colour, _)| *colour)
                        .unwrap_or_else(|| owner.and_then(|key| previous[&key].colour)),
                )?
            };
            let boolean = inputs.is_some();
            if let Some((lists, _, _)) = inputs {
                recorded.push((body, lists));
            }
            for key in owners {
                // A Boolean's bodies record what they continue from their inputs below; elsewhere
                // a body made of another's shells is a piece of it or joins it with others.
                match boolean {
                    true => batch.add_local_source(BatchEntity::Body(body), Entity::Body(key))?,
                    false => {
                        batch.add_local_continuation(BatchEntity::Body(body), Entity::Body(key))?
                    }
                }
            }
        }
        for key in previous.keys().filter(|key| !retained.contains(key)) {
            let body = batch.body(*key)?;
            batch.remove_body(body)?;
        }
        for key in removed {
            let shell = batch.shell(key)?;
            batch.remove_shell(shell)?;
        }
        let installed = batch.materialize()?;
        changes.then(installed.changes())?;
        for (body, [targets, tools]) in recorded {
            operation.record_body_sources(installed.body(body)?, &targets, &tools)?;
        }
        Ok(changes)
    })
}

pub(crate) fn keep_pcurves<L: Copy + PartialEq>(
    mut loops: Vec<Vec<Coedge<L>>>,
    before: &[Vec<Coedge<L>>],
) -> Vec<Vec<Coedge<L>>> {
    for c in loops.iter_mut().flatten() {
        if c.pcurve.is_none() {
            c.set_pcurve(
                before
                    .iter()
                    .flatten()
                    .find(|b| b.edge == c.edge)
                    .and_then(|b| b.pcurve.clone()),
            );
        }
    }
    loops
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of one shell of two triangles in the plane z = 0 that meet only at the origin, so
    /// each edge has one face.
    fn triangles_meeting_at_a_corner() -> Part {
        let mut operation = Operation::construction().expect("an operation");
        let mut batch = operation.batch().expect("a batch");
        let plane = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        );
        let mut loops = Vec::new();
        let mut assembly = Assembler::new(&mut batch, BASE_TOLERANCE);
        for corners in [
            [(0., 0.), (1., 0.), (1., 1.)],
            [(0., 0.), (-1., 0.), (-1., -1.)],
        ] {
            let points = corners.map(|(x, y)| Point3::new(x, y, 0.));
            let coedges = (0..3)
                .map(|i| {
                    let (line, placed) =
                        golf_core::geometry::Line::between(&points[i], &points[(i + 1) % 3])
                            .expect("distinct ends");
                    let to = line.length();
                    let curve = SpaceCurve::free(
                        golf_core::geometry::Curve::Line(line),
                        golf_spaces::Rigid::new(placed).expect("rigid"),
                    );
                    assembly.coedge(&Run {
                        curve: Arc::new(curve),
                        from: 0.,
                        to,
                        pcurve: None,
                        source: None,
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .expect("the triangle's sides");
            loops.push(
                assembly
                    .exact_pcurves(plane.borrowed(), vec![coedges])
                    .expect("pcurves on the plane"),
            );
        }
        let faces = loops
            .into_iter()
            .map(|l| batch.add_placed_face(&plane, true, l, BASE_TOLERANCE))
            .collect::<Result<Vec<_>, _>>()
            .expect("the triangles");
        let shell = batch.add_shell(faces).expect("a shell");
        batch.add_sheet(shell, None).expect("a sheet");
        batch.materialize().expect("the sheet");
        operation.commit().expect("the part").0
    }

    #[test]
    fn saturated_cells_still_visit_the_adjacent_representable_cell() {
        for (cell, expected) in [
            (i64::MIN, vec![i64::MIN, i64::MIN + 1]),
            (i64::MAX, vec![i64::MAX - 1, i64::MAX]),
            (0, vec![-1, 0, 1]),
        ] {
            assert_eq!(adjacent_cells(cell).collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn a_construction_merge_records_the_edge_and_vertex_displacements() {
        let mut op = Operation::construction().expect("a construction");
        let mut batch = op.batch().expect("a batch");
        let mut assembly = Assembler::new(&mut batch, BASE_TOLERANCE);
        let gap = BASE_TOLERANCE * 5.;
        let run = |y| {
            let (line, placed) = golf_core::geometry::Line::between(
                &Point3::new(0., y, 0.),
                &Point3::new(1., y, 0.),
            )
            .expect("unit line");
            Run {
                curve: Arc::new(SpaceCurve::free(
                    golf_core::geometry::Curve::Line(line),
                    golf_spaces::Rigid::new(placed).expect("rigid line"),
                )),
                from: 0.,
                to: 1.,
                pcurve: None,
                source: None,
            }
        };
        let first = assembly.coedge(&run(0.)).expect("first edge");
        let second = assembly.coedge(&run(gap)).expect("second edge");
        assert_eq!(first.edge, second.edge);
        batch.materialize().expect("record merge");
        let part = op.part().expect("working part");
        assert_eq!(part.edges().count(), 1);
        assert_eq!(part.vertices().count(), 2);
        assert!(part.edges().all(|(_, e)| e.tolerance() >= gap));
        assert!(part.vertices().all(|(_, v)| v.tolerance() >= gap));
    }

    #[test]
    fn a_sheet_s_faces_meeting_only_at_a_vertex_each_get_their_own_vertex() {
        let mut part = triangles_meeting_at_a_corner();
        assert_eq!(part.vertices().count(), 5);
        part.edit(|op| part_shared_vertices(op, &mut crate::boolean::EdgeOrigins::default()))
            .expect("the vertex is parted");
        assert_eq!(part.vertices().count(), 6);
        assert_eq!(part.edges().count(), 6);
        assert_eq!(part.sheets().count(), 1);
        for (e, _) in part.edges() {
            assert_eq!(part.edge_faces(e).expect("an edge").iter().count(), 1);
        }
        for (_, face) in part.faces() {
            let vertices = face
                .edges_uncached()
                .into_iter()
                .flat_map(|e| part.edge_record(e).expect("an edge").ends())
                .collect::<BTreeSet<_>>();
            assert_eq!(vertices.len(), 3, "each triangle has its own corners");
        }
    }

    #[test]
    fn two_bent_caps_on_each_other_pair_each_face_with_the_one_that_closes_its_solid() {
        // The edge from (0, 0, 0) to (0, 1, 0) has four faces, two copies of a bent sheet facing
        // apart: the unit square at z = 0 and x >= 0 facing up and facing down, and the unit
        // square at x = 0 and z >= 0 facing -x and facing +x. The solid where x > 0 and z > 0 is
        // closed by the faces facing down and -x, the solid around the rest by the others.
        let mut operation = Operation::construction().expect("an operation");
        let mut batch = operation.batch().expect("a batch");
        let flat = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        );
        let upright = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::new(
                golf_core::geometry::isometry_from_axes(Point3::ZERO, -Vector3::X, Vector3::Y)
                    .expect("orthogonal axes"),
            )
            .expect("rigid"),
        );
        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        // Each face's corners run anticlockwise about its outward normal.
        let faces = [
            (
                &flat,
                true,
                [p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.)],
            ),
            (
                &flat,
                false,
                [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            ),
            (
                &upright,
                true,
                [p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)],
            ),
            (
                &upright,
                false,
                [p(0., 0., 0.), p(0., 1., 0.), p(0., 1., 1.), p(0., 0., 1.)],
            ),
        ];
        let mut made = Vec::new();
        {
            let mut assembly = Assembler::new(&mut batch, BASE_TOLERANCE);
            for (surface, same_sense, corners) in &faces {
                let coedges = (0..4)
                    .map(|i| {
                        let (line, placed) =
                            golf_core::geometry::Line::between(&corners[i], &corners[(i + 1) % 4])
                                .expect("distinct ends");
                        let to = line.length();
                        let curve = SpaceCurve::free(
                            golf_core::geometry::Curve::Line(line),
                            golf_spaces::Rigid::new(placed).expect("rigid"),
                        );
                        assembly.coedge(&Run {
                            curve: Arc::new(curve),
                            from: 0.,
                            to,
                            pcurve: None,
                            source: None,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .expect("the square's sides");
                let loops = assembly
                    .exact_pcurves(surface.borrowed(), vec![coedges])
                    .expect("pcurves on the plane");
                made.push((surface, *same_sense, loops));
            }
        }
        let faces = made
            .into_iter()
            .map(|(surface, same_sense, l)| {
                batch.add_placed_face(surface, same_sense, l, BASE_TOLERANCE)
            })
            .collect::<Result<Vec<_>, _>>()
            .expect("the squares");
        let shell = batch.add_shell(faces.clone()).expect("a shell");
        batch.add_sheet(shell, None).expect("a sheet");
        let result = batch.materialize().expect("the faces");
        let faces = faces
            .into_iter()
            .map(|f| result.face(f))
            .collect::<Result<Vec<_>, _>>()
            .expect("the faces' keys");
        let part = operation.commit().expect("the part").0;
        let bound = golf_spaces::rounding::of(1.);
        let shared = |p: &Point3| p.x.abs() <= bound && p.z.abs() <= bound;
        let (edge, _) = part
            .edges()
            .find(|(_, e)| {
                e.ends()
                    .iter()
                    .all(|&v| shared(&part.vertex(v).expect("an end").point_local()))
            })
            .expect("the shared edge");
        let uses = part
            .faces()
            .flat_map(|(f, rec)| {
                rec.loops()[0]
                    .iter()
                    .enumerate()
                    .filter_map(move |(i, c)| (c.edge_key() == edge).then_some((f, 0, i)))
            })
            .collect::<Vec<_>>();
        assert_eq!(uses.len(), 4);
        let [up, down, inward, outward] = faces[..] else {
            panic!("four faces")
        };
        let mut expected = vec![[down, inward], [up, outward]]
            .into_iter()
            .map(|mut pair| {
                pair.sort();
                pair
            })
            .collect::<Vec<_>>();
        expected.sort();
        // The copies of each square lie on each other, so their angles tie; the pairs do not
        // depend on the order of the uses.
        let reversed = uses.iter().rev().copied().collect::<Vec<_>>();
        for uses in [uses, reversed] {
            let mut pairs = enclosing_pairs(&part, edge, &uses)
                .expect("face uses")
                .expect("the uses alternate")
                .into_iter()
                .map(|[a, b]| {
                    let mut pair = [a.0, b.0];
                    pair.sort();
                    pair
                })
                .collect::<Vec<_>>();
            pairs.sort();
            assert_eq!(pairs, expected, "uses {uses:?}");
        }
    }

    #[test]
    fn shells_leave_a_sheet_as_it_is_even_where_its_faces_share_no_edge() {
        let mut part = triangles_meeting_at_a_corner();
        let before = part.shells().map(|(k, _)| k).collect::<Vec<_>>();
        part.edit(shells).expect("the shells are made");
        assert_eq!(part.bodies().count(), 0);
        assert_eq!(part.sheets().count(), 1);
        assert_eq!(part.shells().map(|(k, _)| k).collect::<Vec<_>>(), before);
    }

    #[test]
    fn pairing_needs_a_resolvable_direction_into_each_face() {
        let pairs = |tilt: f64| {
            let mut body = crate::cuboid(1., 1., 1.).expect("unit cube").0;
            let (face, rec) = body
                .faces()
                .find(|(_, f)| {
                    f.loops()
                        .iter()
                        .flatten()
                        .all(|c| c.edge.vertex_positions_local().iter().all(|p| p.z == 0.))
                })
                .expect("bottom face");
            let edge = rec.loops()[0][0].edge_key();
            let along = body
                .edge_record(edge)
                .expect("bottom edge")
                .curve_local()
                .tangent(Umm(0.))
                .normalize();
            body.edit(|op| -> Result<(), golf_core::part::OperationError> {
                let rec = op.part()?.face_record(face)?.clone();
                let mut batch = op.batch()?;
                let shape = batch.add_surface(rec.surface.pointer.clone())?;
                let f = batch.face(face)?;
                let normal = (along + Vector3::Z * tilt).normalize();
                let placed = golf_core::geometry::isometry_from_axes(
                    rec.placement_local.translation(),
                    normal,
                    along.cross(Vector3::Z),
                )
                .expect("orthogonal axes");
                batch.set_face_surface(f, shape, placed, rec.same_sense)?;
                batch.materialize().map(|_| ())
            })
            .expect("tilted support");
            let uses = body
                .faces()
                .flat_map(|(f, rec)| {
                    rec.loops()[0]
                        .iter()
                        .enumerate()
                        .filter_map(move |(i, c)| (c.edge_key() == edge).then_some((f, 0, i)))
                })
                .collect::<Vec<_>>();
            enclosing_pairs(&body, edge, &uses)
                .expect("face uses")
                .map(|p| p.len())
        };
        assert_eq!(pairs(0.5e-12), None);
        assert_eq!(pairs(2e-12), Some(1));
    }

    /// A run along a unit length of a flat spiral `d·u + (1 + 0.1·u)·(cos u, sin u, 0)`, through an
    /// identity map, on its own allocation. Its bounds are estimated, as a mapped curve's are.
    fn mapped_spiral(d: Vector3) -> Run {
        let spiral = golf_core::geometry::Spiral::new(
            d,
            Vector3::X,
            Vector3::Y,
            Vector3::X * 0.1,
            Vector3::Y * 0.1,
            1.,
            1.,
        )
        .expect("a growing spiral");
        let identity = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                .expect("linear knots"),
            [0., 1.].map(golf_spaces::Vector1::new).to_vec(),
            None,
        )
        .expect("an identity map");
        let mapped =
            golf_core::geometry::Mapped::new(golf_core::geometry::Curve::Spiral(spiral), identity)
                .expect("a mapped spiral");
        Run {
            curve: Arc::new(SpaceCurve::free(
                golf_core::geometry::Curve::Mapped(mapped),
                golf_spaces::Rigid::IDENTITY,
            )),
            from: 0.,
            to: 1.,
            pcurve: None,
            source: None,
        }
    }

    /// Whether two runs along the same points on separate allocations get one edge, in construction
    /// and in explicit sewing.
    fn shared(run: impl Fn() -> Run) -> [bool; 2] {
        let mut operation = Operation::construction().expect("a construction");
        let mut batch = operation.batch().expect("a batch");
        [false, true].map(|sewing| {
            let mut assembly = match sewing {
                false => Assembler::new(&mut batch, BASE_TOLERANCE),
                true => Assembler::sewing(&mut batch, BASE_TOLERANCE),
            };
            let first = assembly.coedge(&run()).expect("the first run's edge");
            let second = assembly.coedge(&run()).expect("the second run's edge");
            first.edge == second.edge
        })
    }

    /// The spiral's tangent vanishes at its start, `d + 0.1·x + y = 0`, so no search settles on the
    /// parameter of that point.
    const CUSP: Vector3 = Vector3::new(-0.1, -1., 0.);

    #[test]
    fn runs_whose_distance_cannot_be_measured_get_their_own_edges() {
        let (first, second) = (mapped_spiral(CUSP), mapped_spiral(CUSP));
        assert_eq!(first.curve.tangent(Umm(0.)), Vector3::ZERO);
        assert!(matches!(
            crate::curves::agreement(&first, &second, false, BASE_TOLERANCE * MERGE_FACTOR),
            crate::curves::EdgeAgreement::Estimated
        ));
        assert_eq!(
            crate::curves::apart(
                (first.curve.borrowed(), (Umm(0.), Umm(1.))),
                (second.curve.borrowed(), (Umm(0.), Umm(1.))),
            ),
            None
        );
        assert_eq!(shared(|| mapped_spiral(CUSP)), [false, false]);
    }

    #[test]
    fn measured_estimated_runs_share_an_edge_only_in_construction() {
        let (first, second) = (mapped_spiral(Vector3::ZERO), mapped_spiral(Vector3::ZERO));
        assert!(matches!(
            crate::curves::agreement(&first, &second, false, BASE_TOLERANCE * MERGE_FACTOR),
            crate::curves::EdgeAgreement::Estimated
        ));
        let gap = crate::curves::apart(
            (first.curve.borrowed(), (Umm(0.), Umm(1.))),
            (second.curve.borrowed(), (Umm(0.), Umm(1.))),
        )
        .expect("the spiral's points project");
        assert!(gap <= BASE_TOLERANCE, "{gap}");
        assert_eq!(shared(|| mapped_spiral(Vector3::ZERO)), [true, false]);
    }

    #[test]
    fn exact_pcurves_falls_back_to_range_fit_when_whole_curve_leaves_surface() {
        const POINT_ROUNDING: f64 = 1e-12;
        let mut operation =
            Operation::new(golf_core::part::Part::new().expect("new stream")).expect("idle");
        let mut batch = operation.batch().expect("batch");
        let mut assembly = Assembler::new(&mut batch, BASE_TOLERANCE);
        // A line along a cone's generator passing through its apex: the whole curve switches
        // azimuth by π at the apex (so whole-curve `exact_pcurve` returns `None`), while the trim
        // `[3, 4]` lies cleanly on one generator (so `exact_pcurve_range` succeeds).
        let cone = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Cone(
                golf_core::geometry::Cone::new(1., std::f64::consts::FRAC_PI_4)
                    .expect("valid cone"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, placed) = golf_core::geometry::Line::between(
            &Point3::new(-1., 0., -2.),
            &Point3::new(3., 0., 2.),
        )
        .expect("distinct ends");
        let span = line.length();
        let from = 0.75 * span;
        let to = span;
        let curve = Arc::new(SpaceCurve::free(
            golf_core::geometry::Curve::Line(line),
            golf_spaces::Rigid::new(placed).expect("rigid"),
        ));
        let coedge = assembly
            .coedge(&Run {
                curve: curve.clone(),
                from,
                to,
                pcurve: None,
                source: None,
            })
            .expect("coedge over upper generator");
        let loops = assembly
            .exact_pcurves(cone.borrowed(), vec![vec![coedge]])
            .expect("exact pcurves range fallback");
        let pcurve = loops[0][0]
            .pcurve
            .as_ref()
            .expect("range fallback fitted the upper generator");
        assert_eq!(pcurve.origin(), from);
        assert!(pcurve.defined_over((Umm(from), Umm(to))));
        let mid = Umm((from + to) / 2.);
        let raised = cone.isometry * cone.geometry.point(pcurve.point(mid));
        assert!((raised - curve.point(mid)).length() <= POINT_ROUNDING);
    }

    #[test]
    fn a_body_whose_faces_fall_apart_leads_to_each_body_they_make() {
        // A cube cut in two by a slab across it: two bodies with the same placement.
        let mut part = crate::cuboid(4., 4., 4.).expect("a cube").0;
        let mut slab = crate::cuboid(1., 8., 8.).expect("a slab").0;
        slab.edit(|operation| {
            operation.move_by(&golf_spaces::Isometry3::translation(1.5, -2., -2.))
        })
        .expect("the slab moves");
        crate::boolean(&mut part, &slab, crate::BooleanOp::Cut).expect("two pieces");
        let [(first, first_shell), (second, second_shell)]: [_; 2] = part
            .bodies()
            .map(|(key, body)| (key, body.bounding))
            .collect::<Vec<_>>()
            .try_into()
            .expect("two bodies");
        let before = golf_core::part::TrackedId {
            issuer: part.key(),
            id: part.stable_id(first).expect("the body is tracked"),
        };
        // One body takes both pieces' faces; regrouping makes a body of each piece again.
        part.edit(|operation| {
            let edit = operation.part()?;
            let faces = [first_shell, second_shell]
                .iter()
                .map(|&shell| Ok(edit.shell_record(shell)?.face_keys().collect::<Vec<_>>()))
                .collect::<Result<Vec<_>, OpError>>()?
                .concat();
            let mut batch = operation.batch()?;
            let faces = faces
                .into_iter()
                .map(|face| batch.face(face))
                .collect::<Result<Vec<_>, _>>()?;
            let shell = batch.shell(first_shell)?;
            batch.set_shell_faces(shell, faces)?;
            let body = batch.body(second)?;
            batch.remove_body(body)?;
            let shell = batch.shell(second_shell)?;
            batch.remove_shell(shell)?;
            batch.materialize()?;
            shells(operation)?;
            Ok::<_, OpError>(())
        })
        .expect("the pieces regroup");
        let bodies = part.bodies().map(|(key, _)| key).collect::<Vec<_>>();
        assert_eq!(bodies.len(), 2);
        assert_eq!(
            part.resolve(before).expect("the body leads to both"),
            bodies
        );
    }
}
