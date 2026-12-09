/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Building a [`Model`] from the nodes of an [`XtFile`].

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::sync::OnceLock;

use crate::file::NodeRef;
use crate::file::XtFile;
use crate::model::AssemblyId;
use crate::model::BodyId;
use crate::model::CurveId;
use crate::model::DEFAULT_PRECISION;
use crate::model::EdgeId;
use crate::model::FaceId;
use crate::model::FinId;
use crate::model::InstanceId;
use crate::model::Issue;
use crate::model::IssueKind;
use crate::model::LoopId;
use crate::model::Model;
use crate::model::PointId;
use crate::model::RegionId;
use crate::model::Sense;
use crate::model::ShellId;
use crate::model::SurfaceId;
use crate::model::TransformId;
use crate::model::VertexId;
use crate::model::geometry::*;
use crate::model::nurbs::Knots;
use crate::model::nurbs::NurbsCurve;
use crate::model::nurbs::NurbsError;
use crate::model::nurbs::NurbsSurface;
use crate::model::topology::*;
use crate::model::vec::Vec3;
use crate::value::Array;
use crate::value::Value;

const CURVE_TYPES: [&str; 8] = [
    "LINE",
    "CIRCLE",
    "ELLIPSE",
    "INTERSECTION",
    "TRIMMED_CURVE",
    "PE_CURVE",
    "B_CURVE",
    "SP_CURVE",
];
const SURFACE_TYPES: [&str; 12] = [
    "PLANE",
    "CYLINDER",
    "CONE",
    "SPHERE",
    "TORUS",
    "BLENDED_EDGE",
    "BLEND_BOUND",
    "OFFSET_SURF",
    "SWEPT_SURF",
    "SPUN_SURF",
    "PE_SURF",
    "B_SURFACE",
];
/// The node classes of curve and surface pointers.
const CURVE_CLASS: u16 = 1008;
const SURFACE_CLASS: u16 = 1006;

pub(crate) fn build(file: &XtFile) -> Model<'_> {
    let mut b = Builder {
        file,
        issues: Vec::new(),
    };
    let (curve_nodes, surface_nodes) = b.geometry_nodes();
    let points = b.all("POINT", |b, n| b.point(n));
    let transforms = b.all("TRANSFORM", |b, n| b.transform(n));
    let curves: BTreeMap<u32, Curve> = curve_nodes
        .into_iter()
        .filter_map(|n| Some((n.index(), b.curve(n)?)))
        .collect();
    let surfaces: BTreeMap<u32, Surface> = surface_nodes
        .into_iter()
        .filter_map(|n| Some((n.index(), b.surface(n)?)))
        .collect();
    let fins = b.all("FIN", |b, n| b.fin(n));
    let loops = b.all("LOOP", |b, n| b.loop_(n, &fins));
    let faces = b.all("FACE", |b, n| b.face(n));
    for face in faces.values() {
        if let Some(surface) = face.surface
            && !surfaces.contains_key(&surface.0)
        {
            b.issue(
                IssueKind::BadGeometry,
                face.id.0,
                format!("FACE {}: surface {} is unusable", face.id.0, surface.0),
            );
        }
    }
    let mut edges = b.all("EDGE", |b, n| b.edge(n, &fins));
    let mut vertices = b.all("VERTEX", |b, n| b.vertex(n, &points));
    let shells = b.all("SHELL", |b, n| b.shell(n));
    let regions = b.all("REGION", |b, n| b.region(n));
    let instances = b.all("INSTANCE", |b, n| b.instance(n));
    let assemblies = b.all("ASSEMBLY", |b, n| b.assembly(n));
    let mut bodies = b.all("BODY", |b, n| b.body(n));
    b.link_vertices(&fins, &mut edges, &mut vertices);
    b.check_rings(&loops, &fins);
    for body in bodies.values_mut() {
        b.body_contents(body, &regions, &shells, &faces, &loops, &fins, &edges);
    }
    let (parts, partition) = b.parts();
    let precision = parts
        .iter()
        .find_map(|&p| match p {
            Part::Body(id) => bodies.get(&id.0)?.res_linear,
            Part::Assembly(id) => assemblies.get(&id.0)?.res_linear,
        })
        .filter(|&p| p > 0.0)
        .unwrap_or(DEFAULT_PRECISION);
    let charts = curves
        .values()
        .filter(|c| matches!(c.kind, CurveKind::Intersection(_)))
        .map(|c| (c.id.0, OnceLock::new()))
        .collect();
    let blends = surfaces
        .values()
        .filter(|s| matches!(s.kind, SurfaceKind::BlendedEdge(_)))
        .map(|s| (s.id.0, OnceLock::new()))
        .collect();
    let mut model = Model {
        file,
        bodies,
        regions,
        shells,
        faces,
        loops,
        fins,
        edges,
        vertices,
        assemblies,
        instances,
        transforms,
        points,
        curves,
        surfaces,
        parts,
        partition,
        issues: b.issues,
        charts,
        blends,
        precision,
    };
    model.resolve_ring_trims();
    model
}

struct Builder<'a> {
    file: &'a XtFile,
    issues: Vec<Issue>,
}

impl<'a> Builder<'a> {
    fn issue(&mut self, kind: IssueKind, index: u32, message: impl Into<String>) {
        self.issues.push(Issue {
            kind,
            index,
            message: message.into(),
        });
    }

