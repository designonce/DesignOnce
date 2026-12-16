/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Bodies, shells, faces, loops, edges and vertices of one XT stream as STEP topology.
//!
//! A face is written whole or not at all: when anything it needs cannot be written, the
//! instances made for it are removed and the face is counted in the report by the reason.

mod assembly;

pub(crate) use assembly::RIGID_TOLERANCE;
mod blend;
mod colour;
mod fitted;
mod geometry;
mod isoparametric;
mod threads;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::VecDeque;

use golf_step::Id;
use golf_step::Value;
use golf_sw_features::Appearance;
use golf_xt::XtFile;
use golf_xt::model::Body;
use golf_xt::model::BodyId;
use golf_xt::model::BodyType;
use golf_xt::model::CurveId;
use golf_xt::model::EdgeId;
use golf_xt::model::FaceId;
use golf_xt::model::FaceSide;
use golf_xt::model::LoopKind;
use golf_xt::model::Model;
use golf_xt::model::Part;
use golf_xt::model::Region;
use golf_xt::model::RegionKind;
use golf_xt::model::Sense;
use golf_xt::model::ShellId;
use golf_xt::model::SurfaceId;
use golf_xt::model::Vec3;
use golf_xt::model::VertexId;
use golf_xt::model::consistency;

use self::colour::Colours;
pub(crate) use self::threads::Threads;
use crate::report::BodyForm;
use crate::report::BodySkip;
use crate::report::FitSource;
use crate::report::Omission;
use crate::report::Report;
use crate::report::WrittenBody;
use crate::writer::MM_PER_M;
use crate::writer::Writer;
use crate::writer::logical;
use crate::writer::r;
use crate::writer::refs;
use crate::writer::s;

/// The samples per edge of the face integrals that give a shell's signed volume; only its sign
/// is used.
const VOLUME_SAMPLES: usize = 24;

/// Converts the bodies of one stream into `writer`, adding to `report`.
pub(crate) fn stream(
    file: &XtFile,
    index: usize,
    fit_tolerance: f64,
    appearances: &[Appearance],
    threads: &mut Threads,
    writer: &mut Writer,
    report: &mut Report,
) {
    let model = Model::build(file);
    report.streams += 1;
    for (kind, count) in model.issue_counts() {
        *report.issues.entry(kind).or_default() += count;
    }
    let mut converter = Converter {
        model: &model,
        writer,
        stream: index,
        vertices: HashMap::new(),
        edges: HashMap::new(),
        curves: HashMap::new(),
        surfaces: HashMap::new(),
        tally: Tally::default(),
        fit_tolerance,
        colours: Colours::default(),
        threads,
    };
    let bodies = converter.bodies();
    converter.colours = Colours::new(&model, &bodies, appearances);
    for body in bodies {
        converter.body(body, report);
    }
    converter.assemblies(report);
    converter.tally.add_to(report);
}

/// The counts that removing a face's instances must undo.
#[derive(Clone, Debug, Default)]
struct Tally {
    faces_written: usize,
    faces_left_out: BTreeMap<Omission, usize>,
    geometry: BTreeMap<String, usize>,
    isoparametric_edges: usize,
    isoparametric_vertex_gap_max: f64,
    ring_vertices: usize,
    loopless_faces: usize,
    outer_shells_by_box: usize,
    curves_fitted: BTreeMap<FitSource, usize>,
    fit_deviation_max: f64,
    fit_vertex_gap_max: f64,
    fit_control_points_max: usize,
    fit_deviations: BTreeMap<i32, usize>,
    fit_sizes: BTreeMap<usize, usize>,
    blend_fits: crate::report::BlendFits,
}

