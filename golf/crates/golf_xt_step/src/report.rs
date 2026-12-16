/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::fmt;

use golf_step::Id;
use golf_xt::model::BodyId;
use golf_xt::model::FaceId;
use golf_xt::model::IssueKind;

/// How a body was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BodyForm {
    /// Each solid region as a `MANIFOLD_SOLID_BREP`, or a `BREP_WITH_VOIDS` when it has voids, in
    /// an `ADVANCED_BREP_SHAPE_REPRESENTATION`.
    Solid,
    /// A sheet body as a `SHELL_BASED_SURFACE_MODEL` in a
    /// `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`.
    Sheet,
    /// A solid body that lost a face, as a `SHELL_BASED_SURFACE_MODEL` of the faces that remain.
    SolidAsSurfaceModel,
}

/// Why a body was not written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BodySkip {
    /// A wire body with edges: STEP output holds only solids and sheets.
    Wire,
    /// A wire body that is a single vertex.
    Acorn,
    /// A general body with no writable solid region.
    General,
    /// A `body_type` the format does not define.
    UnknownType,
    /// No face of the body could be written, or it has none.
    NoFace,
}

/// Why a face was left out: the first thing found on it that this crate does not write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Omission {
    /// The face has no surface.
    NoSurface,
    /// No writable solid region of a general body uses this face.
    GeneralRegion,
    /// An INTERSECTION curve where a fit is not made: as the profile of a swept or spun surface.
    /// Edges on INTERSECTION curves are fitted.
    IntersectionCurve,
    /// An SP_CURVE where a fit is not made: as the profile of a swept or spun surface. Edges on
    /// SP-curves, and tolerant edges, are fitted.
    SpCurve,
    /// An edge has neither a curve nor fin curves.
    NoEdgeCurve,
    /// The curve of an edge that is fitted misses one of the edge's vertices by more than the
    /// edge's and vertex's tolerances and the fit tolerance allow, or a ring edge's curve does not
    /// close within them.
    VertexOffCurve,
    /// The curve of an edge that is fitted needs more than
    /// [`MAX_FIT_CONTROL_POINTS`](crate::MAX_FIT_CONTROL_POINTS) control points within the fit
    /// tolerance.
    FitTooLarge,
    /// The curve of an edge that is fitted could not be evaluated somewhere between its ends, or
    /// its vertices could not be found on it.
    CurveNotEvaluated,
    /// The surface is a BLEND_BOUND or an offset's basis is a BLENDED_EDGE.
    BlendSurface,
    /// The model could not evaluate the blend or project a point onto it.
    BlendNotEvaluated,
    /// The face has no two-dimensional extent on its blend.
    BlendExtent,
    /// A blend on a periodic spine has no loops to trim its cross-section.
    ClosedBlend,
    /// The bicubic fit exceeded a limit or the numerical solve failed.
    BlendFitTooLarge,
    /// Foreign (PE) geometry.
    ForeignGeometry,
    /// A curve or surface type the model does not know.
    UnknownGeometry,
    /// Geometry whose data defines nothing STEP can hold, such as a zero axis or a 2D B-curve
    /// as an edge's curve.
    BadGeometry,
    /// Topology that is missing or not linked as the format requires, such as a vertex without
    /// a point.
    BadTopology,
}

/// What a fitted edge curve approximates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FitSource {
    /// An INTERSECTION curve, or a TRIMMED_CURVE over one, as an edge's curve.
    Intersection,
    /// An SP_CURVE, or a TRIMMED_CURVE over one, as an edge's curve.
    SpCurve,
    /// A tolerant edge, which has no curve: the SP-curve of one of its fins.
    TolerantEdge,
}

/// A body written as a product, with the STEP instances later additions attach to.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenBody {
    /// The index of the stream in [`convert_bytes`](crate::convert_bytes)'s order, 0 for
    /// [`convert`](crate::convert).
    pub stream: usize,
    /// The body in its stream's XT model.
    pub body: BodyId,
    /// How the body was written.
    pub form: BodyForm,
    /// The product's `PRODUCT_DEFINITION`.
    pub product_definition: Id,
    /// The product's shape representation: an `ADVANCED_BREP_SHAPE_REPRESENTATION` for a
    /// [`Solid`](BodyForm::Solid), otherwise a `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`.
    pub representation: Id,
    /// The solid or surface model items of the representation.
    pub items: Vec<Id>,
    /// Each written face and its `ADVANCED_FACE`.
    pub faces: Vec<(FaceId, Id)>,
}