    /// Builds one entity from every node of a type, keyed by index; nodes `build` refuses are
    /// left out.
    fn all<T>(
        &mut self,
        type_name: &str,
        mut build: impl FnMut(&mut Self, NodeRef<'a>) -> Option<T>,
    ) -> BTreeMap<u32, T> {
        let file = self.file;
        file.nodes_named(type_name)
            .filter_map(|n| Some((n.index(), build(self, n)?)))
            .collect()
    }

    /// The nodes that are curves and surfaces: those of the known types, and those of other
    /// types that a curve or surface pointer reaches.
    fn geometry_nodes(&mut self) -> (Vec<NodeRef<'a>>, Vec<NodeRef<'a>>) {
        let file = self.file;
        let mut curves: BTreeMap<u32, NodeRef<'a>> = BTreeMap::new();
        let mut surfaces: BTreeMap<u32, NodeRef<'a>> = BTreeMap::new();
        for node in file.nodes() {
            let name = node.type_name();
            if CURVE_TYPES.contains(&name) {
                curves.insert(node.index(), node);
            } else if SURFACE_TYPES.contains(&name) {
                surfaces.insert(node.index(), node);
            }
        }
        for node in file.nodes() {
            for (field, value) in node.fields() {
                let class = field.class;
                if class != CURVE_CLASS && class != SURFACE_CLASS {
                    continue;
                }
                let targets: &[u32] = match value {
                    Value::Pointer(p) => std::slice::from_ref(p),
                    Value::Array(Array::Pointers(p)) => p,
                    _ => &[],
                };
                for target in targets.iter().filter_map(|&t| file.node(t)) {
                    let name = target.type_name();
                    if CURVE_TYPES.contains(&name) || SURFACE_TYPES.contains(&name) {
                        continue;
                    }
                    let set = if class == CURVE_CLASS {
                        &mut curves
                    } else {
                        &mut surfaces
                    };
                    set.insert(target.index(), target);
                }
            }
        }
        (
            curves.into_values().collect(),
            surfaces.into_values().collect(),
        )
    }

    // Field access. Missing required fields are issues; optional ones are `None` silently.

    fn required<T>(&mut self, node: NodeRef<'a>, field: &str, value: Option<T>) -> Option<T> {
        if value.is_none() {
            self.issue(
                IssueKind::MissingField,
                node.index(),
                format!("{} {}: no usable {field}", node.type_name(), node.index()),
            );
        }
        value
    }

    fn vector(&mut self, node: NodeRef<'a>, field: &str) -> Option<Vec3> {
        self.required(node, field, node.vector(field))
    }

    fn real(&mut self, node: NodeRef<'a>, field: &str) -> Option<f64> {
        self.required(node, field, node.real(field))
    }

    fn node_id(node: NodeRef<'a>) -> Option<i64> {
        node.int("node_id")
    }

    /// A helix form's `hand`: `None` when it is missing or unset (`?`), and for any other byte
    /// but `+` or `-`, which also gives a [`BadValue`](IssueKind::BadValue) issue.
    fn hand(&mut self, node: NodeRef<'a>) -> Option<Sense> {
        let c = node.char("hand").filter(|&c| c != b'?')?;
        let hand = Sense::from_char(c);
        if hand.is_none() {
            self.issue(
                IssueKind::BadValue,
                node.index(),
                format!(
                    "{} {}: hand is not + or -; left unset",
                    node.type_name(),
                    node.index()
                ),
            );
        }
        hand
    }

    fn sense(&mut self, node: NodeRef<'a>, field: &str) -> Sense {
        match node.char(field).and_then(Sense::from_char) {
            Some(sense) => sense,
            None => {
                self.issue(
                    IssueKind::BadValue,
                    node.index(),
                    format!(
                        "{} {}: {field} is not + or -; taken as +",
                        node.type_name(),
                        node.index()
                    ),
                );
                Sense::Positive
            }
        }
    }

    /// The node a pointer field reaches, if its type is one of `types`; a pointer to another
    /// type is an issue. Null and unresolved pointers give `None`.
    fn target(&mut self, node: NodeRef<'a>, field: &str, types: &[&str]) -> Option<NodeRef<'a>> {
        let target = node.target(field)?;
        if types.contains(&target.type_name()) {
            return Some(target);
        }
        self.issue(
            IssueKind::WrongType,
            node.index(),
            format!(
                "{} {}: {field} points to {} {}",
                node.type_name(),
                node.index(),
                target.type_name(),
                target.index()
            ),
        );
        None
    }

    fn target_index(&mut self, node: NodeRef<'a>, field: &str, types: &[&str]) -> Option<u32> {
        self.target(node, field, types).map(|t| t.index())
    }

    /// A pointer to a curve: a node of a known curve type or of a type the file reaches through
    /// curve pointers.
    fn curve_ref(&mut self, node: NodeRef<'a>, field: &str) -> Option<CurveId> {
        let target = node.target(field)?;
        if SURFACE_TYPES.contains(&target.type_name()) || is_topology(target.type_name()) {
            self.issue(
                IssueKind::WrongType,
                node.index(),
                format!(
                    "{} {}: {field} points to {} {}",
                    node.type_name(),
                    node.index(),
                    target.type_name(),
                    target.index()
                ),
            );
            return None;
        }
        Some(CurveId(target.index()))
    }

    fn surface_ref(&mut self, node: NodeRef<'a>, field: &str) -> Option<SurfaceId> {
        let target = node.target(field)?;
        if CURVE_TYPES.contains(&target.type_name()) || is_topology(target.type_name()) {
            self.issue(
                IssueKind::WrongType,
                node.index(),
                format!(
                    "{} {}: {field} points to {} {}",
                    node.type_name(),
                    node.index(),
                    target.type_name(),
                    target.index()
                ),
            );
            return None;
        }
        Some(SurfaceId(target.index()))
    }

    /// The nodes of a chain: `start`, then each node's `next` field, while the node has one of
    /// `types`. A revisited node ends the chain with a [`Cycle`](IssueKind::Cycle) issue.
    fn chain(
        &mut self,
        owner: NodeRef<'a>,
        start: Option<NodeRef<'a>>,
        next: &str,
        types: &[&str],
    ) -> Vec<u32> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut at = start;
        while let Some(node) = at {
            if !types.contains(&node.type_name()) {
                self.issue(
                    IssueKind::WrongType,
                    owner.index(),
                    format!(
                        "{} {}: its chain reaches {} {}",
                        owner.type_name(),
                        owner.index(),
                        node.type_name(),
                        node.index()
                    ),
                );
                break;
            }
            if !seen.insert(node.index()) {
                self.issue(
                    IssueKind::Cycle,
                    owner.index(),
                    format!(
                        "{} {}: its {next} chain returns to {}",
                        owner.type_name(),
                        owner.index(),
                        node.index()
                    ),
                );
                break;
            }
            out.push(node.index());
            at = node.target(next);
        }
        out
    }

    /// The nodes of a ring from `start` through `next` back to `start`. A ring that reaches a
    /// null, a node of another type, or revisits a node other than `start` is an issue, and
    /// keeps the nodes found.
    fn ring(&mut self, owner: NodeRef<'a>, start: NodeRef<'a>, next: &str, ty: &str) -> Vec<u32> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut at = Some(start);
        while let Some(node) = at {
            if node.type_name() != ty {
                self.issue(
                    IssueKind::WrongType,
                    owner.index(),
                    format!(
                        "{} {}: its ring of {ty} reaches {} {}",
                        owner.type_name(),
                        owner.index(),
                        node.type_name(),
                        node.index()
                    ),
                );
                return out;
            }
            if !seen.insert(node.index()) {
                if node.index() != start.index() {
                    self.issue(
                        IssueKind::Cycle,
                        owner.index(),
                        format!(
                            "{} {}: its ring of {ty} through {next} closes at {}, not at {}",
                            owner.type_name(),
                            owner.index(),
                            node.index(),
                            start.index()
                        ),
                    );
                }
                return out;
            }
            out.push(node.index());
            at = node.target(next);
        }
        self.issue(
            IssueKind::Inconsistent,
            owner.index(),
            format!(
                "{} {}: its ring of {ty} through {next} ends without closing",
                owner.type_name(),
                owner.index()
            ),
        );
        out
    }