impl Tally {
    fn add_to(self, report: &mut Report) {
        report.blend_fits.merge(self.blend_fits);
        report.faces_written += self.faces_written;
        for (k, n) in self.faces_left_out {
            *report.faces_left_out.entry(k).or_default() += n;
        }
        for (k, n) in self.geometry {
            *report.geometry.entry(k).or_default() += n;
        }
        report.isoparametric_edges += self.isoparametric_edges;
        report.isoparametric_vertex_gap_max = report
            .isoparametric_vertex_gap_max
            .max(self.isoparametric_vertex_gap_max);
        report.ring_vertices += self.ring_vertices;
        report.loopless_faces += self.loopless_faces;
        report.outer_shells_by_box += self.outer_shells_by_box;
        for (k, n) in self.curves_fitted {
            *report.curves_fitted.entry(k).or_default() += n;
        }
        report.fit_deviation_max = report.fit_deviation_max.max(self.fit_deviation_max);
        report.fit_vertex_gap_max = report.fit_vertex_gap_max.max(self.fit_vertex_gap_max);
        report.fit_control_points_max = report
            .fit_control_points_max
            .max(self.fit_control_points_max);
        for (k, n) in self.fit_deviations {
            *report.fit_deviations.entry(k).or_default() += n;
        }
        for (k, n) in self.fit_sizes {
            *report.fit_sizes.entry(k).or_default() += n;
        }
    }
}

/// The state to return to when a face or body cannot be written.
struct Checkpoint {
    len: usize,
    tally: Tally,
}

struct Converter<'m, 'f, 'w> {
    model: &'m Model<'f>,
    writer: &'w mut Writer,
    stream: usize,
    /// The STEP instance written for each XT node, by node index.
    vertices: HashMap<u32, Id>,
    edges: HashMap<u32, Id>,
    curves: HashMap<u32, Id>,
    surfaces: HashMap<u32, geometry::StepSurface>,
    tally: Tally,
    /// How far a fitted edge curve may be from the curve it approximates, in metres.
    fit_tolerance: f64,
    colours: Colours,
    threads: &'w mut Threads,
}

