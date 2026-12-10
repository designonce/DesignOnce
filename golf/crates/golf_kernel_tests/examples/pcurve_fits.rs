/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashSet;
use std::error::Error;
use std::fs::File;
use std::io::BufWriter;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use golf_core::geometry::Curve;
use golf_core::geometry::FitMethod;
use golf_core::geometry::FitOptions;
use golf_core::geometry::FitSampling;
use golf_core::geometry::Fitted;
use golf_core::geometry::Map;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_spaces::Point3;
use golf_spaces::Vector2;

const COMBINATIONS: [(FitMethod, FitSampling); 4] = [
    (FitMethod::LeastSquares, FitSampling::Uniform),
    (FitMethod::Hermite, FitSampling::Uniform),
    (FitMethod::LeastSquares, FitSampling::Marching),
    (FitMethod::Hermite, FitSampling::Marching),
];
/// A prime number of validation intervals, independent of dyadic fitting samples.
const VALIDATION_STEPS: usize = 257;
const DEFAULT_LIMIT: usize = 32;
const DEFAULT_REPEATS: usize = 3;
const DEFAULT_MAX_SPANS: usize = 256;
const DEFAULT_TOLERANCE: f64 = 1e-6;
/// Leading TSV columns identifying a face/edge case.
const CASE_COLUMNS: usize = 4;

fn pieces(curve: &Curve<Vector2>) -> usize {
    match curve {
        Curve::Nurbs(n) => n.spline().knots().breakpoints().count().saturating_sub(1),
        Curve::Mapped(m) => m.map().breaks().count().saturating_sub(1),
        Curve::Coordinates(c) => c
            .maps()
            .iter()
            .map(|m| m.breaks().count().saturating_sub(1))
            .max()
            .unwrap_or(0),
        _ => 0,
    }
}

