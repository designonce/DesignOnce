/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Measures how well each file's geometry agrees with its topology, and totals the results.
//!
//! `xt-check [--list FILE] [--worst N] [--files] [--detail] [--seconds N] [--integral-samples N]
//! [FILE...]`. `--list` reads lines of
//! `kind<TAB>name<TAB>producer<TAB>path`; plain arguments are paths with producer `?`. `--files`
//! prints one line per file. `--detail` prints each measurement out of tolerance and each face
//! area. Each face of negative area gets a `NEGATIVE` line.
//!
//! Besides the measures, at the middle of each edge whose two faces meet tangentially it compares
//! the two face normals (surface normal times face sense): in a consistent solid they agree.

use std::collections::BTreeMap;
use std::process::ExitCode;

use golf_xt::XtFile;
use golf_xt::model::CurveId;
use golf_xt::model::EdgeId;
use golf_xt::model::FinId;
use golf_xt::model::Model;
use golf_xt::model::VertexId;
use golf_xt::model::consistency;
use golf_xt::model::consistency::AreaError;
use golf_xt::model::consistency::Entity;
use golf_xt::model::consistency::Measure;
use golf_xt::model::consistency::Measurement;

struct Input {
    path: String,
    producer: String,
}

/// Measurements counted: total, within tolerance, within 10 and 1000 times it.
#[derive(Default, Clone, Copy)]
struct Tally {
    total: usize,
    within: usize,
    within_10: usize,
    within_1000: usize,
}

impl Tally {
    fn add(&mut self, m: &Measurement) {
        self.total += 1;
        self.within += usize::from(m.distance <= m.tolerance);
        self.within_10 += usize::from(m.distance <= 10.0 * m.tolerance);
        self.within_1000 += usize::from(m.distance <= 1000.0 * m.tolerance);
    }

    fn line(&self) -> String {
        let pct = |n: usize| {
            if self.total == 0 {
                0.0
            } else {
                100.0 * n as f64 / self.total as f64
            }
        };
        format!(
            "{:>9} {:>8.3}% {:>8.3}% {:>8.3}%",
            self.total,
            pct(self.within),
            pct(self.within_10),
            pct(self.within_1000)
        )
    }
}

struct Worst {
    ratio: f64,
    distance: f64,
    tolerance: f64,
    file: String,
    what: String,
}

#[derive(Default)]
struct Totals {
    files: usize,
    unreadable: usize,
    cut_short: Vec<String>,
    partial: usize,
    by_measure: BTreeMap<String, Tally>,
    by_type: BTreeMap<(String, String), Tally>,
    by_producer: BTreeMap<(String, String), Tally>,
    failures: BTreeMap<String, usize>,
    worst: Vec<Worst>,
    issues: BTreeMap<String, usize>,
    loops: usize,
    open_loops: usize,
    edges: usize,
    wrong_fins: usize,
    chart_forward: usize,
    chart_backward: usize,
    fin_with: usize,
    fin_against: usize,
    bodies_by_type: BTreeMap<String, usize>,
    closed_solids: usize,
    volume_positive: usize,
    volume_negative: usize,
    volume_missing: usize,
    negative_volume_files: Vec<String>,
    faces: usize,
    area_positive: usize,
    area_negative: usize,
    area_errors: BTreeMap<String, usize>,
    negative_area_types: BTreeMap<String, usize>,
    /// Face area signs by surface type: positive, negative, not computed.
    area_by_type: BTreeMap<String, [usize; 3]>,
    /// Tangent edges by the pair of surface types: normals agreeing, opposed.
    smooth: BTreeMap<(String, String), [usize; 2]>,
    geometry: BTreeMap<String, usize>,
}