/// What a conversion wrote and what it left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// The XT streams converted.
    pub streams: usize,
    /// Streams whose node data broke, converted as far as they read.
    pub streams_cut_short: usize,
    /// The bodies written, in the order written.
    pub bodies: Vec<WrittenBody>,
    /// The bodies not written, counted by why.
    pub bodies_skipped: BTreeMap<BodySkip, usize>,
    /// Distinct XT faces written. A face shared by solid regions counts once.
    pub faces_written: usize,
    /// The faces not written, counted by why.
    pub faces_left_out: BTreeMap<Omission, usize>,
    /// Bodies written with a colour.
    pub bodies_coloured: usize,
    /// Faces written with a colour of their own, counted once per `ADVANCED_FACE`.
    pub faces_coloured: usize,
    /// SolidWorks tapped holes whose thread was written on bores of a body written.
    pub hole_threads: usize,
    /// SolidWorks tapped holes no body written has a bore of, written with no faces.
    pub hole_threads_unplaced: usize,
    /// SolidWorks cosmetic threads outside tapped holes whose thread was written on cylinders of
    /// a body written.
    pub cosmetic_threads: usize,
    /// SolidWorks cosmetic threads outside tapped holes no body written has a cylinder of,
    /// written with no faces.
    pub cosmetic_threads_unplaced: usize,
    /// The XT curves and surfaces written, by XT type name; a TRIMMED_CURVE counts as itself and
    /// its basis curve as its own type.
    pub geometry: BTreeMap<String, usize>,
    /// Ring edges, which have no vertex in XT, given one at the start of their bounds.
    pub ring_vertices: usize,
    /// Faces with no loops, written with one `VERTEX_LOOP` at a point of their surface.
    pub loopless_faces: usize,
    /// Solid regions with several shells whose outer shell was chosen as the one with the
    /// largest box, because the signed volumes did not decide it.
    pub outer_shells_by_box: usize,
    /// Assembly products written, including groups for multibody SolidWorks parts.
    pub assemblies_written: usize,
    /// Assembly instances written with their placement: a rigid transform, or none (the
    /// identity).
    pub instances_placed: usize,
    /// Assembly instances with unusable transforms. XT writes them at their own coordinates.
    /// SolidWorks conversion omits them.
    pub instances_not_rigid: usize,
    /// Assembly instances not placed: with no part, closing a cycle of instances, nested more
    /// than 64 deep (none of these is written), or whose transform could not be read (written
    /// with their part at its own coordinates). Includes all omitted SolidWorks components.
    pub instances_not_placed: usize,
    /// What happened to the components of a SolidWorks assembly; `None` for any other file.
    pub solidworks_assembly: Option<SolidWorksReport>,
    /// The issues the XT model found, by kind.
    pub issues: BTreeMap<IssueKind, usize>,
    /// Edge curves written as fitted cubic B-splines, by what they approximate.
    pub curves_fitted: BTreeMap<FitSource, usize>,
    /// Tolerant edges written on an isoparametric curve of a fin's surface.
    pub isoparametric_edges: usize,
    /// Largest end-pole correction on an isoparametric edge, in metres.
    pub isoparametric_vertex_gap_max: f64,
    /// The largest distance, in metres, found between a fitted curve and the model's curve
    /// moved to meet the edge's vertices, where the fit was measured.
    pub fit_deviation_max: f64,
    /// The largest distance, in metres, between a vertex and the end of the model's curve that a
    /// fitted curve was moved by to meet it.
    pub fit_vertex_gap_max: f64,
    /// The most control points of a fitted curve.
    pub fit_control_points_max: usize,
    /// Fitted curves by their deviation: the key `k` counts those within `10^k` metres and not
    /// within `10^(k-1)`; `-16` also counts those found on the curve.
    pub fit_deviations: BTreeMap<i32, usize>,
    /// Fitted curves by their control points: the key `n`, a power of two, counts those with at
    /// most `n` and more than `n / 2`.
    pub fit_sizes: BTreeMap<usize, usize>,
    /// The blend surfaces written as fitted B-spline surfaces.
    pub blend_fits: BlendFits,
}

/// What happened to the components of a SolidWorks assembly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SolidWorksReport {
    /// Unsuppressed occurrences with a file or embedded component stream.
    pub components_found: usize,
    /// Unsuppressed occurrences whose file, or embedded stream, was not found.
    pub components_missing: usize,
    /// The occurrences not placed, counted by a text that names the instance, its file and why.
    pub components_left_out: BTreeMap<String, usize>,
    /// Components whose configuration was not found, so the file's saved geometry was used,
    /// counted by a text that names the file and the configuration.
    pub configurations_not_found: BTreeMap<String, usize>,
    /// Whether some of the component tree was not read: the tree was cut short in the file, too
    /// deep, or had too many components.
    pub tree_truncated: bool,
}