    /// The nodes of a geometry chain: `start` and its `next` fields, of curve, surface or point
    /// types.
    fn geometry_chain(&mut self, owner: NodeRef<'a>, field: &str) -> Vec<u32> {
        let start = owner.target(field);
        let file = self.file;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut at = start;
        while let Some(node) = at {
            if !seen.insert(node.index()) || out.len() > file.len() {
                self.issue(
                    IssueKind::Cycle,
                    owner.index(),
                    format!(
                        "{} {}: its {field} chain returns to {}",
                        owner.type_name(),
                        owner.index(),
                        node.index()
                    ),
                );
                break;
            }
            out.push(node.index());
            at = node.target("next");
        }
        out
    }

    // Geometry.

    fn point(&mut self, node: NodeRef<'a>) -> Option<Point> {
        Some(Point {
            id: PointId(node.index()),
            node_id: Self::node_id(node),
            position: self.vector(node, "pvec")?,
        })
    }

    fn transform(&mut self, node: NodeRef<'a>) -> Option<Transform> {
        let matrix = node.field("rotation_matrix").and_then(Value::as_reals);
        let matrix = self.required(node, "rotation_matrix", matrix.filter(|m| m.len() == 9))?;
        let rotation = [
            [matrix[0], matrix[1], matrix[2]],
            [matrix[3], matrix[4], matrix[5]],
            [matrix[6], matrix[7], matrix[8]],
        ];
        Some(Transform {
            id: TransformId(node.index()),
            node_id: Self::node_id(node),
            rotation,
            translation: self.vector(node, "translation_vector")?,
            scale: node.real("scale").unwrap_or(1.0),
            flag: node.int("flag"),
            perspective: node.vector("perspective_vector"),
        })
    }

    fn curve(&mut self, node: NodeRef<'a>) -> Option<Curve> {
        let name = node.type_name();
        let kind = match name {
            "LINE" => CurveKind::Line(Line {
                origin: self.vector(node, "pvec")?,
                direction: self.vector(node, "direction")?,
            }),
            "CIRCLE" => CurveKind::Circle(Circle {
                centre: self.vector(node, "centre")?,
                normal: self.vector(node, "normal")?,
                x_axis: self.vector(node, "x_axis")?,
                radius: self.real(node, "radius")?,
            }),
            "ELLIPSE" => CurveKind::Ellipse(Ellipse {
                centre: self.vector(node, "centre")?,
                normal: self.vector(node, "normal")?,
                x_axis: self.vector(node, "x_axis")?,
                major_radius: self.real(node, "major_radius")?,
                minor_radius: self.real(node, "minor_radius")?,
            }),
            "B_CURVE" => CurveKind::BCurve(self.b_curve(node)?),
            "INTERSECTION" => {
                let surfaces = self.surface_pair(node, "surface");
                let chart = self.target(node, "chart", &["CHART"]);
                let chart = self.required(node, "chart", chart)?;
                CurveKind::Intersection(Intersection {
                    surfaces,
                    chart: self.chart(chart)?,
                    start: self.limit(node, "start"),
                    end: self.limit(node, "end"),
                })
            }
            "TRIMMED_CURVE" => CurveKind::Trimmed(TrimmedCurve {
                basis: self.curve_ref(node, "basis_curve"),
                point_1: self.vector(node, "point_1")?,
                point_2: self.vector(node, "point_2")?,
                parm_1: self.real(node, "parm_1")?,
                parm_2: self.real(node, "parm_2")?,
            }),
            "PE_CURVE" => CurveKind::Pe(self.pe(node)),
            "SP_CURVE" => {
                let b_curve = self.target(node, "b_curve", &["B_CURVE"]);
                let nurbs = b_curve.and_then(|b| self.b_curve(b)).map(|b| b.nurbs);
                if nurbs.as_ref().is_some_and(|n| n.dim != 2) {
                    self.issue(
                        IssueKind::BadGeometry,
                        node.index(),
                        format!("SP_CURVE {}: its B-curve is not 2D", node.index()),
                    );
                }
                CurveKind::Sp(SpCurve {
                    surface: self.surface_ref(node, "surface"),
                    b_curve: b_curve.map(|b| CurveId(b.index())),
                    nurbs,
                    original: self.curve_ref(node, "original"),
                    tolerance_to_original: node.real("tolerance_to_original"),
                })
            }
            _ => {
                self.issue(
                    IssueKind::UnknownGeometry,
                    node.index(),
                    format!("curve {} has type {name}", node.index()),
                );
                CurveKind::Unknown {
                    type_code: node.type_code(),
                    type_name: name.to_owned(),
                }
            }
        };
        let sense = match kind {
            CurveKind::Unknown { .. } => node
                .char("sense")
                .and_then(Sense::from_char)
                .unwrap_or(Sense::Positive),
            _ => self.sense(node, "sense"),
        };
        Some(Curve {
            id: CurveId(node.index()),
            node_id: Self::node_id(node),
            sense,
            kind,
        })
    }

    fn surface_pair(&mut self, node: NodeRef<'a>, field: &str) -> [Option<SurfaceId>; 2] {
        let pointers = node.field(field).and_then(Value::as_pointers);
        let file = self.file;
        let mut pair = [None, None];
        match pointers {
            Some(p) if p.len() == 2 => {
                for (slot, &index) in pair.iter_mut().zip(p) {
                    *slot = file
                        .node(index)
                        .filter(|t| !CURVE_TYPES.contains(&t.type_name()))
                        .map(|t| SurfaceId(t.index()));
                }
            }
            _ => self.issue(
                IssueKind::MissingField,
                node.index(),
                format!("{} {}: no pair of {field}", node.type_name(), node.index()),
            ),
        }
        pair
    }

    fn chart(&mut self, node: NodeRef<'a>) -> Option<Chart> {
        let points = node.field("hvec").and_then(Value::as_vectors);
        let points = self.required(node, "hvec", points)?.to_vec();
        if points.len() < 2 || points.iter().any(|p| p.iter().any(|x| !x.is_finite())) {
            self.issue(
                IssueKind::BadGeometry,
                node.index(),
                format!("CHART {}: fewer than 2 usable points", node.index()),
            );
            return None;
        }
        Some(Chart {
            base_parameter: self.real(node, "base_parameter")?,
            base_scale: self.real(node, "base_scale")?,
            chordal_error: node.real("chordal_error"),
            angular_error: node.real("angular_error"),
            points,
        })
    }

