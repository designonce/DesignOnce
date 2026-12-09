/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whole workflows on real files: import, validate, mesh, export and import again. The tests run
//! them on a few small files; `examples/sweep.rs` runs them on the whole corpus and writes the
//! results file.

use std::time::Duration;
use std::time::Instant;

use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::part::Assembly;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Pose;
use golf_spaces::Umm;
use golf_step_io::ReadOptions;
use golf_step_io::WriteOptions;
use rayon::prelude::*;

/// The chord tolerance as a share of a part's size.
const CHORD: f64 = 5e-3;

/// What one file did at each step.
#[derive(Clone, Debug, Default)]
pub struct FileResult {
    pub parts: usize,
    pub faces: usize,
    pub edges: usize,
    pub warnings: usize,
    /// Validation issues other than edges not used twice.
    pub issues: usize,
    /// Edges not used twice; none in a closed part.
    pub unpaired: usize,
    pub domain_failures: usize,
    /// Parts whose every owner's mesh is whole, and of those how many with no open edges.
    pub meshed: usize,
    pub closed: usize,
    /// Whether the file written and read again has the same parts, by name and numbers of records,
    /// and the same instances, by part name and placement.
    pub round_trip: bool,
    /// Vertices, edges and faces whose tolerance changed in the round trip, by more than
    /// [`MEASURED_SHARE`] of it.
    pub tolerances_changed: usize,
    /// The largest change in a face's area after the round trip, relative to the area.
    pub area_change: f64,
    /// Faces whose area changed by more than their tolerance times their perimeter, beyond the
    /// areas' estimated errors.
    pub areas_over: usize,
    /// Faces whose integrals did not converge ([`golf_core::geometry::FaceMeasure::converged`]), as
    /// read or as read again.
    pub unconverged: usize,
    pub first_problem: Option<String>,
    pub times: Times,
}

#[derive(Clone, Debug, Default)]
pub struct Times {
    /// Reading the file, which makes each face's domain as its part is built.
    pub read: Duration,
    /// Choosing each part's mesh tolerance.
    pub tolerance: Duration,
    pub mesh: Duration,
    pub write: Duration,
    /// Measuring every face's area and perimeter, of the file as read and as read again: the cost
    /// of the check, not of the workflow.
    pub areas: Duration,
}

/// The angle of [`tolerance`], in radians.
const ANGLE: f64 = 0.5;

/// The mesh tolerance for a part: a chord of `CHORD` times its [`golf_core::mesh::size`].
pub fn tolerance(part: &Part) -> Tolerance {
    Tolerance::new(CHORD * golf_core::mesh::size(part), ANGLE)
}

fn counts(assembly: &Assembly) -> Vec<(&str, usize, usize, usize)> {
    assembly
        .parts()
        .map(|(_, p)| {
            let b = &p;
            let counts = (b.vertices().count(), b.edges().count(), b.faces().count());
            (p.name().unwrap_or(""), counts.0, counts.1, counts.2)
        })
        .collect()
}

/// How far apart two placements of one part may put a point by rounding, relative to one plus the
/// larger of their translations.
const PLACEMENT_ROUNDING: f64 = 1e-12;

/// Whether both assemblies place the same parts, by name, in the same places, in the same order.
fn same_instances(a: &Assembly, b: &Assembly) -> bool {
    let (left, right) = (a.body_instances(), b.body_instances());
    let name = |assembly: &Assembly, i: &golf_core::part::BodyInstance| {
        assembly.placed_body(i.key).map(|leaf| leaf.name.clone())
    };
    left.len() == right.len()
        && left.iter().zip(&right).all(|(i, j)| {
            let points = [Point3::ZERO, Point3::X, Point3::Y, Point3::Z];
            let (p, q) = (i.placement.raw(), j.placement.raw());
            let reach = 1. + p.shift().length().max(q.shift().length());
            name(a, i) == name(b, j)
                && points.iter().all(|&x| {
                    (p.transform_point(x) - q.transform_point(x)).length()
                        <= PLACEMENT_ROUNDING * reach
                })
        })
}