impl SolidWorksReport {
    /// One warning line for each entry of [`components_left_out`](Self::components_left_out) and
    /// [`configurations_not_found`](Self::configurations_not_found), and one if
    /// [`tree_truncated`](Self::tree_truncated) is set.
    pub fn warnings(&self) -> impl Iterator<Item = String> + '_ {
        self.components_left_out
            .iter()
            .map(|(name, count)| format!("SolidWorks component left out ({count}): {name:?}"))
            .chain(self.configurations_not_found.iter().map(|(name, count)| {
                format!(
                    "SolidWorks configuration not found ({count}): {name:?}, used saved geometry"
                )
            }))
            .chain(
                self.tree_truncated
                    .then(|| "SolidWorks component tree was cut short".to_owned()),
            )
    }
}

/// The blend surfaces written as fitted bicubic B-spline surfaces, and how close the fits are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendFits {
    /// The blend surfaces fitted.
    pub surfaces: usize,
    /// Largest sampled fit deviation, in metres.
    pub deviation_max: f64,
    /// Dimensions in parameter order of the largest control net by number of points.
    pub largest_net: [usize; 2],
    /// Largest distance found from an output edge sample to its fitted surface, in metres.
    pub edge_gap_max: f64,
    /// Fitted surfaces by their deviation, with the keys of [`Report::fit_deviations`].
    pub deviations: BTreeMap<i32, usize>,
    /// Fitted surfaces by the number of points in their control net, with the keys of
    /// [`Report::fit_sizes`].
    pub sizes: BTreeMap<usize, usize>,
}

impl BlendFits {
    pub(crate) fn add(&mut self, net: [usize; 2], deviation: f64, edge_gap: f64) {
        self.surfaces += 1;
        self.update_maxima(net, deviation, edge_gap);
        let decade = (-16..=0)
            .find(|&k| deviation <= libm::pow(10.0, f64::from(k)))
            .unwrap_or(0);
        *self.deviations.entry(decade).or_default() += 1;
        *self
            .sizes
            .entry((net[0] * net[1]).next_power_of_two())
            .or_default() += 1;
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.surfaces += other.surfaces;
        self.update_maxima(other.largest_net, other.deviation_max, other.edge_gap_max);
        for (k, n) in other.deviations {
            *self.deviations.entry(k).or_default() += n;
        }
        for (k, n) in other.sizes {
            *self.sizes.entry(k).or_default() += n;
        }
    }

    fn update_maxima(&mut self, net: [usize; 2], deviation: f64, edge_gap: f64) {
        if (net[0] * net[1], net) > (self.largest_net[0] * self.largest_net[1], self.largest_net) {
            self.largest_net = net;
        }
        self.deviation_max = self.deviation_max.max(deviation);
        self.edge_gap_max = self.edge_gap_max.max(edge_gap);
    }
}

impl Report {
    /// The number of bodies written in each form.
    pub fn bodies_written(&self) -> BTreeMap<BodyForm, usize> {
        self.bodies.iter().fold(BTreeMap::new(), |mut counts, b| {
            *counts.entry(b.form).or_default() += 1;
            counts
        })
    }
}

impl fmt::Display for BodyForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Solid => "solid",
            Self::Sheet => "sheet",
            Self::SolidAsSurfaceModel => "solid as surface model",
        })
    }
}

impl fmt::Display for BodySkip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Wire => "wire",
            Self::Acorn => "acorn",
            Self::General => "general",
            Self::UnknownType => "unknown body type",
            Self::NoFace => "no face written",
        })
    }
}

impl fmt::Display for Omission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSurface => "no surface",
            Self::GeneralRegion => "outside a writable solid region",
            Self::IntersectionCurve => "INTERSECTION curve",
            Self::SpCurve => "SP-curve edge",
            Self::NoEdgeCurve => "edge without a curve",
            Self::VertexOffCurve => "vertex off the curve to fit",
            Self::FitTooLarge => "fit too large",
            Self::CurveNotEvaluated => "curve to fit not evaluated",
            Self::BlendSurface => "blend surface",
            Self::BlendNotEvaluated => "blend not evaluated",
            Self::BlendExtent => "blend extent unavailable",
            Self::ClosedBlend => "closed blend face",
            Self::BlendFitTooLarge => "blend surface fit too large",
            Self::ForeignGeometry => "foreign geometry",
            Self::UnknownGeometry => "unknown geometry",
            Self::BadGeometry => "unusable geometry",
            Self::BadTopology => "unusable topology",
        })
    }
}

impl fmt::Display for FitSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Intersection => "INTERSECTION",
            Self::SpCurve => "SP_CURVE",
            Self::TolerantEdge => "tolerant edge",
        })
    }
}