    fn limit(&mut self, node: NodeRef<'a>, field: &str) -> Option<Limit> {
        let limit = self.target(node, field, &["LIMIT"])?;
        let kind = match limit.char("type") {
            Some(b'H') => LimitKind::Help,
            Some(b'T') => LimitKind::Terminator,
            Some(b'L') => LimitKind::Limit,
            Some(b'B') => LimitKind::Boundary,
            Some(other) => LimitKind::Other(other),
            None => LimitKind::Other(0),
        };
        let points = limit
            .field("hvec")
            .and_then(Value::as_vectors)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        Some(Limit {
            kind,
            points,
            term_use: limit.char("term_use"),
        })
    }

    fn knots(
        &mut self,
        owner: NodeRef<'a>,
        degree: Option<i64>,
        [count_field, knots_field, mult_field]: [&str; 3],
        vertices: usize,
        periodic: bool,
    ) -> Option<Knots> {
        let count = self.count(owner, count_field)?;
        let values = self
            .target(owner, knots_field, &["KNOT_SET"])
            .and_then(|k| k.field("knots").and_then(Value::as_reals));
        let values = self.required(owner, knots_field, values)?;
        let mults = self
            .target(owner, mult_field, &["KNOT_MULT"])
            .and_then(|k| k.field("mult").and_then(int_array));
        let mults = self.required(owner, mult_field, mults)?;
        let live = || {
            let values = values.get(..count)?;
            let values = values
                .iter()
                .copied()
                .all(real_set)
                .then(|| values.to_vec())?;
            let mults = mults
                .get(..count)?
                .iter()
                .map(|&m| usize::try_from(m).ok())
                .collect::<Option<_>>()?;
            Some((usize::try_from(degree?).ok()?, values, mults))
        };
        let result = live().map_or(Err(NurbsError::Knots), |(degree, values, mults)| {
            Knots::new(degree, values, mults, vertices, periodic)
        });
        result
            .map_err(|e| {
                self.issue(
                    IssueKind::BadGeometry,
                    owner.index(),
                    format!("{} {}: {e}", owner.type_name(), owner.index()),
                )
            })
            .ok()
    }

    fn count(&mut self, owner: NodeRef<'a>, field: &str) -> Option<usize> {
        self.required(
            owner,
            field,
            owner.int(field).and_then(|n| usize::try_from(n).ok()),
        )
    }