impl Converter<'_, '_, '_> {
    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            len: self.writer.len(),
            tally: self.tally.clone(),
        }
    }

    fn rollback(&mut self, to: Checkpoint) {
        self.writer.truncate(to.len);
        let kept = |id: &Id| id.0 <= to.len as u64;
        self.vertices.retain(|_, id| kept(id));
        self.edges.retain(|_, id| kept(id));
        self.curves.retain(|_, id| kept(id));
        self.surfaces.retain(|_, surface| kept(&surface.id));
        self.tally = to.tally;
    }

    /// The bodies of the stream's parts, each once, with the bodies of assemblies' instances.
    /// Each is written once; [`Self::assemblies`] then places it for each instance.
    fn bodies(&self) -> Vec<BodyId> {
        let model = self.model;
        let mut bodies = Vec::new();
        let mut seen_bodies = BTreeSet::new();
        let mut seen_assemblies = BTreeSet::new();
        let mut queue: VecDeque<Part> = model.parts().iter().copied().collect();
        while let Some(part) = queue.pop_front() {
            match part {
                Part::Body(b) => {
                    if seen_bodies.insert(b) {
                        bodies.push(b);
                    }
                }
                Part::Assembly(a) => {
                    if !seen_assemblies.insert(a) {
                        continue;
                    }
                    let Some(assembly) = model.assembly(a) else {
                        continue;
                    };
                    for &i in &assembly.instances {
                        if let Some(part) = model.instance(i).and_then(|i| i.part) {
                            queue.push_back(part);
                        }
                    }
                }
            }
        }
        bodies
    }

    fn body(&mut self, id: BodyId, report: &mut Report) {
        let model = self.model;
        let Some(body) = model.body(id) else {
            return;
        };
        let skip = match body.body_type {
            BodyType::Solid => return self.solid(body, report),
            BodyType::Sheet => return self.sheet(body, report),
            BodyType::Wire if body.is_acorn(model) => BodySkip::Acorn,
            BodyType::Wire => BodySkip::Wire,
            BodyType::General => return self.general(body, report),
            BodyType::Other(_) => BodySkip::UnknownType,
        };
        *report.bodies_skipped.entry(skip).or_default() += 1;
    }

    /// Writes each solid region as a solid; when a face cannot be written, the whole body as a
    /// surface model of the faces that can.
    fn solid(&mut self, body: &Body, report: &mut Report) {
        let model = self.model;
        let regions: Vec<&Region> = body
            .regions
            .iter()
            .filter_map(|&r| model.region(r))
            .filter(|r| r.kind == RegionKind::Solid && !r.exterior)
            .collect();
        let plans: Vec<(ShellId, Vec<ShellId>)> = regions
            .iter()
            .filter_map(|r| self.outer_and_voids(r))
            .collect();
        let start = self.checkpoint();
        if let Some((items, faces)) = self.solids(&plans) {
            if faces.is_empty() {
                self.rollback(start);
                *report.bodies_skipped.entry(BodySkip::NoFace).or_default() += 1;
                return;
            }
            self.finish_body(
                body,
                BodyForm::Solid,
                "ADVANCED_BREP_SHAPE_REPRESENTATION",
                items,
                faces,
                report,
            );
            return;
        }
        self.rollback(start);
        let shells = plans
            .iter()
            .flat_map(|(outer, voids)| {
                std::iter::once((*outer, true)).chain(voids.iter().map(|&v| (v, false)))
            })
            .collect::<Vec<_>>();
        self.surface_model(body, &shells, BodyForm::SolidAsSurfaceModel, report);
    }

    fn general(&mut self, body: &Body, report: &mut Report) {
        let model = self.model;
        let mut items = Vec::new();
        let mut written = Vec::new();
        let mut failures = BTreeMap::new();
        for region in body.regions.iter().filter_map(|&id| model.region(id)) {
            if region.exterior
                || region.kind != RegionKind::Solid
                || region.shells.is_empty()
                || !region
                    .shells
                    .iter()
                    .all(|&shell| self.region_shell_closed(shell))
            {
                continue;
            }
            let start = self.checkpoint();
            let Some((outer, voids)) = self.outer_and_voids(region) else {
                continue;
            };
            let mut region_faces = Vec::new();
            match self.solid_region(outer, &voids, &mut region_faces) {
                Ok(item) => {
                    items.push(item);
                    written.extend(region_faces);
                }
                Err((face, omission)) => {
                    self.rollback(start);
                    failures.insert(face, omission);
                }
            }
        }

        let unique: BTreeSet<_> = written.iter().map(|&(face, _)| face).collect();
        self.tally.faces_written -= written.len() - unique.len();
        for face in body.faces.iter().filter(|f| !unique.contains(f)) {
            let reason = failures
                .get(face)
                .copied()
                .unwrap_or(Omission::GeneralRegion);
            *self.tally.faces_left_out.entry(reason).or_default() += 1;
        }
        if items.is_empty() {
            *report.bodies_skipped.entry(BodySkip::General).or_default() += 1;
            return;
        }
        self.finish_body(
            body,
            BodyForm::Solid,
            "ADVANCED_BREP_SHAPE_REPRESENTATION",
            items,
            written,
            report,
        );
    }

    fn region_shell_closed(&self, shell: ShellId) -> bool {
        let model = self.model;
        let Some(shell) = model.shell(shell) else {
            return false;
        };
        if !shell.wireframe_edges.is_empty() || shell.acorn_vertex.is_some() {
            return false;
        }
        let mut faces = BTreeSet::new();
        let mut uses = BTreeMap::new();
        for (face, side) in shell.faces() {
            if !faces.insert(face) {
                return false;
            }
            let Some(face) = model.face(face) else {
                return false;
            };
            let mut face_has_edges = false;
            for &loop_id in &face.loops {
                let Some(boundary) = model.loop_(loop_id) else {
                    return false;
                };
                if boundary.kind == LoopKind::Fins && boundary.fins.is_empty() {
                    return false;
                }
                for &fin in &boundary.fins {
                    let Some(fin) = model.fin(fin) else {
                        return false;
                    };
                    let Some(edge) = fin.edge else {
                        return false;
                    };
                    face_has_edges = true;
                    let forward = (side == FaceSide::Back) == (fin.sense == Sense::Positive);
                    let directions = uses.entry(edge).or_insert([false; 2]);
                    if std::mem::replace(&mut directions[usize::from(forward)], true) {
                        return false;
                    }
                }
            }
            if !face_has_edges && shell.faces().take(2).count() > 1 {
                return false;
            }
        }
        if uses.is_empty() {
            let mut faces = faces.into_iter();
            let (Some(face), None) = (faces.next(), faces.next()) else {
                return false;
            };
            return model
                .face(face)
                .and_then(|face| face.surface)
                .is_some_and(|surface| {
                    model.surface_domain(surface).is_ok_and(|domain| {
                        (domain.u_period.is_some() && domain.v_period.is_some())
                            || (domain.u_period.is_some() && domain.v_degenerate == [true; 2])
                            || (domain.v_period.is_some() && domain.u_degenerate == [true; 2])
                    })
                });
        }
        uses.values().all(|directions| *directions == [true; 2])
    }

    /// The solid items of the regions, or `None` at the first face that cannot be written.
    #[allow(clippy::type_complexity)]
    fn solids(
        &mut self,
        plans: &[(ShellId, Vec<ShellId>)],
    ) -> Option<(Vec<Id>, Vec<(FaceId, Id)>)> {
        let mut written = Vec::new();
        let items = plans
            .iter()
            .map(|(outer, voids)| self.solid_region(*outer, voids, &mut written))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        Some((items, written))
    }

    fn solid_region(
        &mut self,
        outer: ShellId,
        voids: &[ShellId],
        written: &mut Vec<(FaceId, Id)>,
    ) -> Result<Id, (FaceId, Omission)> {
        let faces = self.all_faces(outer, false, written)?;
        let shell = self.writer.add("CLOSED_SHELL", vec![s(""), refs(&faces)]);
        if voids.is_empty() {
            return Ok(self
                .writer
                .add("MANIFOLD_SOLID_BREP", vec![s(""), r(shell)]));
        }
        let mut oriented = Vec::new();
        for &void in voids {
            // The oriented shell reverses the faces of its closed shell.
            let faces = self.all_faces(void, true, written)?;
            let closed = self.writer.add("CLOSED_SHELL", vec![s(""), refs(&faces)]);
            oriented.push(self.writer.add(
                "ORIENTED_CLOSED_SHELL",
                vec![s(""), Value::Derived, r(closed), logical(false)],
            ));
        }
        Ok(self
            .writer
            .add("BREP_WITH_VOIDS", vec![s(""), r(shell), refs(&oriented)]))
    }

    fn all_faces(
        &mut self,
        shell: ShellId,
        turned: bool,
        written: &mut Vec<(FaceId, Id)>,
    ) -> Result<Vec<Id>, (FaceId, Omission)> {
        let mut ids = Vec::new();
        if let Some(shell) = self.model.shell(shell) {
            for (face, side) in shell.faces() {
                let id = self
                    .face(face, turned != (side == FaceSide::Front))
                    .map_err(|reason| (face, reason))?;
                ids.push(id);
                written.push((face, id));
            }
        }
        Ok(ids)
    }

    fn sheet(&mut self, body: &Body, report: &mut Report) {
        let model = self.model;
        let mut shells = Vec::new();
        for region in body.regions.iter().filter_map(|&r| model.region(r)) {
            for &shell in &region.shells {
                if !shells.contains(&(shell, true)) {
                    shells.push((shell, true));
                }
            }
        }
        self.surface_model(body, &shells, BodyForm::Sheet, report);
    }

    /// Writes the shells' faces as a `SHELL_BASED_SURFACE_MODEL`: each shell an `OPEN_SHELL`, or
    /// a `CLOSED_SHELL` where it may close, has every face written and is closed.
    fn surface_model(
        &mut self,
        body: &Body,
        shells: &[(ShellId, bool)],
        form: BodyForm,
        report: &mut Report,
    ) {
        let mut seen = BTreeSet::new();
        let mut items = Vec::new();
        let mut written = Vec::new();
        for &(shell, may_close) in shells {
            let mut ids = Vec::new();
            let mut complete = true;
            for f in self.model.shell_faces(shell) {
                if !seen.insert(f) {
                    continue;
                }
                match self.face(f, false) {
                    Ok(id) => {
                        ids.push(id);
                        written.push((f, id));
                    }
                    Err(reason) => {
                        complete = false;
                        *self.tally.faces_left_out.entry(reason).or_default() += 1;
                    }
                }
            }
            if ids.is_empty() {
                continue;
            }
            let closed = may_close && complete && self.closed(shell);
            let name = if closed { "CLOSED_SHELL" } else { "OPEN_SHELL" };
            items.push(self.writer.add(name, vec![s(""), refs(&ids)]));
        }
        if items.is_empty() {
            *report.bodies_skipped.entry(BodySkip::NoFace).or_default() += 1;
            return;
        }
        let model_item = self
            .writer
            .add("SHELL_BASED_SURFACE_MODEL", vec![s(""), refs(&items)]);
        self.finish_body(
            body,
            form,
            "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
            vec![model_item],
            written,
            report,
        );
    }

    /// Writes the representation and product of a body whose items are written.
    fn finish_body(
        &mut self,
        body: &Body,
        form: BodyForm,
        representation: &str,
        items: Vec<Id>,
        faces: Vec<(FaceId, Id)>,
        report: &mut Report,
    ) {
        let precision = body
            .res_linear
            .filter(|p| p.is_finite() && *p > 0.0)
            .unwrap_or(self.model.precision());
        let context = self.writer.context(precision * MM_PER_M);
        let mut members = vec![self.writer.world()];
        members.extend(&items);
        let rep = self
            .writer
            .add(representation, vec![s(""), refs(&members), r(context)]);
        let styles = self.colours.styles(self.model, body.id, &faces);
        let mut styled: Vec<(Id, colour::Rgb)> = styles
            .body
            .map(|colour| items.iter().map(move |&item| (item, colour)))
            .into_iter()
            .flatten()
            .collect();
        styled.extend(&styles.faces);
        self.writer.styled_items(context, &styled);
        report.bodies_coloured += usize::from(styles.body.is_some());
        report.faces_coloured += styles.faces.len();
        let name = self.product_name(body, report);
        let (product_definition, shape) = self.writer.product(&name, rep);
        let body_shape = threads::Body {
            shape,
            representation: rep,
            context,
        };
        self.threads
            .body(self.model, self.writer, body_shape, &faces, precision);
        report.bodies.push(WrittenBody {
            stream: self.stream,
            body: body.id,
            form,
            product_definition,
            representation: rep,
            items,
            faces,
        });
    }

    /// The product's name. Names from the file's attributes are not read yet.
    fn product_name(&self, _body: &Body, report: &Report) -> String {
        format!("body {}", report.bodies.len() + 1)
    }

    /// Whether every edge of the shell's faces has two fins, both on faces of the shell, and the
    /// shell has no wireframe edges.
    fn closed(&self, shell: ShellId) -> bool {
        let model = self.model;
        let Some(s) = model.shell(shell) else {
            return false;
        };
        if !s.wireframe_edges.is_empty() {
            return false;
        }
        let faces: BTreeSet<FaceId> = model.shell_faces(shell).into_iter().collect();
        faces.iter().flat_map(|&f| model.face_edges(f)).all(|e| {
            let fins: Vec<_> = model.edge_fins(e).collect();
            fins.len() == 2
                && fins
                    .iter()
                    .all(|f| model.fin_face(f.id).is_some_and(|f| faces.contains(&f)))
        })
    }

    /// A solid region's outer shell and its voids: the shell with positive signed volume when
    /// exactly one has it and the others are negative, else the shell with the largest box.
    fn outer_and_voids(&mut self, region: &Region) -> Option<(ShellId, Vec<ShellId>)> {
        let shells: Vec<ShellId> = region
            .shells
            .iter()
            .copied()
            .filter(|&s| self.model.shell(s).is_some())
            .collect();
        let others = |outer: ShellId| -> Vec<ShellId> {
            shells.iter().copied().filter(|&s| s != outer).collect()
        };
        match shells.as_slice() {
            [] => return None,
            [only] => return Some((*only, Vec::new())),
            _ => {}
        }
        let volumes: Option<Vec<f64>> = shells.iter().map(|&s| self.shell_volume(s)).collect();
        if let Some(volumes) = volumes {
            let positive: Vec<usize> = (0..volumes.len()).filter(|&i| volumes[i] > 0.0).collect();
            if let [i] = positive.as_slice()
                && volumes.iter().filter(|&&v| v < 0.0).count() == volumes.len() - 1
            {
                return Some((shells[*i], others(shells[*i])));
            }
        }
        self.tally.outer_shells_by_box += 1;
        let outer = shells
            .iter()
            .copied()
            .max_by(|&a, &b| self.box_size(a).total_cmp(&self.box_size(b)))?;
        Some((outer, others(outer)))
    }

    /// Three times the volume the shell encloses, signed by its faces' normals seen from its
    /// region: negative for a void.
    fn shell_volume(&self, shell: ShellId) -> Option<f64> {
        let model = self.model;
        let origin = model
            .shell_vertices(shell)
            .first()
            .and_then(|&v| model.vertex(v)?.point)
            .unwrap_or([0.0; 3]);
        model.shell(shell)?.faces().try_fold(0.0, |sum, (f, side)| {
            let integrals = consistency::face_integrals(model, f, origin, VOLUME_SAMPLES).ok()?;
            Some(match side {
                FaceSide::Back => sum + integrals.flux,
                FaceSide::Front => sum - integrals.flux,
            })
        })
    }

    /// The diagonal of the box of the shell's vertices and of a point on each ring edge.
    fn box_size(&self, shell: ShellId) -> f64 {
        let model = self.model;
        let vertices = model
            .shell_vertices(shell)
            .into_iter()
            .filter_map(|v| model.vertex(v)?.point);
        let rings = model.shell_edges(shell).into_iter().filter_map(|e| {
            let edge = model.edge(e)?;
            if edge.start.is_some() || edge.end.is_some() {
                return None;
            }
            let bounds = model.edge_bounds(e).ok()?;
            Some(model.curve_eval(bounds.curve, bounds.start).ok()?.point)
        });
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in vertices.chain(rings) {
            for d in 0..3 {
                lo[d] = lo[d].min(p[d]);
                hi[d] = hi[d].max(p[d]);
            }
        }
        let size = norm(sub(hi, lo));
        if size.is_finite() { size } else { 0.0 }
    }

    /// Writes a face, turned over when `turned`, or removes what was made for it.
    fn face(&mut self, face: FaceId, turned: bool) -> Result<Id, Omission> {
        let start = self.checkpoint();
        match self.face_entities(face, turned) {
            Ok(id) => {
                self.tally.faces_written += 1;
                Ok(id)
            }
            Err(reason) => {
                self.rollback(start);
                Err(reason)
            }
        }
    }

    fn face_entities(&mut self, face: FaceId, turned: bool) -> Result<Id, Omission> {
        let model = self.model;
        let f = model.face(face).ok_or(Omission::BadTopology)?;
        let surface_id = f.surface.ok_or(Omission::NoSurface)?;
        let surface = model.surface(surface_id).ok_or(Omission::NoSurface)?;
        let step_surface = match &surface.kind {
            golf_xt::model::SurfaceKind::BlendedEdge(_) => self.blend_surface(f, surface_id)?,
            _ => self.surface(surface_id)?,
        };
        // The face normal is the natural normal times the surface's and the face's senses.
        let same_sense = ((f.sense == surface.sense) != step_surface.reversed) != turned;
        let mut bounds = Vec::new();
        for &l in &f.loops {
            let lp = model.loop_(l).ok_or(Omission::BadTopology)?;
            let bound = match lp.kind {
                LoopKind::Vertex(v) => {
                    let vertex = self.vertex(v)?;
                    self.writer.add("VERTEX_LOOP", vec![s(""), r(vertex)])
                }
                LoopKind::Fins => {
                    if lp.fins.is_empty() {
                        return Err(Omission::BadTopology);
                    }
                    let mut oriented = Vec::new();
                    for &fin_id in &lp.fins {
                        let fin = model.fin(fin_id).ok_or(Omission::BadTopology)?;
                        let edge = self.edge(fin.edge.ok_or(Omission::BadTopology)?)?;
                        oriented.push(self.writer.add(
                            "ORIENTED_EDGE",
                            vec![
                                s(""),
                                Value::Derived,
                                Value::Derived,
                                r(edge),
                                logical(fin.sense == Sense::Positive),
                            ],
                        ));
                    }
                    self.writer.add("EDGE_LOOP", vec![s(""), refs(&oriented)])
                }
            };
            bounds.push(
                self.writer
                    .add("FACE_BOUND", vec![s(""), r(bound), logical(!turned)]),
            );
        }
        if f.loops.is_empty() {
            let point = self.loopless_point(surface_id)?;
            let cartesian = self.writer.point(point);
            let vertex = self.writer.add("VERTEX_POINT", vec![s(""), r(cartesian)]);
            let bound = self.writer.add("VERTEX_LOOP", vec![s(""), r(vertex)]);
            bounds.push(
                self.writer
                    .add("FACE_BOUND", vec![s(""), r(bound), logical(!turned)]),
            );
            self.tally.loopless_faces += 1;
        }
        Ok(self.writer.add(
            "ADVANCED_FACE",
            vec![
                s(""),
                refs(&bounds),
                r(step_surface.id),
                logical(same_sense),
            ],
        ))
    }

    /// The point of a face with no loops: on a degenerate boundary of its surface where there is
    /// one, as at a sphere's pole, else at the low end of its ranges.
    fn loopless_point(&self, surface: SurfaceId) -> Result<Vec3, Omission> {
        let model = self.model;
        let domain = model
            .surface_domain(surface)
            .map_err(|_| Omission::BadGeometry)?;
        let pick = |range: [f64; 2], degenerate: [bool; 2]| {
            if degenerate[1] {
                range[1]
            } else if degenerate[0] || range[0].is_finite() {
                range[0]
            } else if range[1].is_finite() {
                range[1]
            } else {
                0.0
            }
        };
        let u = pick(domain.u, domain.u_degenerate);
        let v = pick(domain.v, domain.v_degenerate);
        let point = model
            .surface_eval(surface, u, v)
            .map_err(|_| Omission::BadGeometry)?
            .point;
        finite_point(point)
    }

    /// The `EDGE_CURVE` of an edge, shared by its fins: on its curve where STEP holds it exactly,
    /// else on a fitted B-spline, as for a tolerant edge, which has no curve.
    fn edge(&mut self, id: EdgeId) -> Result<Id, Omission> {
        if let Some(&done) = self.edges.get(&id.0) {
            return Ok(done);
        }
        let edge = self.model.edge(id).ok_or(Omission::BadTopology)?;
        let step = match edge.curve {
            None => self.tolerant_edge(id)?,
            Some(curve) => match self.fit_source(curve) {
                Some(source) => self.curve_fit_edge(id, source)?,
                None => self.exact_edge(id, curve)?,
            },
        };
        self.edges.insert(id.0, step);
        Ok(step)
    }

    /// The `EDGE_CURVE` of an edge on a curve STEP holds exactly. A ring edge gets one vertex at
    /// the start of its bounds.
    fn exact_edge(&mut self, id: EdgeId, curve_id: CurveId) -> Result<Id, Omission> {
        let model = self.model;
        let edge = model.edge(id).ok_or(Omission::BadTopology)?;
        let curve = self.curve(curve_id)?;
        let direction = model
            .curve_direction(curve_id)
            .map_err(|_| Omission::BadGeometry)?;
        let (start, end) = match (edge.start, edge.end) {
            (Some(a), Some(b)) => (self.vertex(a)?, self.vertex(b)?),
            (Some(v), None) | (None, Some(v)) => {
                let vertex = self.vertex(v)?;
                (vertex, vertex)
            }
            (None, None) => {
                let bounds = model.edge_bounds(id).map_err(|_| Omission::BadGeometry)?;
                let point = model
                    .curve_eval(curve_id, bounds.start)
                    .map_err(|_| Omission::BadGeometry)?
                    .point;
                let cartesian = self.writer.point(finite_point(point)?);
                let vertex = self.writer.add("VERTEX_POINT", vec![s(""), r(cartesian)]);
                self.tally.ring_vertices += 1;
                (vertex, vertex)
            }
        };
        Ok(self.writer.add(
            "EDGE_CURVE",
            vec![
                s(""),
                r(start),
                r(end),
                r(curve),
                logical(direction == Sense::Positive),
            ],
        ))
    }

    fn vertex(&mut self, id: VertexId) -> Result<Id, Omission> {
        if let Some(&done) = self.vertices.get(&id.0) {
            return Ok(done);
        }
        let vertex = self.model.vertex(id).ok_or(Omission::BadTopology)?;
        let point = finite_point(vertex.point.ok_or(Omission::BadTopology)?)?;
        let cartesian = self.writer.point(point);
        let step = self.writer.add("VERTEX_POINT", vec![s(""), r(cartesian)]);
        self.vertices.insert(id.0, step);
        Ok(step)
    }
}

fn finite_point(p: Vec3) -> Result<Vec3, Omission> {
    if p.iter().all(|x| x.is_finite()) {
        Ok(p)
    } else {
        Err(Omission::BadGeometry)
    }
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}