fn main() -> ExitCode {
    let mut inputs = Vec::new();
    let mut worst_count = 40;
    let mut per_file = false;
    let mut detail = false;
    let mut seconds: Option<u64> = None;
    let mut integral_samples = consistency::CheckOptions::default().integral_samples;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => {
                let Some(list) = args.next() else {
                    eprintln!("--list needs a file");
                    return ExitCode::FAILURE;
                };
                let Ok(text) = std::fs::read_to_string(&list) else {
                    eprintln!("cannot read {list}");
                    return ExitCode::FAILURE;
                };
                for line in text.lines() {
                    let parts: Vec<&str> = line.split('\t').collect();
                    if let [_, _, producer, path] = parts.as_slice() {
                        inputs.push(Input {
                            path: (*path).to_owned(),
                            producer: (*producer).to_owned(),
                        });
                    }
                }
            }
            "--worst" => worst_count = args.next().and_then(|n| n.parse().ok()).unwrap_or(40),
            "--files" => per_file = true,
            "--detail" => detail = true,
            "--seconds" => seconds = args.next().and_then(|n| n.parse().ok()),
            "--integral-samples" => {
                integral_samples = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(integral_samples);
            }
            _ => inputs.push(Input {
                path: arg,
                producer: "?".to_owned(),
            }),
        }
    }
    let mut totals = Totals::default();
    for (n, input) in inputs.iter().enumerate() {
        eprintln!("[{}/{}] {}", n + 1, inputs.len(), input.path);
        let deadline =
            seconds.map(|s| std::time::Instant::now() + std::time::Duration::from_secs(s));
        check_file(
            input,
            &mut totals,
            per_file,
            detail,
            worst_count,
            deadline,
            integral_samples,
        );
    }
    print(&totals);
    ExitCode::SUCCESS
}

fn curve_label(model: &Model<'_>, id: golf_xt::model::CurveId) -> String {
    use golf_xt::model::CurveKind;
    let Some(c) = model.curve(id) else {
        return "?".to_owned();
    };
    match &c.kind {
        CurveKind::Trimmed(t) => {
            let basis = t.basis.map(|b| curve_label(model, b)).unwrap_or_default();
            format!("TRIMMED({basis})")
        }
        CurveKind::Sp(sp) => {
            let s = sp
                .surface
                .and_then(|s| model.surface(s))
                .map(|s| s.kind.type_name().to_owned())
                .unwrap_or_default();
            format!("SP_CURVE({s})")
        }
        other => other.type_name().to_owned(),
    }
}

fn surface_label(model: &Model<'_>, id: golf_xt::model::SurfaceId) -> String {
    model
        .surface(id)
        .map(|s| s.kind.type_name().to_owned())
        .unwrap_or_else(|| "?".to_owned())
}

fn measure_name(m: Measure) -> &'static str {
    match m {
        Measure::VertexOnCurve => "vertex on curve",
        Measure::VertexOnSurface => "vertex on surface",
        Measure::EdgeOnSurface => "edge sample on surface",
        Measure::FinCurves => "fin curve to fin curve",
        Measure::ChartOnSurface => "chart point on surface",
    }
}