/// The share of a tolerance by which it may change in a round trip: reading measures again an edge
/// further from its faces than the file's tolerance, finding its nearest points on them only to a
/// tenth of the tolerance it was read with.
pub const MEASURED_SHARE: f64 = 1e-6;

/// The tolerances of every vertex, edge and face of each part, in key order.
fn tolerances(assembly: &Assembly) -> Vec<Vec<f64>> {
    assembly
        .parts()
        .map(|(_, p)| {
            let b = &p;
            let vertices = b.vertices().map(|(_, v)| v.tolerance());
            let edges = b.edges().map(|(_, e)| e.tolerance());
            vertices
                .chain(edges)
                .chain(b.faces().map(|(_, f)| f.tolerance()))
                .collect()
        })
        .collect()
}

/// Chords each edge is sampled with to find a face's perimeter.
const PERIMETER_CHORDS: usize = 32;

/// What the area check uses of one face.
struct Measured {
    measure: Result<golf_core::geometry::FaceMeasure, golf_core::geometry::DomainError>,
    /// The largest tolerance of the face and the edges it uses.
    tolerance: f64,
    /// The length of the face's loops, summed over chords, so a little short of the length.
    perimeter: f64,
}

/// Every face of every part, in key order, measured in parallel.
fn measured(assembly: &Assembly) -> Vec<Vec<Measured>> {
    assembly
        .parts()
        .map(|(_, p)| {
            let part = &p;
            let faces = part.faces().collect::<Vec<_>>();
            faces
                .par_iter()
                .map(|&(f, rec)| {
                    let edges = rec
                        .loops()
                        .iter()
                        .flatten()
                        .filter_map(|c| part.edge_record(c.edge_key()).ok());
                    let (tolerance, perimeter) = edges.fold((rec.tolerance(), 0.), |(t, l), e| {
                        (t.max(e.tolerance()), l + length(e))
                    });
                    let measure = part
                        .face(f)
                        .map_err(golf_core::geometry::DomainError::from)
                        .and_then(|face| face.measure_local());
                    Measured {
                        measure,
                        tolerance,
                        perimeter,
                    }
                })
                .collect()
        })
        .collect()
}

/// The length of the polyline through [`PERIMETER_CHORDS`] chords of the edge.
fn length(edge: &golf_core::part::Edge) -> f64 {
    let (from, to) = edge.range();
    let at = |i: usize| {
        edge.curve_local().point(Umm(
            from.0 + (to.0 - from.0) * i as f64 / PERIMETER_CHORDS as f64
        ))
    };
    (1..=PERIMETER_CHORDS)
        .fold((0., at(0)), |(sum, last), i| {
            let next = at(i);
            (sum + (next - last).length(), next)
        })
        .0
}

/// The larger of `a` and `b`, or NaN where either is.
pub fn worst(a: f64, b: f64) -> f64 {
    match a.is_nan() || b <= a {
        true => a,
        false => b,
    }
}

/// One line of a results table, its values joined by tabs: every column with `full`, otherwise only
/// the columns whose flag is set.
pub fn row<const N: usize>(columns: &[(&str, bool); N], values: [String; N], full: bool) -> String {
    columns
        .iter()
        .zip(values)
        .filter(|((_, kept), _)| full || *kept)
        .map(|(_, value)| value)
        .collect::<Vec<_>>()
        .join("\t")
}

/// The header line of a results table, as [`row`] chooses its columns.
pub fn header<const N: usize>(columns: &[(&str, bool); N], full: bool) -> String {
    row(columns, columns.map(|(name, _)| name.to_string()), full)
}