/// `key count, key count`, or `none`.
fn counts<K: fmt::Display>(
    f: &mut fmt::Formatter<'_>,
    items: impl Iterator<Item = (K, usize)>,
) -> fmt::Result {
    let mut any = false;
    for (key, count) in items {
        if any {
            f.write_str(", ")?;
        }
        write!(f, "{key} {count}")?;
        any = true;
    }
    if !any {
        f.write_str("none")?;
    }
    writeln!(f)
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "streams: {} ({} cut short)",
            self.streams, self.streams_cut_short
        )?;
        f.write_str("bodies written: ")?;
        counts(f, self.bodies_written().into_iter())?;
        f.write_str("bodies skipped: ")?;
        counts(f, self.bodies_skipped.iter().map(|(k, &n)| (k, n)))?;
        writeln!(f, "faces written: {}", self.faces_written)?;
        f.write_str("faces left out: ")?;
        counts(f, self.faces_left_out.iter().map(|(k, &n)| (k, n)))?;
        writeln!(f, "bodies coloured: {}", self.bodies_coloured)?;
        writeln!(
            f,
            "hole threads: {} ({} with no bore)",
            self.hole_threads + self.hole_threads_unplaced,
            self.hole_threads_unplaced
        )?;
        writeln!(
            f,
            "cosmetic threads: {} ({} with no cylinder)",
            self.cosmetic_threads + self.cosmetic_threads_unplaced,
            self.cosmetic_threads_unplaced
        )?;
        writeln!(f, "faces coloured: {}", self.faces_coloured)?;
        f.write_str("geometry written: ")?;
        counts(f, self.geometry.iter().map(|(k, &n)| (k, n)))?;
        writeln!(f, "ring edges given a vertex: {}", self.ring_vertices)?;
        writeln!(f, "faces with no loops: {}", self.loopless_faces)?;
        writeln!(
            f,
            "outer shells chosen by box: {}",
            self.outer_shells_by_box
        )?;
        writeln!(f, "assemblies written: {}", self.assemblies_written)?;
        writeln!(f, "instances placed: {}", self.instances_placed)?;
        writeln!(f, "instances not rigid: {}", self.instances_not_rigid)?;
        writeln!(f, "instances not placed: {}", self.instances_not_placed)?;
        if let Some(assembly) = &self.solidworks_assembly {
            writeln!(f, "components found: {}", assembly.components_found)?;
            writeln!(f, "components missing: {}", assembly.components_missing)?;
            writeln!(
                f,
                "components left out: {}",
                assembly.components_left_out.values().sum::<usize>()
            )?;
            for warning in assembly.warnings() {
                writeln!(f, "{warning}")?;
            }
        }
        f.write_str("model issues: ")?;
        counts(f, self.issues.iter().map(|(k, &n)| (format!("{k:?}"), n)))?;
        writeln!(f, "isoparametric edges: {}", self.isoparametric_edges)?;
        writeln!(
            f,
            "largest isoparametric vertex gap closed: {:e} m",
            self.isoparametric_vertex_gap_max
        )?;
        f.write_str("curves fitted: ")?;
        counts(f, self.curves_fitted.iter().map(|(k, &n)| (k, n)))?;
        writeln!(f, "largest fit deviation: {:e} m", self.fit_deviation_max)?;
        writeln!(
            f,
            "largest vertex gap closed by a fit: {:e} m",
            self.fit_vertex_gap_max
        )?;
        writeln!(
            f,
            "most control points in a fit: {}",
            self.fit_control_points_max
        )?;
        f.write_str("fits by deviation (m, at most): ")?;
        counts(
            f,
            self.fit_deviations
                .iter()
                .map(|(k, &n)| (format!("1e{k}"), n)),
        )?;
        f.write_str("fits by control points (at most): ")?;
        counts(f, self.fit_sizes.iter().map(|(k, &n)| (k, n)))?;
        let blend = &self.blend_fits;
        writeln!(f, "blend surfaces fitted: {}", blend.surfaces)?;
        writeln!(
            f,
            "largest blend fit deviation: {:e} m",
            blend.deviation_max
        )?;
        writeln!(
            f,
            "largest blend control net: {} x {}",
            blend.largest_net[0], blend.largest_net[1]
        )?;
        writeln!(f, "largest blend edge gap: {:e} m", blend.edge_gap_max)?;
        f.write_str("blend fits by deviation (m, at most): ")?;
        counts(
            f,
            blend.deviations.iter().map(|(k, &n)| (format!("1e{k}"), n)),
        )?;
        f.write_str("blend fits by control points (at most): ")?;
        counts(f, blend.sizes.iter().map(|(k, &n)| (k, n)))
    }
}