fn check_file(
    input: &Input,
    totals: &mut Totals,
    per_file: bool,
    detail: bool,
    worst_count: usize,
    deadline: Option<std::time::Instant>,
    integral_samples: usize,
) {
    let name = input
        .path
        .rsplit('/')
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("/");
    let Ok(bytes) = std::fs::read(&input.path) else {
        totals.unreadable += 1;
        return;
    };
    let file = match XtFile::parse_partial(&bytes) {
        Ok(file) => file,
        Err(_) => {
            totals.unreadable += 1;
            return;
        }
    };
    if file.stopped().is_some() {
        totals.partial += 1;
    }
    totals.files += 1;
    let model = Model::build(&file);
    for (kind, count) in model.issue_counts() {
        *totals.issues.entry(format!("{kind:?}")).or_default() += count;
    }
    for c in model.curves() {
        *totals
            .geometry
            .entry(c.kind.type_name().to_owned())
            .or_default() += 1;
    }
    for s in model.surfaces() {
        *totals
            .geometry
            .entry(s.kind.type_name().to_owned())
            .or_default() += 1;
    }
    let options = consistency::CheckOptions {
        deadline,
        integral_samples,
        ..consistency::CheckOptions::default()
    };
    let report = consistency::check(&model, &options);
    if report.cut_short {
        totals.cut_short.push(name.clone());
    }
    let mut file_tally = Tally::default();
    for m in &report.measurements {
        file_tally.add(m);
        let measure = measure_name(m.measure).to_owned();
        totals.by_measure.entry(measure.clone()).or_default().add(m);
        let mut types = Vec::new();
        if let Some(c) = m.curve {
            types.push(format!("curve {}", curve_label(&model, c)));
        }
        if let Some(s) = m.surface {
            types.push(format!("surface {}", surface_label(&model, s)));
        }
        for t in &types {
            totals
                .by_type
                .entry((measure.clone(), t.clone()))
                .or_default()
                .add(m);
        }
        totals
            .by_producer
            .entry((input.producer.clone(), measure.clone()))
            .or_default()
            .add(m);
        if detail && m.distance > m.tolerance {
            let extra = match (m.entity, m.curve, m.surface) {
                (Entity::Vertex(v), Some(c), _) => {
                    let vertex = model.vertex(v).and_then(|v| v.point);
                    let blends = vertex
                        .map(|p| {
                            intersection_surfaces(&model, c)
                                .into_iter()
                                .map(|s| blend_detail(&model, s, p))
                                .filter(|d| !d.is_empty())
                                .collect::<Vec<_>>()
                                .join(" | ")
                        })
                        .unwrap_or_default();
                    format!("{} {blends}", intersection_detail(&model, c, v))
                }
                (Entity::Vertex(v), None, Some(s)) => model
                    .vertex(v)
                    .and_then(|v| v.point)
                    .map(|p| blend_detail(&model, s, p))
                    .unwrap_or_default(),
                (Entity::Curve(c), Some(_), Some(s)) => chart_point_near(&model, c, s, m.distance)
                    .map(|(i, p)| format!("chart point {i} {}", blend_detail(&model, s, p)))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            println!(
                "OUT\t{}\t#{}\t{}\t{:.3e}\t{extra}",
                measure,
                entity_index(m.entity),
                types.join(" "),
                m.distance
            );
        }
        if m.distance > m.tolerance {
            let ratio = m.distance / m.tolerance;
            let worst_min = totals.worst.last().map_or(0.0, |w| w.ratio);
            if totals.worst.len() < worst_count || ratio > worst_min {
                totals.worst.push(Worst {
                    ratio,
                    distance: m.distance,
                    tolerance: m.tolerance,
                    file: name.clone(),
                    what: format!(
                        "{} #{} {}",
                        measure,
                        entity_index(m.entity),
                        types.join(" ")
                    ),
                });
                totals.worst.sort_by(|a, b| b.ratio.total_cmp(&a.ratio));
                totals.worst.truncate(worst_count);
            }
        }
    }
    for f in &report.failures {
        if detail {
            println!(
                "FAILED\t{}\t#{}\t{}",
                measure_name(f.measure),
                entity_index(f.entity),
                f.error
            );
        }
        let key = format!("{}: {}", measure_name(f.measure), error_kind(&f.error));
        *totals.failures.entry(key).or_default() += 1;
    }
    totals.loops += report.loops;
    totals.open_loops += report.open_loops.len();
    totals.edges += report.edges;
    totals.wrong_fins += report.wrong_fins.len();
    totals.chart_forward += report.chart_segments_forward;
    totals.chart_backward += report.chart_segments_backward;
    totals.fin_with += report.fin_curves_with_fin;
    totals.fin_against += report.fin_curves_against_fin;
    let smooth_faces = smooth_edges(
        &model,
        totals,
        deadline.map(|d| d + std::time::Duration::from_secs(30)),
    );
    let mut volumes = Vec::new();
    for b in &report.bodies {
        *totals
            .bodies_by_type
            .entry(format!("{:?}", b.body_type))
            .or_default() += 1;
        for (face, area) in &b.face_areas {
            totals.faces += 1;
            let surface = model
                .face(*face)
                .and_then(|f| f.surface)
                .map(|s| surface_label(&model, s))
                .unwrap_or_default();
            if detail {
                let f = model.face(*face);
                let extra = match f.and_then(|f| model.surface(f.surface?)).map(|s| &s.kind) {
                    Some(golf_xt::model::SurfaceKind::BlendedEdge(b)) => format!(
                        "spine {:?} {:?} range {:?} supports {:?}",
                        b.spine
                            .and_then(|c| model.curve(c))
                            .map(|c| c.kind.type_name().to_owned()),
                        b.spine.and_then(|c| model.curve(c)).map(|c| c.sense),
                        b.range,
                        b.surfaces.map(|s| s.map(|s| surface_label(&model, s))),
                    ),
                    _ => String::new(),
                };
                println!(
                    "AREA\tface #{}\t{surface}\tface sense {:?}\tsurface sense {:?}\tloops {}\t{:?}\t{extra}",
                    face.0,
                    f.map(|f| f.sense),
                    f.and_then(|f| model.surface(f.surface?)).map(|s| s.sense),
                    f.map_or(0, |f| f.loops.len()),
                    area
                );
            }
            let by_type = totals.area_by_type.entry(surface.clone()).or_default();
            match area {
                Ok(a) if *a >= 0.0 => {
                    totals.area_positive += 1;
                    by_type[0] += 1;
                }
                Ok(a) => {
                    totals.area_negative += 1;
                    by_type[1] += 1;
                    println!(
                        "NEGATIVE\t{name}\tface #{}\t{surface}\tarea {a:.4e}\t{}",
                        face.0,
                        negative_detail(&model, b, *face, &smooth_faces)
                    );
                    *totals.negative_area_types.entry(surface).or_default() += 1;
                }
                Err(e) => {
                    by_type[2] += 1;
                    *totals.area_errors.entry(area_error_kind(e)).or_default() += 1;
                }
            }
        }
        if b.closed {
            totals.closed_solids += 1;
            match b.volume {
                Some(v) if v > 0.0 => totals.volume_positive += 1,
                Some(_) => {
                    totals.volume_negative += 1;
                    totals
                        .negative_volume_files
                        .push(format!("{name} body #{}", b.body.0));
                }
                None => totals.volume_missing += 1,
            }
        }
        volumes.push(b.volume);
    }
    if per_file {
        let vols: Vec<String> = volumes
            .iter()
            .map(|v| v.map_or("-".to_owned(), |v| format!("{v:.6e}")))
            .collect();
        println!(
            "FILE\t{name}\t{}\t{}\topen_loops={}\twrong_fins={}\tfailures={}\tvolumes=[{}]",
            input.producer,
            file_tally.line(),
            report.open_loops.len(),
            report.wrong_fins.len(),
            report.failures.len(),
            vols.join(",")
        );
    }
}

type Vec3 = [f64; 3];

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The normal of a face (surface normal times face sense) at the point of its surface nearest
/// `p`, if that point is within 1e-5 m.
fn face_normal(model: &Model<'_>, face: golf_xt::model::FaceId, p: Vec3) -> Option<Vec3> {
    let f = model.face(face)?;
    let s = f.surface?;
    let found = model.surface_project(s, p, None).ok()?;
    if found.distance > 1e-5 {
        return None;
    }
    let n = model.surface_eval(s, found.u, found.v).ok()?.normal?;
    let k = f.sense.sign();
    Some([n[0] * k, n[1] * k, n[2] * k])
}

/// Compares the face normals across each edge with two faces that meet tangentially at its
/// middle; tallies agreeing and opposed pairs by surface types, and returns them per face. Stops
/// at `deadline`.
fn smooth_edges(
    model: &Model<'_>,
    totals: &mut Totals,
    deadline: Option<std::time::Instant>,
) -> BTreeMap<u32, [usize; 2]> {
    let mut per_face: BTreeMap<u32, [usize; 2]> = BTreeMap::new();
    for e in model.edges() {
        if deadline.is_some_and(|d| std::time::Instant::now() > d) {
            break;
        }
        if e.curve.is_none() {
            continue;
        }
        let faces = model.edge_faces(e.id);
        let [fa, fb] = faces.as_slice() else {
            continue;
        };
        let Ok(bounds) = model.edge_bounds(e.id) else {
            continue;
        };
        let Ok(mid) = model.curve_eval(bounds.curve, (bounds.start + bounds.end) / 2.0) else {
            continue;
        };
        let (Some(na), Some(nb)) = (
            face_normal(model, *fa, mid.point),
            face_normal(model, *fb, mid.point),
        ) else {
            continue;
        };
        let d = dot(na, nb);
        if d.abs() < 0.999 {
            continue;
        }
        let k = usize::from(d < 0.0);
        let label = |f: golf_xt::model::FaceId| {
            model
                .face(f)
                .and_then(|f| f.surface)
                .map(|s| surface_label(model, s))
                .unwrap_or_default()
        };
        let (mut ta, mut tb) = (label(*fa), label(*fb));
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        totals.smooth.entry((ta, tb)).or_default()[k] += 1;
        per_face.entry(fa.0).or_default()[k] += 1;
        per_face.entry(fb.0).or_default()[k] += 1;
    }
    per_face
}

/// What is known about a face of negative area: senses, tangent edges whose normals agree or
/// oppose, the surface's parameters, and the body's volume with and without the face flipped.
fn negative_detail(
    model: &Model<'_>,
    body: &consistency::BodyCheck,
    face: golf_xt::model::FaceId,
    smooth: &BTreeMap<u32, [usize; 2]>,
) -> String {
    use golf_xt::model::SurfaceKind;
    let Some(f) = model.face(face) else {
        return String::new();
    };
    let surface = f.surface.and_then(|s| model.surface(s));
    let [agree, oppose] = smooth.get(&face.0).copied().unwrap_or_default();
    let domain = f.surface.and_then(|s| model.surface_domain(s).ok());
    let shape = match surface.map(|s| &s.kind) {
        Some(SurfaceKind::Torus(t)) => {
            format!("major {:.4e} minor {:.4e}", t.major_radius, t.minor_radius)
        }
        Some(SurfaceKind::BSurface(b)) => format!(
            "closed u {} v {} periodic u {} v {} form {:?} degree {} {} poles {}x{}",
            b.nurbs.u_closed,
            b.nurbs.v_closed,
            b.nurbs.u_knots.periodic,
            b.nurbs.v_knots.periodic,
            b.nurbs.surface_form,
            b.nurbs.u_knots.degree,
            b.nurbs.v_knots.degree,
            b.nurbs.n_u(),
            b.nurbs.n_v()
        ),
        Some(SurfaceKind::Spun(s)) => format!(
            "profile {:?} start {:?} end {:?}",
            s.profile
                .and_then(|c| model.curve(c))
                .map(|c| c.kind.type_name().to_owned()),
            s.start,
            s.end
        ),
        _ => String::new(),
    };
    let flip = if body.closed {
        let points: Vec<Vec3> = model
            .body(body.body)
            .map(|b| {
                b.vertices
                    .iter()
                    .filter_map(|&v| model.vertex(v)?.point)
                    .collect()
            })
            .unwrap_or_default();
        let n = points.len().max(1) as f64;
        let origin = points.iter().fold([0.0; 3], |a, p| {
            [a[0] + p[0] / n, a[1] + p[1] / n, a[2] + p[2] / n]
        });
        match (
            body.volume,
            consistency::face_integrals(model, face, origin, 24),
        ) {
            (Some(v), Ok(i)) => format!("volume {v:.4e} flipped {:.4e}", v - 2.0 * i.flux / 3.0),
            (v, _) => format!("volume {v:?}"),
        }
    } else {
        "open body".to_owned()
    };
    format!(
        "body #{}\tface sense {:?} surface sense {:?}\tloops {}\ttangent edges agree {agree} oppose {oppose}\t{shape}\tdomain {:?}\t{flip}",
        body.body.0,
        f.sense,
        surface.map(|s| s.sense),
        f.loops.len(),
        domain.map(|d| (
            d.u,
            d.v,
            d.u_period,
            d.v_period,
            d.u_degenerate,
            d.v_degenerate
        )),
    )
}

fn error_kind(e: &golf_xt::model::EvalError) -> String {
    use golf_xt::model::EvalError;
    match e {
        EvalError::Missing(_) => "missing reference".to_owned(),
        EvalError::Unsupported { type_name, .. } => format!("unsupported {type_name}"),
        EvalError::Degenerate(_) => "degenerate".to_owned(),
        EvalError::Depth(_) => "nested too deeply".to_owned(),
        EvalError::NoConvergence(_) => "no convergence".to_owned(),
        EvalError::NoCurve(_) => "edge without curve".to_owned(),
    }
}

fn area_error_kind(e: &AreaError) -> String {
    match e {
        AreaError::Eval(e) => format!("eval: {}", error_kind(e)),
        other => other.to_string(),
    }
}

fn print(t: &Totals) {
    println!(
        "files checked: {} (read partly: {}), unreadable: {}",
        t.files, t.partial, t.unreadable
    );
    println!(
        "files whose checks the time limit cut short: {}",
        t.cut_short.len()
    );
    for f in &t.cut_short {
        println!("  cut short: {f}");
    }
    println!("\nmodel issues:");
    for (k, n) in &t.issues {
        println!("  {k:<20} {n}");
    }
    println!("\ngeometry nodes:");
    for (k, n) in &t.geometry {
        println!("  {k:<20} {n}");
    }
    let header = format!(
        "{:>9} {:>9} {:>9} {:>9}",
        "count", "in tol", "10x tol", "1000x tol"
    );
    println!("\nby measure: {header}");
    for (k, v) in &t.by_measure {
        println!("  {k:<44} {}", v.line());
    }
    println!("\nby geometry type: {header}");
    for ((m, ty), v) in &t.by_type {
        println!("  {:<44} {}", format!("{m}: {ty}"), v.line());
    }
    println!("\nby producer: {header}");
    for ((p, m), v) in &t.by_producer {
        println!("  {:<44} {}", format!("{p}: {m}"), v.line());
    }
    println!("\nmeasurements that could not be made:");
    for (k, n) in &t.failures {
        println!("  {k:<60} {n}");
    }
    println!(
        "\nloops: {} ({} open); edges in bodies: {} ({} with fins their body type forbids)",
        t.loops, t.open_loops, t.edges, t.wrong_fins
    );
    println!(
        "chart segments along n1 x n2: {} forward, {} backward",
        t.chart_forward, t.chart_backward
    );
    println!(
        "tolerant fin curves starting at the fin's start: {}, at its end: {}",
        t.fin_with, t.fin_against
    );
    println!("\nbodies: {:?}", t.bodies_by_type);
    println!(
        "closed solids: {}; volume positive {}, negative {}, not computed {}",
        t.closed_solids, t.volume_positive, t.volume_negative, t.volume_missing
    );
    println!(
        "faces of bodies: {}; area positive {}, negative {}",
        t.faces, t.area_positive, t.area_negative
    );
    for (k, n) in &t.negative_area_types {
        println!("  negative area on {k:<40} {n}");
    }
    for (k, n) in &t.area_errors {
        println!("  area not computed: {k:<50} {n}");
    }
    println!("face area signs by surface: positive, negative, not computed");
    for (k, [p, n, e]) in &t.area_by_type {
        println!("  {k:<24} {p:>8} {n:>6} {e:>6}");
    }
    println!("tangent edges, face normals: agree, opposed");
    for ((a, b), [y, n]) in &t.smooth {
        println!("  {:<40} {y:>8} {n:>6}", format!("{a} / {b}"));
    }
    for f in t.negative_volume_files.iter().take(30) {
        println!("  negative volume: {f}");
    }
    println!("\nworst (distance / tolerance):");
    for w in &t.worst {
        println!(
            "  {:>12.3e} {:>10.3e} m (tol {:.1e})  {}  {}",
            w.ratio, w.distance, w.tolerance, w.file, w.what
        );
    }
}

/// For a vertex measured against an intersection curve (or a trimmed one): the curve's node, its
/// limits, the chart's size and where the vertex lies against the chart's points.
/// The node index of a measured entity.
fn entity_index(entity: Entity) -> u32 {
    match entity {
        Entity::Vertex(VertexId(i))
        | Entity::Edge(EdgeId(i))
        | Entity::Fin(FinId(i))
        | Entity::Curve(CurveId(i)) => i,
    }
}

fn intersection_detail(model: &Model<'_>, curve: CurveId, vertex: VertexId) -> String {
    use golf_xt::model::CurveKind;
    let dist = |a: [f64; 3], b: [f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let mut id = curve;
    let mut trim = String::new();
    if let Some(CurveKind::Trimmed(t)) = model.curve(id).map(|c| &c.kind) {
        let Some(b) = t.basis else {
            return String::new();
        };
        trim = format!("trim [{:.6e},{:.6e}] ", t.parm_1, t.parm_2);
        id = b;
    }
    let Some(CurveKind::Intersection(ic)) = model.curve(id).map(|c| &c.kind) else {
        return String::new();
    };
    let Some(p) = model.vertex(vertex).and_then(|v| v.point) else {
        return String::new();
    };
    let pts = &ic.chart.points;
    let n = pts.len();
    let (near, near_d) = pts
        .iter()
        .enumerate()
        .map(|(i, &q)| (i, dist(p, q)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, f64::NAN));
    let limit = |l: &Option<golf_xt::model::Limit>| match l {
        None => "-".to_owned(),
        Some(l) => format!(
            "{:?}[{}]",
            l.kind,
            l.points
                .iter()
                .map(|&q| format!("{:.2e}", dist(p, q)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    let end_chord = |a: usize, b: usize| {
        if n >= 2 {
            dist(pts[a], pts[b])
        } else {
            f64::NAN
        }
    };
    let domain = model
        .curve_domain(id)
        .map(|d| {
            format!(
                "[{:.6e},{:.6e}]{}",
                d.range[0],
                d.range[1],
                if d.period.is_some() { "p" } else { "" }
            )
        })
        .unwrap_or_else(|e| format!("{e:?}"));
    let t = model
        .curve_project(id, p, None)
        .map(|f| format!("{:.6e}", f.t))
        .unwrap_or_default();
    format!(
        "curve #{} sense {:?} {trim}n {n} near {near} at {near_d:.2e} first {:.2e} last {:.2e} chord0 {:.2e} chordn {:.2e} start {} end {} domain {domain} t {t}",
        id.0,
        model.curve(id).map(|c| c.sense),
        pts.first().map_or(f64::NAN, |&q| dist(p, q)),
        pts.last().map_or(f64::NAN, |&q| dist(p, q)),
        end_chord(0, 1),
        end_chord(n.saturating_sub(2), n.saturating_sub(1)),
        limit(&ic.start),
        limit(&ic.end),
    )
}

/// The surfaces of an intersection curve, or of the intersection a trimmed curve trims.
fn intersection_surfaces(
    model: &Model<'_>,
    curve: golf_xt::model::CurveId,
) -> Vec<golf_xt::model::SurfaceId> {
    use golf_xt::model::CurveKind;
    match model.curve(curve).map(|c| &c.kind) {
        Some(CurveKind::Intersection(ic)) => ic.surfaces.iter().flatten().copied().collect(),
        Some(CurveKind::Trimmed(t)) => t
            .basis
            .map(|b| intersection_surfaces(model, b))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The chart point of an intersection whose distance from `surface` is nearest `distance`.
fn chart_point_near(
    model: &Model<'_>,
    curve: golf_xt::model::CurveId,
    surface: golf_xt::model::SurfaceId,
    distance: f64,
) -> Option<(usize, [f64; 3])> {
    use golf_xt::model::CurveKind;
    let Some(CurveKind::Intersection(ic)) = model.curve(curve).map(|c| &c.kind) else {
        return None;
    };
    ic.chart
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, &p)| {
            let d = model.surface_project(surface, p, None).ok()?.distance;
            Some((i, p, (d - distance).abs()))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(i, p, _)| (i, p))
}

/// A surface's type, with a blend's supports or an offset surface's base in brackets.
fn surface_tree(model: &Model<'_>, id: golf_xt::model::SurfaceId, depth: usize) -> String {
    use golf_xt::model::SurfaceKind;
    let Some(s) = model.surface(id) else {
        return "?".to_owned();
    };
    let inner = |ids: Vec<golf_xt::model::SurfaceId>| {
        if depth >= 3 {
            return String::new();
        }
        let parts: Vec<String> = ids
            .into_iter()
            .map(|i| surface_tree(model, i, depth + 1))
            .collect();
        format!("({})", parts.join(","))
    };
    match &s.kind {
        SurfaceKind::BlendedEdge(b) => format!(
            "BLENDED_EDGE#{}{}",
            id.0,
            inner(b.surfaces.iter().flatten().copied().collect())
        ),
        SurfaceKind::Offset(o) => format!(
            "OFFSET_SURF[{:.2e}]{}",
            o.offset,
            inner(o.surface.into_iter().collect())
        ),
        other => other.type_name().to_owned(),
    }
}

/// For a point measured against a blend: the blend's supports, spine and radius, where the point
/// projects to, and how far the ball's centre there is from each support.
fn blend_detail(model: &Model<'_>, surface: golf_xt::model::SurfaceId, p: [f64; 3]) -> String {
    use golf_xt::model::CurveKind;
    use golf_xt::model::SurfaceKind;
    let dist = |a: [f64; 3], b: [f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let Some(SurfaceKind::BlendedEdge(b)) = model.surface(surface).map(|s| &s.kind) else {
        return String::new();
    };
    let radius = 0.5 * (b.range[0].abs() + b.range[1].abs());
    let Some(spine) = b.spine else {
        return format!("blend #{} no spine", surface.0);
    };
    let spine_curve = model.curve(spine);
    let (spine_surfaces, limits) = match spine_curve.map(|c| &c.kind) {
        Some(CurveKind::Intersection(ic)) => (
            ic.surfaces
                .iter()
                .map(|s| s.map_or("-".to_owned(), |s| surface_tree(model, s, 1)))
                .collect::<Vec<_>>()
                .join(","),
            format!(
                "{:?}/{:?}",
                ic.start.as_ref().map(|l| l.kind),
                ic.end.as_ref().map(|l| l.kind)
            ),
        ),
        _ => (String::new(), String::new()),
    };
    let supports = b
        .surfaces
        .map(|s| s.map_or("-".to_owned(), |s| surface_tree(model, s, 1)))
        .join(",");
    let head = format!(
        "blend #{} r {radius:.3e} range [{:.3e},{:.3e}] limits {}/{} supports [{supports}] spine #{} {} {:?} on [{spine_surfaces}] {limits}",
        surface.0,
        b.range[0],
        b.range[1],
        b.start.is_some(),
        b.end.is_some(),
        spine.0,
        spine_curve.map_or("?", |c| c.kind.type_name()),
        spine_curve.map(|c| c.sense),
    );
    let domain = match model.curve_domain(spine) {
        Ok(d) => d.range,
        Err(e) => return format!("{head} spine domain {e:?}"),
    };
    let found = match model.surface_project(surface, p, None) {
        Ok(f) => f,
        Err(e) => return format!("{head} projection {e:?}"),
    };
    let fraction = (found.u - domain[0]) / (domain[1] - domain[0]);
    let centre = match model.curve_eval(spine, found.u) {
        Ok(c) => c.point,
        Err(e) => return format!("{head} u {fraction:.4} spine {e:?}"),
    };
    let support_distance = |q: [f64; 3]| {
        b.surfaces
            .map(|s| {
                s.and_then(|s| model.surface_project(s, q, None).ok())
                    .map_or("-".to_owned(), |f| format!("{:.2e}", f.distance))
            })
            .join(",")
    };
    let centre_off = b
        .surfaces
        .iter()
        .zip(b.range)
        .map(|(s, r)| {
            s.and_then(|s| model.surface_project(s, centre, None).ok())
                .map_or("-".to_owned(), |f| format!("{:.2e}", f.distance - r.abs()))
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{head} u {fraction:.4} v {:.4} dist/r {:.2e} ball {:.2e} point_to_supports [{}] centre_off_supports [{centre_off}]",
        found.v,
        found.distance / radius,
        dist(p, centre) - radius,
        support_distance(p),
    )
}