    fn vertex_values(
        &mut self,
        owner: NodeRef<'a>,
        vertices: Option<usize>,
        dim: usize,
    ) -> Option<&'a [f64]> {
        let values = self
            .target(owner, "bspline_vertices", &["BSPLINE_VERTICES"])
            .and_then(|v| v.field("vertices").and_then(Value::as_reals));
        let values = self.required(owner, "bspline_vertices", values)?;
        let live = vertices
            .filter(|_| dim != 0)
            .and_then(|n| n.checked_mul(dim))
            .and_then(|n| values.get(..n))
            .filter(|values| values.iter().copied().all(real_set));
        if live.is_none() {
            self.issue(
                IssueKind::BadGeometry,
                owner.index(),
                format!(
                    "{} {}: unusable control vertices",
                    owner.type_name(),
                    owner.index()
                ),
            );
        }
        live
    }

    fn b_curve(&mut self, node: NodeRef<'a>) -> Option<BCurve> {
        let nurbs = self.target(node, "nurbs", &["NURBS_CURVE"]);
        let nurbs = self.required(node, "nurbs", nurbs)?;
        let rational = nurbs.logical("rational").unwrap_or(false);
        let periodic = nurbs.logical("periodic").unwrap_or(false);
        let vertex_dim = self.count(nurbs, "vertex_dim")?;
        let count = self.count(nurbs, "n_vertices")?;
        let values = self.vertex_values(nurbs, Some(count), vertex_dim)?;
        let knots = self.knots(
            nurbs,
            nurbs.int("degree"),
            ["n_knots", "knots", "knot_mult"],
            count,
            periodic,
        )?;
        let mut curve = NurbsCurve::new(knots, values, vertex_dim, rational)
            .map_err(|e| {
                self.issue(
                    IssueKind::BadGeometry,
                    node.index(),
                    format!("B_CURVE {}: {e}", node.index()),
                )
            })
            .ok()?;
        curve.closed = nurbs.logical("closed").unwrap_or(false);
        curve.knot_type = nurbs.int("knot_type");
        curve.curve_form = nurbs.int("curve_form");
        let data = self.target(node, "data", &["CURVE_DATA"]);
        let helix = data
            .and_then(|d| d.target("analytic_form"))
            .filter(|h| h.type_name() == "HELIX_CU_FORM")
            .and_then(|h| {
                Some(HelixCurveForm {
                    axis_point: h.vector("axis_pt")?,
                    axis_direction: h.vector("axis_dir")?,
                    point: h.vector("point")?,
                    hand: self.hand(h),
                    turns: h.field("turns").and_then(Value::as_interval),
                    pitch: h.real("pitch"),
                    tol: h.real("tol"),
                })
            });
        Some(BCurve {
            nurbs: curve,
            self_int: data.and_then(|d| d.int("self_int")),
            helix,
        })
    }

    fn pe(&mut self, node: NodeRef<'a>) -> PeGeometry {
        let data = node.target("data");
        let values = |field: &str| data.and_then(|d| d.target(field));
        let reals = values("real_array")
            .and_then(|r| {
                r.field("values")
                    .and_then(Value::as_reals)
                    .map(<[_]>::to_vec)
            })
            .unwrap_or_default();
        let ints = values("int_array")
            .and_then(|r| r.field("values").and_then(int_array))
            .unwrap_or_default();
        let key = values("key").and_then(|k| {
            k.field("string")
                .and_then(Value::as_str)
                .map(|s| s.into_owned())
        });
        PeGeometry {
            pe_type: node.char("type"),
            data: data.map(|d| d.index()),
            geom_type: data.and_then(|d| d.int("geom_type")),
            key,
            reals,
            ints,
            transform: self
                .target_index(node, "tf", &["TRANSFORM"])
                .map(TransformId),
            internal_geometry: node
                .field("internal_geom")
                .and_then(Value::as_pointers)
                .map(|p| p.iter().copied().filter(|&i| i != 0).collect())
                .unwrap_or_default(),
        }
    }

    fn surface(&mut self, node: NodeRef<'a>) -> Option<Surface> {
        let name = node.type_name();
        let kind = match name {
            "PLANE" => SurfaceKind::Plane(Plane {
                origin: self.vector(node, "pvec")?,
                normal: self.vector(node, "normal")?,
                x_axis: self.vector(node, "x_axis")?,
            }),
            "CYLINDER" => SurfaceKind::Cylinder(Cylinder {
                origin: self.vector(node, "pvec")?,
                axis: self.vector(node, "axis")?,
                radius: self.real(node, "radius")?,
                x_axis: self.vector(node, "x_axis")?,
            }),
            "CONE" => SurfaceKind::Cone(Cone {
                origin: self.vector(node, "pvec")?,
                axis: self.vector(node, "axis")?,
                radius: self.real(node, "radius")?,
                sin_half_angle: self.real(node, "sin_half_angle")?,
                cos_half_angle: self.real(node, "cos_half_angle")?,
                x_axis: self.vector(node, "x_axis")?,
            }),
            "SPHERE" => SurfaceKind::Sphere(Sphere {
                centre: self.vector(node, "centre")?,
                radius: self.real(node, "radius")?,
                axis: self.vector(node, "axis")?,
                x_axis: self.vector(node, "x_axis")?,
            }),
            "TORUS" => SurfaceKind::Torus(Torus {
                centre: self.vector(node, "centre")?,
                axis: self.vector(node, "axis")?,
                major_radius: self.real(node, "major_radius")?,
                minor_radius: self.real(node, "minor_radius")?,
                x_axis: self.vector(node, "x_axis")?,
            }),
            "BLENDED_EDGE" => {
                let range = node.field("range").and_then(Value::as_reals);
                let range = self.required(node, "range", range.filter(|r| r.len() == 2))?;
                let thumb = node.field("thumb_weight").and_then(Value::as_reals);
                let thumb_weight = match thumb {
                    Some([a, b]) => [Some(*a), Some(*b)].map(|w| w.filter(|w| real_set(*w))),
                    _ => [None, None],
                };
                let boundary = match node.field("boundary").and_then(Value::as_pointers) {
                    Some(&[a, b]) => [a, b].map(|i| {
                        self.file
                            .node(i)
                            .filter(|t| !CURVE_TYPES.contains(&t.type_name()))
                            .map(|t| SurfaceId(t.index()))
                    }),
                    _ => [None, None],
                };
                SurfaceKind::BlendedEdge(BlendedEdge {
                    blend_type: node.char("blend_type").unwrap_or(b'R'),
                    surfaces: self.surface_pair(node, "surface"),
                    spine: self.curve_ref(node, "spine"),
                    range: [range[0], range[1]],
                    thumb_weight,
                    boundary,
                    start: self.limit(node, "start"),
                    end: self.limit(node, "end"),
                })
            }
            "BLEND_BOUND" => SurfaceKind::BlendBound(BlendBound {
                boundary: node.int("boundary"),
                blend: self.surface_ref(node, "blend"),
            }),
            "OFFSET_SURF" => SurfaceKind::Offset(OffsetSurface {
                check: node.char("check"),
                true_offset: node.logical("true_offset"),
                surface: self.surface_ref(node, "surface"),
                offset: self.real(node, "offset")?,
                scale: node.real("scale"),
            }),
            "B_SURFACE" => SurfaceKind::BSurface(Box::new(self.b_surface(node)?)),
            "SWEPT_SURF" => SurfaceKind::Swept(SweptSurface {
                section: self.curve_ref(node, "section"),
                sweep: self.vector(node, "sweep")?,
                scale: node.real("scale"),
            }),
            "SPUN_SURF" => SurfaceKind::Spun(SpunSurface {
                profile: self.curve_ref(node, "profile"),
                base: self.vector(node, "base")?,
                axis: self.vector(node, "axis")?,
                start: node.vector("start"),
                end: node.vector("end"),
                start_param: node.real("start_param"),
                end_param: node.real("end_param"),
                x_axis: node.vector("x_axis"),
                scale: node.real("scale"),
            }),
            "PE_SURF" => SurfaceKind::Pe(self.pe(node)),
            _ => {
                self.issue(
                    IssueKind::UnknownGeometry,
                    node.index(),
                    format!("surface {} has type {name}", node.index()),
                );
                SurfaceKind::Unknown {
                    type_code: node.type_code(),
                    type_name: name.to_owned(),
                }
            }
        };
        let sense = match kind {
            SurfaceKind::Unknown { .. } => node
                .char("sense")
                .and_then(Sense::from_char)
                .unwrap_or(Sense::Positive),
            _ => self.sense(node, "sense"),
        };
        Some(Surface {
            id: SurfaceId(node.index()),
            node_id: Self::node_id(node),
            sense,
            kind,
        })
    }

    fn b_surface(&mut self, node: NodeRef<'a>) -> Option<BSurface> {
        let nurbs = self.target(node, "nurbs", &["NURBS_SURF"]);
        let nurbs = self.required(node, "nurbs", nurbs)?;
        let rational = nurbs.logical("rational").unwrap_or(false);
        let vertex_dim = self.count(nurbs, "vertex_dim")?;
        let n_u = self.count(nurbs, "n_u_vertices")?;
        let n_v = self.count(nurbs, "n_v_vertices")?;
        let values = self.vertex_values(nurbs, n_u.checked_mul(n_v), vertex_dim)?;
        let u_knots = self.knots(
            nurbs,
            nurbs.int("u_degree"),
            ["n_u_knots", "u_knots", "u_knot_mult"],
            n_u,
            nurbs.logical("u_periodic").unwrap_or(false),
        )?;
        let v_knots = self.knots(
            nurbs,
            nurbs.int("v_degree"),
            ["n_v_knots", "v_knots", "v_knot_mult"],
            n_v,
            nurbs.logical("v_periodic").unwrap_or(false),
        )?;
        let mut surface = NurbsSurface::new(u_knots, v_knots, values, vertex_dim, rational)
            .map_err(|e| {
                self.issue(
                    IssueKind::BadGeometry,
                    node.index(),
                    format!("B_SURFACE {}: {e}", node.index()),
                )
            })
            .ok()?;
        surface.u_closed = nurbs.logical("u_closed").unwrap_or(false);
        surface.v_closed = nurbs.logical("v_closed").unwrap_or(false);
        surface.surface_form = nurbs.int("surface_form");
        surface.u_knot_type = nurbs.int("u_knot_type");
        surface.v_knot_type = nurbs.int("v_knot_type");
        let data = self.target(node, "data", &["SURFACE_DATA"]).map(|d| {
            let interval = |f: &str| d.field(f).and_then(Value::as_interval);
            let kinds = [
                "original_u_start",
                "original_u_end",
                "original_v_start",
                "original_v_end",
                "extended_u_start",
                "extended_u_end",
                "extended_v_start",
                "extended_v_end",
            ]
            .map(|f| d.char(f));
            let helix = d
                .target("analytic_form")
                .filter(|h| h.type_name() == "HELIX_SU_FORM")
                .and_then(|h| {
                    Some(HelixSurfaceForm {
                        axis_point: h.vector("axis_pt")?,
                        axis_direction: h.vector("axis_dir")?,
                        hand: self.hand(h),
                        turns: h.field("turns").and_then(Value::as_interval),
                        pitch: h.real("pitch"),
                        gap: h.real("gap"),
                        tol: h.real("tol"),
                    })
                });
            SurfaceData {
                original_u: interval("original_uint"),
                original_v: interval("original_vint"),
                extended_u: interval("extended_uint"),
                extended_v: interval("extended_vint"),
                self_int: d.int("self_int"),
                boundary_kinds: kinds,
                analytic_form_type: d.char("analytic_form_type"),
                helix,
            }
        });
        Some(BSurface {
            nurbs: surface,
            data,
        })
    }

    // Topology.

    fn fin(&mut self, node: NodeRef<'a>) -> Option<Fin> {
        Some(Fin {
            id: FinId(node.index()),
            loop_: self.target_index(node, "loop", &["LOOP"]).map(LoopId),
            edge: self.target_index(node, "edge", &["EDGE"]).map(EdgeId),
            sense: self.sense(node, "sense"),
            vertex: self.target_index(node, "vertex", &["VERTEX"]).map(VertexId),
            forward: self.target_index(node, "forward", &["FIN"]).map(FinId),
            backward: self.target_index(node, "backward", &["FIN"]).map(FinId),
            other: self.target_index(node, "other", &["FIN"]).map(FinId),
            curve: self.curve_ref(node, "curve"),
            next_at_vertex: self.target_index(node, "next_at_vx", &["FIN"]).map(FinId),
        })
    }

    fn loop_(&mut self, node: NodeRef<'a>, fins: &BTreeMap<u32, Fin>) -> Option<Loop> {
        let first = self.target(node, "fin", &["FIN"]);
        let first = self.required(node, "fin", first)?;
        let ring: Vec<FinId> = self
            .ring(node, first, "forward", "FIN")
            .into_iter()
            .map(FinId)
            .collect();
        let isolated = match ring.as_slice() {
            [only] => fins
                .get(&only.0)
                .filter(|f| f.edge.is_none())
                .and_then(|f| f.vertex),
            _ => None,
        };
        let (kind, fins) = match isolated {
            Some(vertex) => (LoopKind::Vertex(vertex), Vec::new()),
            None => (LoopKind::Fins, ring),
        };
        Some(Loop {
            id: LoopId(node.index()),
            node_id: Self::node_id(node),
            face: self.target_index(node, "face", &["FACE"]).map(FaceId),
            kind,
            fins,
        })
    }

    fn face(&mut self, node: NodeRef<'a>) -> Option<Face> {
        let first = self.target(node, "loop", &["LOOP"]);
        let loops = self
            .chain(node, first, "next", &["LOOP"])
            .into_iter()
            .map(LoopId)
            .collect();
        Some(Face {
            id: FaceId(node.index()),
            node_id: Self::node_id(node),
            surface: self.surface_ref(node, "surface"),
            sense: self.sense(node, "sense"),
            loops,
            back_shell: self.target_index(node, "shell", &["SHELL"]).map(ShellId),
            front_shell: self
                .target_index(node, "front_shell", &["SHELL"])
                .map(ShellId),
            tolerance: node.real("tolerance"),
        })
    }

    fn edge(&mut self, node: NodeRef<'a>, fins: &BTreeMap<u32, Fin>) -> Option<Edge> {
        let first = self.target(node, "fin", &["FIN"]);
        let ring: Vec<FinId> = match first {
            Some(first) => self
                .ring(node, first, "other", "FIN")
                .into_iter()
                .map(FinId)
                .collect(),
            None => Vec::new(),
        };
        let mut start = None;
        let mut end = None;
        for fin in ring.iter().filter_map(|f| fins.get(&f.0)) {
            let Some(vertex) = fin.vertex else { continue };
            let slot = match fin.sense {
                Sense::Positive => &mut end,
                Sense::Negative => &mut start,
            };
            match *slot {
                None => *slot = Some(vertex),
                Some(found) if found == vertex => {}
                Some(found) => {
                    self.issue(
                        IssueKind::Inconsistent,
                        node.index(),
                        format!(
                            "EDGE {}: fins disagree on a vertex: {} and {}",
                            node.index(),
                            found.0,
                            vertex.0
                        ),
                    );
                }
            }
        }
        if start.is_some() != end.is_some() {
            self.issue(
                IssueKind::Inconsistent,
                node.index(),
                format!("EDGE {}: has one vertex", node.index()),
            );
        }
        let owner = node.target("owner").and_then(|o| match o.type_name() {
            "BODY" => Some(EdgeOwner::Body(BodyId(o.index()))),
            "SHELL" => Some(EdgeOwner::Shell(ShellId(o.index()))),
            _ => None,
        });
        Some(Edge {
            id: EdgeId(node.index()),
            node_id: Self::node_id(node),
            curve: self.curve_ref(node, "curve"),
            tolerance: node.real("tolerance"),
            start,
            end,
            fins: ring,
            owner,
        })
    }

    fn vertex(&mut self, node: NodeRef<'a>, points: &BTreeMap<u32, Point>) -> Option<Vertex> {
        let point_id = self.target_index(node, "point", &["POINT"]).map(PointId);
        let point = point_id.and_then(|p| points.get(&p.0)).map(|p| p.position);
        if point.is_none() {
            self.issue(
                IssueKind::MissingField,
                node.index(),
                format!("VERTEX {}: no usable point", node.index()),
            );
        }
        let owner = node.target("owner").and_then(|o| match o.type_name() {
            "BODY" => Some(EdgeOwner::Body(BodyId(o.index()))),
            "SHELL" => Some(EdgeOwner::Shell(ShellId(o.index()))),
            _ => None,
        });
        Some(Vertex {
            id: VertexId(node.index()),
            node_id: Self::node_id(node),
            point,
            point_id,
            tolerance: node.real("tolerance"),
            owner,
            fins: Vec::new(),
        })
    }

    fn shell(&mut self, node: NodeRef<'a>) -> Option<Shell> {
        let faces = |b: &mut Self, field: &str, next: &str| -> Vec<FaceId> {
            let first = b.target(node, field, &["FACE"]);
            b.chain(node, first, next, &["FACE"])
                .into_iter()
                .map(FaceId)
                .collect()
        };
        let back_faces = faces(self, "face", "next");
        let front_faces = faces(self, "front_face", "next_front");
        let first_edge = self.target(node, "edge", &["EDGE"]);
        let wireframe_edges = self
            .chain(node, first_edge, "next", &["EDGE"])
            .into_iter()
            .map(EdgeId)
            .collect();
        Some(Shell {
            id: ShellId(node.index()),
            node_id: Self::node_id(node),
            region: self.target_index(node, "region", &["REGION"]).map(RegionId),
            body: self.target_index(node, "body", &["BODY"]).map(BodyId),
            back_faces,
            front_faces,
            wireframe_edges,
            acorn_vertex: self.target_index(node, "vertex", &["VERTEX"]).map(VertexId),
        })
    }

    fn region(&mut self, node: NodeRef<'a>) -> Option<Region> {
        let first = self.target(node, "shell", &["SHELL"]);
        let shells = self
            .chain(node, first, "next", &["SHELL"])
            .into_iter()
            .map(ShellId)
            .collect();
        let body = self.target(node, "body", &["BODY"]);
        let exterior = body
            .and_then(|b| b.pointer("region"))
            .is_some_and(|r| r == node.index());
        let kind = match node.char("type") {
            Some(b'S') => RegionKind::Solid,
            Some(b'V') => RegionKind::Void,
            other => {
                self.issue(
                    IssueKind::BadValue,
                    node.index(),
                    format!("REGION {}: type is not S or V", node.index()),
                );
                RegionKind::Other(other.unwrap_or(0))
            }
        };
        Some(Region {
            id: RegionId(node.index()),
            node_id: Self::node_id(node),
            body: body.map(|b| BodyId(b.index())),
            kind,
            shells,
            exterior,
        })
    }

    fn instance(&mut self, node: NodeRef<'a>) -> Option<Instance> {
        let part = self
            .target(node, "part", &["BODY", "ASSEMBLY"])
            .map(|p| match p.type_name() {
                "BODY" => Part::Body(BodyId(p.index())),
                _ => Part::Assembly(AssemblyId(p.index())),
            });
        Some(Instance {
            id: InstanceId(node.index()),
            node_id: Self::node_id(node),
            instance_type: node.int("type"),
            part,
            transform: self
                .target_index(node, "transform", &["TRANSFORM"])
                .map(TransformId),
            assembly: self
                .target_index(node, "assembly", &["ASSEMBLY"])
                .map(AssemblyId),
        })
    }

    fn assembly(&mut self, node: NodeRef<'a>) -> Option<Assembly> {
        let instances = |b: &mut Self, field: &str, next: &str| -> Vec<InstanceId> {
            let first = b.target(node, field, &["INSTANCE"]);
            b.chain(node, first, next, &["INSTANCE"])
                .into_iter()
                .map(InstanceId)
                .collect()
        };
        Some(Assembly {
            id: AssemblyId(node.index()),
            highest_node_id: node.int("highest_node_id"),
            res_linear: node.real("res_linear"),
            res_size: node.real("res_size"),
            assembly_type: node.int("type"),
            instances: instances(self, "sub_instance", "next_in_part"),
            references: instances(self, "ref_instance", "next_of_part"),
            construction_surfaces: self
                .geometry_chain(node, "surface")
                .into_iter()
                .map(SurfaceId)
                .collect(),
            construction_curves: self
                .geometry_chain(node, "curve")
                .into_iter()
                .map(CurveId)
                .collect(),
            construction_points: self
                .geometry_chain(node, "point")
                .into_iter()
                .map(PointId)
                .collect(),
        })
    }

    fn body(&mut self, node: NodeRef<'a>) -> Option<Body> {
        let first = self.target(node, "region", &["REGION"]);
        let regions = self
            .chain(node, first, "next", &["REGION"])
            .into_iter()
            .map(RegionId)
            .collect();
        let child = self.target(node, "child", &["BODY"]);
        let children = self
            .chain(node, child, "next", &["BODY"])
            .into_iter()
            .map(BodyId)
            .collect();
        let body_type = match node.int("body_type") {
            Some(code) => BodyType::from_code(code),
            None => {
                self.issue(
                    IssueKind::MissingField,
                    node.index(),
                    format!("BODY {}: no body_type", node.index()),
                );
                BodyType::Other(0)
            }
        };
        Some(Body {
            id: BodyId(node.index()),
            body_type,
            highest_node_id: node.int("highest_node_id"),
            res_linear: node.real("res_linear"),
            res_size: node.real("res_size"),
            state: node.int("state"),
            regions,
            construction_surfaces: self
                .geometry_chain(node, "surface")
                .into_iter()
                .map(SurfaceId)
                .collect(),
            construction_curves: self
                .geometry_chain(node, "curve")
                .into_iter()
                .map(CurveId)
                .collect(),
            construction_points: self
                .geometry_chain(node, "point")
                .into_iter()
                .map(PointId)
                .collect(),
            children,
            owner: node.pointer("owner"),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
        })
    }

    /// Records at each vertex the fins that start or end at it.
    fn link_vertices(
        &mut self,
        fins: &BTreeMap<u32, Fin>,
        edges: &mut BTreeMap<u32, Edge>,
        vertices: &mut BTreeMap<u32, Vertex>,
    ) {
        for fin in fins.values() {
            let edge = fin.edge.and_then(|e| edges.get(&e.0));
            let start = edge.and_then(|e| match fin.sense {
                Sense::Positive => e.start,
                Sense::Negative => e.end,
            });
            for vertex in [start, fin.vertex].into_iter().flatten() {
                if let Some(v) = vertices.get_mut(&vertex.0)
                    && !v.fins.contains(&fin.id)
                {
                    v.fins.push(fin.id);
                }
            }
        }
        // An edge's vertex that its fins name but no VERTEX node backs is dropped.
        for edge in edges.values_mut() {
            for slot in [&mut edge.start, &mut edge.end] {
                if slot.is_some_and(|v| !vertices.contains_key(&v.0)) {
                    *slot = None;
                }
            }
        }
    }

    /// Records an issue for each fin of a loop or edge ring that names another loop or edge.
    fn check_rings(&mut self, loops: &BTreeMap<u32, Loop>, fins: &BTreeMap<u32, Fin>) {
        for l in loops.values() {
            for fin in l.fins.iter().filter_map(|f| fins.get(&f.0)) {
                if fin.loop_ != Some(l.id) {
                    self.issue(
                        IssueKind::Inconsistent,
                        fin.id.0,
                        format!(
                            "FIN {}: in the ring of loop {} but names another",
                            fin.id.0, l.id.0
                        ),
                    );
                }
            }
        }
    }

    /// Fills a body's shells, faces, edges and vertices by following its regions.
    #[allow(clippy::too_many_arguments)]
    fn body_contents(
        &mut self,
        body: &mut Body,
        regions: &BTreeMap<u32, Region>,
        shells: &BTreeMap<u32, Shell>,
        faces: &BTreeMap<u32, Face>,
        loops: &BTreeMap<u32, Loop>,
        fins: &BTreeMap<u32, Fin>,
        edges: &BTreeMap<u32, Edge>,
    ) {
        let shell_ids = unique(
            body.regions
                .iter()
                .filter_map(|r| regions.get(&r.0))
                .flat_map(|r| r.shells.iter().copied()),
        );
        let in_shells: Vec<&Shell> = shell_ids.iter().filter_map(|s| shells.get(&s.0)).collect();
        let face_ids = unique(in_shells.iter().flat_map(|s| s.faces().map(|(f, _)| f)));
        let face_fins: Vec<&Fin> = face_ids
            .iter()
            .filter_map(|f| faces.get(&f.0))
            .flat_map(|f| &f.loops)
            .filter_map(|l| loops.get(&l.0))
            .flat_map(|l| &l.fins)
            .filter_map(|f| fins.get(&f.0))
            .collect();
        let edge_ids = unique(
            face_fins.iter().filter_map(|f| f.edge).chain(
                in_shells
                    .iter()
                    .flat_map(|s| s.wireframe_edges.iter().copied()),
            ),
        );
        let isolated = face_ids
            .iter()
            .filter_map(|f| faces.get(&f.0))
            .flat_map(|f| &f.loops)
            .filter_map(|l| match loops.get(&l.0)?.kind {
                LoopKind::Vertex(v) => Some(v),
                LoopKind::Fins => None,
            });
        let vertex_ids = unique(
            edge_ids
                .iter()
                .filter_map(|e| edges.get(&e.0))
                .flat_map(|e| [e.start, e.end])
                .flatten()
                .chain(isolated)
                .chain(in_shells.iter().filter_map(|s| s.acorn_vertex)),
        );
        body.shells = shell_ids;
        body.faces = face_ids;
        body.edges = edge_ids;
        body.vertices = vertex_ids;
    }

    /// The parts the root node gives, and the partition when the root is a WORLD.
    fn parts(&mut self) -> (Vec<Part>, Option<Partition>) {
        let Some(root) = self.file.root() else {
            return (Vec::new(), None);
        };
        let as_part = |n: NodeRef<'_>| match n.type_name() {
            "BODY" => Some(Part::Body(BodyId(n.index()))),
            "ASSEMBLY" => Some(Part::Assembly(AssemblyId(n.index()))),
            _ => None,
        };
        match root.type_name() {
            "BODY" | "ASSEMBLY" => (as_part(root).into_iter().collect(), None),
            "WORLD" => {
                let partition = self.partition(root);
                let parts = partition
                    .bodies
                    .iter()
                    .map(|&b| Part::Body(b))
                    .chain(partition.assemblies.iter().map(|&a| Part::Assembly(a)))
                    .collect();
                (parts, Some(partition))
            }
            _ => {
                // A part list: POINTER_LIS_BLOCKs chained by next_block, or one PART_XMT_BLOCK.
                let file = self.file;
                let mut seen = HashSet::new();
                let mut parts = Vec::new();
                let mut at = Some(root);
                while let Some(block) = at {
                    if !seen.insert(block.index()) {
                        self.issue(
                            IssueKind::Cycle,
                            root.index(),
                            "the root part list's blocks repeat",
                        );
                        break;
                    }
                    let entries = block.field("entries").and_then(Value::as_pointers);
                    let count = block
                        .int("n_entries")
                        .and_then(|n| usize::try_from(n).ok())
                        .unwrap_or(usize::MAX);
                    parts.extend(
                        entries
                            .unwrap_or_default()
                            .iter()
                            .take(count)
                            .filter_map(|&e| file.node(e))
                            .filter_map(as_part),
                    );
                    at = block.target("next_block");
                }
                (parts, None)
            }
        }
    }

    fn partition(&mut self, world: NodeRef<'a>) -> Partition {
        let chain = |b: &mut Self, field: &str, ty: &str| -> Vec<u32> {
            let first = b.target(world, field, &[ty]);
            b.chain(world, first, "next", &[ty])
        };
        let bodies = chain(self, "body", "BODY");
        let assemblies = chain(self, "assembly", "ASSEMBLY");
        let transforms = chain(self, "transform", "TRANSFORM");
        let attribute_definitions = chain(self, "attrib_def", "ATTRIB_DEF");
        Partition {
            world: world.index(),
            alive: world.logical("alive"),
            highest_id: world.int("highest_id"),
            current_id: world.int("current_id"),
            bodies: bodies.into_iter().map(BodyId).collect(),
            assemblies: assemblies.into_iter().map(AssemblyId).collect(),
            transforms: transforms.into_iter().map(TransformId).collect(),
            surfaces: self
                .geometry_chain(world, "surface")
                .into_iter()
                .map(SurfaceId)
                .collect(),
            curves: self
                .geometry_chain(world, "curve")
                .into_iter()
                .map(CurveId)
                .collect(),
            points: self
                .geometry_chain(world, "point")
                .into_iter()
                .map(PointId)
                .collect(),
            attribute_definitions,
        }
    }
}

fn is_topology(name: &str) -> bool {
    matches!(
        name,
        "BODY"
            | "REGION"
            | "SHELL"
            | "FACE"
            | "LOOP"
            | "FIN"
            | "EDGE"
            | "VERTEX"
            | "ASSEMBLY"
            | "INSTANCE"
    )
}

fn real_set(value: f64) -> bool {
    value != crate::value::NULL_REAL && value.is_finite()
}

/// The values of an integer array of any integer width.
pub(crate) fn int_array(value: &Value) -> Option<Vec<i64>> {
    match value.as_array()? {
        Array::Shorts(v) => Some(v.iter().map(|&x| i64::from(x)).collect()),
        Array::Ints(v) => Some(v.iter().map(|&x| i64::from(x)).collect()),
        Array::Bytes(v) => Some(v.iter().map(|&x| i64::from(x)).collect()),
        Array::Unicode(v) => Some(v.iter().map(|&x| i64::from(x)).collect()),
        _ => None,
    }
}