/// Runs the workflow on one file's bytes.
pub fn check(bytes: &[u8]) -> FileResult {
    let mut result = FileResult::default();
    let started = Instant::now();
    let read = match golf_step_io::read(bytes, &ReadOptions::default()) {
        Ok(read) => read,
        Err(e) => {
            result.first_problem = Some(e.to_string());
            return result;
        }
    };
    result.times.read = started.elapsed();
    result.warnings = read.warnings.len();
    result.first_problem = read.warnings.first().map(ToString::to_string);
    let problem = |r: &mut FileResult, p: String| {
        r.first_problem.get_or_insert(p);
    };
    for (_, entry) in read.assembly.parts() {
        let part = &entry;
        result.parts += 1;
        result.faces += part.faces().count();
        result.edges += part.edges().count();
        for issue in part.validate() {
            match issue {
                Issue::Unpaired { .. } => result.unpaired += 1,
                issue => {
                    result.issues += 1;
                    problem(
                        &mut result,
                        format!("{}: {issue:?}", entry.name().unwrap_or("")),
                    );
                }
            }
        }
        let faces = part.faces().map(|(f, _)| f).collect::<Vec<_>>();
        for (f, e) in part.domain_failures(&faces) {
            result.domain_failures += 1;
            problem(
                &mut result,
                format!("{}: {f:?}: {e}", entry.name().unwrap_or("")),
            );
        }
        let t = Instant::now();
        let tolerance = tolerance(part);
        result.times.tolerance += t.elapsed();
        let t = Instant::now();
        // Meshed where every owner's mesh is whole; closed where it also has no open edge.
        let owners = part.owners().map(|owner| {
            let meshed = golf_core::mesh::mesh(part, owner, &tolerance, UvSource::Pcurve)?;
            meshed.whole()?;
            Ok(meshed)
        });
        match golf_core::mesh::join_owners(owners, &tolerance) {
            Ok(m) => {
                result.meshed += 1;
                result.closed += usize::from(m.mesh.open_edges().is_empty());
            }
            Err(e) => problem(&mut result, format!("{}: {e}", entry.name().unwrap_or(""))),
        }
        result.times.mesh += t.elapsed();
    }
    let t = Instant::now();
    let written = golf_step_io::write(&read.assembly, &WriteOptions::default());
    result.times.write = t.elapsed();
    let again = written.map_err(|e| e.to_string()).and_then(|text| {
        golf_step_io::read(text.as_bytes(), &ReadOptions::default()).map_err(|e| e.to_string())
    });
    match again {
        Ok(again) => {
            let (before, after) = (&read.assembly, &again.assembly);
            result.round_trip = again.warnings.is_empty()
                && counts(after) == counts(before)
                && same_instances(before, after);
            result.tolerances_changed = tolerances(before)
                .iter()
                .zip(tolerances(after))
                .map(|(a, b)| {
                    a.iter()
                        .zip(&b)
                        .filter(|&(x, y)| (x - y).abs() > MEASURED_SHARE * x.max(*y))
                        .count()
                })
                .sum();
            let t = Instant::now();
            let (was, now) = (measured(before), measured(after));
            result.times.areas = t.elapsed();
            for ((_, entry), (was, now)) in before.parts().zip(was.iter().zip(&now)) {
                if was.len() != now.len() {
                    result.area_change = f64::NAN;
                    continue;
                }
                let faces = entry.faces().map(|(f, _)| f);
                for (f, (a, b)) in faces.zip(was.iter().zip(now)) {
                    let (x, y) = match (&a.measure, &b.measure) {
                        (Ok(x), Ok(y)) => (x, y),
                        (Err(e), _) | (_, Err(e)) => {
                            result.area_change = f64::NAN;
                            problem(
                                &mut result,
                                format!("{}: the area of {f:?}: {e}", entry.name().unwrap_or("")),
                            );
                            continue;
                        }
                    };
                    // The boundary may move within the tolerance, and either area be off by its
                    // estimated error.
                    let allowed = a.tolerance.max(b.tolerance) * a.perimeter.max(b.perimeter)
                        + x.area_error
                        + y.area_error;
                    result.unconverged += usize::from(!(x.converged && y.converged));
                    let change = (y.area - x.area).abs();
                    let relative = change / x.area.abs().max(f64::MIN_POSITIVE);
                    result.area_change = worst(result.area_change, relative);
                    // False for NaN, which then counts as over.
                    let within = change <= allowed;
                    if !within {
                        result.areas_over += 1;
                        problem(
                            &mut result,
                            format!(
                                "{}: the area of {f:?} changed by {change:.1e}, over {allowed:.1e}",
                                entry.name().unwrap_or("")
                            ),
                        );
                    }
                }
            }
        }
        Err(e) => problem(&mut result, format!("round trip: {e}")),
    }
    result
}