fn controls(curve: &Curve<Vector2>) -> usize {
    let map_controls = |map: &Map| match map {
        Map::Nurbs(n) => n.spline().control_points().len(),
        _ => 0,
    };
    match curve {
        Curve::Nurbs(n) => n.spline().control_points().len(),
        Curve::Mapped(m) => map_controls(m.map()),
        Curve::Coordinates(c) => c.maps().iter().map(map_controls).sum(),
        _ => 0,
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let invalid_input = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
    let mut args = std::env::args().skip(1);
    let mut out = PathBuf::from("pcurve_fits.tsv");
    let mut limit = DEFAULT_LIMIT;
    let mut repeats = DEFAULT_REPEATS;
    let mut record_tolerances = false;
    let mut input_tolerances = false;
    let mut strict_target = false;
    let mut cases_path: Option<PathBuf> = None;
    let mut options = FitOptions {
        tolerance: DEFAULT_TOLERANCE,
        max_spans: DEFAULT_MAX_SPANS,
        keep_best: true,
        ..Default::default()
    };
    let mut paths = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--record-tolerances" => record_tolerances = true,
            "--input-tolerances" => input_tolerances = true,
            "--strict-target" => strict_target = true,
            "--cases" => cases_path = Some(args.next().ok_or_else(invalid_input)?.into()),
            "--out" => out = args.next().ok_or_else(invalid_input)?.into(),
            "--limit" => limit = args.next().ok_or_else(invalid_input)?.parse()?,
            "--repeats" => repeats = args.next().ok_or_else(invalid_input)?.parse()?,
            "--max-spans" => options.max_spans = args.next().ok_or_else(invalid_input)?.parse()?,
            "--tolerance" => options.tolerance = args.next().ok_or_else(invalid_input)?.parse()?,
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if (record_tolerances && input_tolerances)
        || (strict_target && !input_tolerances)
        || repeats == 0
        || limit == 0
        || options.max_spans == 0
        || !options.tolerance.is_finite()
        || options.tolerance <= 0.
    {
        return Err(invalid_input().into());
    }
    if paths.is_empty() {
        paths = golf_test_data::ALL
            .iter()
            .filter(|d| d.is_step())
            .map(|d| d.path())
            .collect();
    }
    let mut cases = if let Some(path) = cases_path {
        let contents = std::fs::read_to_string(path)?;
        let mut lines = contents.lines();
        if !lines
            .next()
            .is_some_and(|header| header.starts_with("file\tpart\tface\tedge\t"))
        {
            return Err(invalid_input().into());
        }
        Some(
            lines
                .map(|line| {
                    line.split('\t')
                        .take(CASE_COLUMNS)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                        .try_into()
                        .map_err(|_| invalid_input())
                })
                .collect::<Result<HashSet<[String; CASE_COLUMNS]>, _>>()?,
        )
    } else {
        None
    };
    let mut output = BufWriter::new(File::create(out)?);
    writeln!(
        output,
        "file\tpart\tface\tedge\tsurface\tmethod\tsampling\trepeat\tseconds\tstatus\t\
         fit_error\tgap\tvalidation_error\tedge_error\treference_gap\tpieces\tcontrols\t\
         tolerance\tmax_spans\tedge_tolerance\tface_tolerance\tnumerical_fit\ttarget"
    )?;
    for path in paths {
        let label = path.file_name().unwrap_or_default().to_string_lossy();
        eprintln!("Fitting {label}");
        let read = golf_step_io::read(&std::fs::read(&path)?, &Default::default())?;
        let mut selected = 0;
        let mut considered = 0;
        let mut skipped = 0;
        'parts: for (part_index, (_, entry)) in read.assembly.parts().enumerate() {
            for (face_id, face) in entry.faces() {
                let mut seen = HashSet::new();
                for coedge in face.loops().iter().flatten() {
                    if !seen.insert(coedge.edge_key()) {
                        continue;
                    }
                    let case = [
                        label.to_string(),
                        part_index.to_string(),
                        format!("{face_id:?}"),
                        format!("{:?}", coedge.edge_key()),
                    ];
                    if let Some(cases) = &cases
                        && !cases.contains(&case)
                    {
                        continue;
                    }
                    let record = entry.edge_record(coedge.edge_key())?;
                    let Some((curve, placement)) = record.curve_local().as_free() else {
                        skipped += 1;
                        continue;
                    };
                    let edge = golf_core::geometry::Placed::borrowing(curve.as_ref(), placement);
                    let placed = face.surface_local();
                    let surface = &placed.geometry;
                    let edge_tolerance = record.tolerance();
                    let face_tolerance = face.tolerance();
                    let options = FitOptions {
                        curve_tolerance: if input_tolerances { edge_tolerance } else { 0. },
                        surface_tolerance: if input_tolerances { face_tolerance } else { 0. },
                        tolerance: if record_tolerances {
                            edge_tolerance.max(face_tolerance)
                        } else {
                            options.tolerance
                        },
                        ..options
                    };
                    let options = if strict_target {
                        FitOptions {
                            tolerance: options.target(),
                            curve_tolerance: 0.,
                            surface_tolerance: 0.,
                            ..options
                        }
                    } else {
                        options
                    };
                    let range = record.range();
                    let fit = |method, sampling| {
                        golf_core::geometry::fit_pcurve_range(
                            surface,
                            &placed.isometry,
                            edge,
                            range,
                            &FitOptions {
                                method,
                                sampling,
                                ..options
                            },
                        )
                    };
                    considered += 1;
                    if cases.is_none()
                        && fit(FitMethod::LeastSquares, FitSampling::Uniform)
                            .as_ref()
                            .is_ok_and(|f| f.method.is_none())
                    {
                        continue;
                    }
                    if let Some(cases) = &mut cases {
                        cases.remove(&case);
                    }
                    selected += 1;
                    let kind = match surface.as_ref() {
                        Surface::Nurbs(_) => "nurbs",
                        Surface::Cylinder(_) => "cylinder",
                        Surface::Cone(_) => "cone",
                        Surface::Sphere(_) => "sphere",
                        Surface::Torus(_) => "torus",
                        _ => "other",
                    };
                    // Warm every method before timing, including the surface's projection indices.
                    for (method, sampling) in COMBINATIONS {
                        let _ = fit(method, sampling);
                    }
                    let mut hint = None;
                    let reference = (0..=VALIDATION_STEPS)
                        .map(|i| {
                            let t = Umm(range.0.0
                                + (range.1.0 - range.0.0) * i as f64 / VALIDATION_STEPS as f64);
                            let local = placed.isometry.inverse_transform_point(edge.point(t));
                            let near = surface.project_within(&local, hint, 0.)?;
                            let global = surface.project_within(&local, None, 0.)?;
                            let uv = if (surface.point(global) - local).length_squared()
                                < (surface.point(near) - local).length_squared()
                            {
                                global
                            } else {
                                near
                            };
                            hint = Some(uv);
                            Ok::<_, golf_core::geometry::ProjectError>((
                                t,
                                surface.point(uv),
                                local,
                            ))
                        })
                        .collect::<Result<Vec<(Umm, Point3, Point3)>, _>>();
                    for repeat in 0..repeats {
                        for offset in 0..COMBINATIONS.len() {
                            let (method, sampling) =
                                COMBINATIONS[(offset + repeat + selected) % COMBINATIONS.len()];
                            let start = Instant::now();
                            let result = fit(method, sampling);
                            let seconds = start.elapsed().as_secs_f64();
                            let numerical = result.as_ref().is_ok_and(|f| f.method.is_some());
                            let (status, error, gap, checked, count, control_count) = match &result
                            {
                                Ok(fitted) => {
                                    let checked =
                                        reference.as_ref().map_or([f64::NAN; 3], |reference| {
                                            deviation(surface, fitted, reference)
                                        });
                                    (
                                        if fitted.converged && !fitted.target_met {
                                            "within_uncertainty".to_owned()
                                        } else if fitted.converged {
                                            "converged".to_owned()
                                        } else {
                                            "unconverged".to_owned()
                                        },
                                        fitted.error,
                                        fitted.gap,
                                        checked,
                                        pieces(fitted.pcurve.curve()),
                                        controls(fitted.pcurve.curve()),
                                    )
                                }
                                Err(error) => (
                                    format!("error:{error}").replace(['\t', '\n'], " "),
                                    f64::NAN,
                                    f64::NAN,
                                    [f64::NAN; 3],
                                    0,
                                    0,
                                ),
                            };
                            let [checked, edge_error, reference_gap] = checked;
                            writeln!(
                                output,
                                "{label}\t{part_index}\t{face_id:?}\t{:?}\t{kind}\t{method:?}\t\
                                 {sampling:?}\t{repeat}\t{seconds:.9}\t{status}\t{error:.9e}\t\
                                 {gap:.9e}\t{checked:.9e}\t{edge_error:.9e}\t{reference_gap:.9e}\t\
                                 {count}\t{control_count}\t{:.9e}\t{}\t\
                                 {edge_tolerance:.9e}\t{face_tolerance:.9e}\t{numerical}\t{:.9e}",
                                coedge.edge_key(),
                                options.tolerance,
                                options.max_spans,
                                options.target()
                            )?;
                        }
                    }
                    output.flush()?;
                    if cases.is_none() && selected >= limit {
                        break 'parts;
                    }
                }
            }
        }
        eprintln!(
            "{label}: selected {selected} fits from {considered} candidates; \
             {skipped} curves unavailable"
        );
    }
    output.flush()?;
    if let Some(cases) = cases
        && !cases.is_empty()
    {
        return Err(std::io::Error::other(format!(
            "{} requested face/edge cases were not found",
            cases.len()
        ))
        .into());
    }
    Ok(())
}

fn deviation(surface: &Surface, fitted: &Fitted, reference: &[(Umm, Point3, Point3)]) -> [f64; 3] {
    reference.iter().fold([0_f64; 3], |max, &(t, foot, edge)| {
        let point = surface.point(fitted.point(t));
        let errors = [
            (point - foot).length(),
            (point - edge).length(),
            (foot - edge).length(),
        ];
        std::array::from_fn(|i| {
            if errors[i].is_finite() {
                max[i].max(errors[i])
            } else {
                f64::INFINITY
            }
        })
    })
}
