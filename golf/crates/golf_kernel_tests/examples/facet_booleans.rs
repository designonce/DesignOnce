/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The mesh Boolean sweep: meshes each part of the corpus, or of the files given, into a mesh body,
//! and fuses, cuts and shares it with three copies: moved along x by a third of its size, moved
//! along the diagonal by a quarter, and turned 30° about z through its middle. The volumes are
//! checked against the part's and the copy's: the fuse and the common together hold each once, and
//! the cut and the common together hold the part. Each part is also tried as bad input: turned
//! inside out, and as one body with its first copy, whose shells cross where the copy reaches the
//! part, which it may not for a thin part such as a wire. The Boolean or `FacetBody::issues` should
//! refuse the first, and the second where the shells cross. Of the bad inputs accepted, the one
//! whose common with the part is furthest from the part's volume is written with that volume; the
//! two are equal where the copy does not reach the part. `golf_facets::boolean` runs `boolmesh`,
//! which gives each result triangle's source.
//! One line per STEP file goes to the results file, which is committed, with each part left out and
//! why. The committed file has only counts and failures; `--full` also writes triangle counts,
//! timings, volumes and the worst volume check. Where a file cannot be read, the sweep exits with 1.
//!
//! ```text
//! buck2 run -m release oss//golf/crates/golf_kernel_tests:example-facet_booleans -- --out oss/golf/crates/golf_kernel_tests/facet_booleans.tsv
//! ```

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use golf_core::mesh::UvSource;
use golf_facets::FacetBody;
use golf_facets::FacetError;
use golf_facets::FacetIssue;
use golf_facets::FacetOp;
use golf_kernel_tests::header;
use golf_kernel_tests::row;
use golf_kernel_tests::tolerance;
use golf_kernel_tests::worst;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

/// Parts of a file tried at most.
const MOST_PARTS: usize = 40;
/// Characters of a skipped part's cause kept.
const CAUSE: usize = 120;
/// How far a volume check may be off, relative to the part's volume, before it counts in
/// `volumes_off`.
const VOLUME_OFF: f64 = 1e-9;

/// Each column's name, and whether it is written without `--full`.
const COLUMNS: [(&str, bool); 20] = [
    ("file", true),
    ("parts", true),
    ("closed", true),
    ("input_triangles", false),
    ("booleans", true),
    ("failed", true),
    ("open_results", true),
    ("worst_volume", false),
    ("volumes_off", true),
    ("least_exact", true),
    ("untraced", true),
    ("triangles", false),
    ("seconds", false),
    ("inside_out", true),
    ("inside_out_refused", true),
    ("crossing", true),
    ("crossing_refused", true),
    ("first_failure", true),
    ("first_refusal", true),
    ("worst_accepted", false),
];

#[derive(Default)]
struct Line {
    parts: usize,
    closed: usize,
    input_triangles: usize,
    booleans: usize,
    failed: usize,
    open_results: usize,
    worst_volume: f64,
    /// Volume checks off by more than [`VOLUME_OFF`].
    volumes_off: usize,
    least_exact: f64,
    untraced: usize,
    triangles: usize,
    seconds: f64,
    first_failure: Option<FacetError>,
    /// Bad input: Booleans of the part inside out and of the part with its first copy, tried, and
    /// how many were refused, by the Boolean or, where it accepts the input, by `FacetBody::issues`.
    inside_out: usize,
    inside_out_refused: usize,
    crossing: usize,
    crossing_refused: usize,
    first_refusal: Option<Refusal>,
    /// Of the bad inputs neither refused, the largest difference between the part's volume and its
    /// common's with the part, relative to the part's.
    accepted_off: Option<f64>,
    /// The input [`Self::accepted_off`] comes from, with both volumes.
    worst_accepted: String,
    /// Why parts were left out, where they were.
    skipped: Vec<String>,
}

/// Why a bad input was refused.
enum Refusal {
    Error(FacetError),
    /// `FacetBody::issues` found `count` issues.
    Issues {
        count: usize,
        first: FacetIssue,
    },
}

impl Refusal {
    fn text(&self, full: bool) -> String {
        match self {
            Refusal::Error(e) => error_text(e, full),
            Refusal::Issues { count, first } if full => format!("{count} issues, first {first:?}"),
            Refusal::Issues { first, .. } => match first {
                FacetIssue::Crossing { .. } => "issues, first crossing triangles".into(),
                FacetIssue::Turned { .. } => "issues, first a shell turned the wrong way".into(),
            },
        }
    }
}

/// `e`'s message, without the volume it gives unless `full`, as the volume changes with the mesh.
fn error_text(e: &FacetError, full: bool) -> String {
    match e {
        FacetError::InsideOut(_) if !full => "a Boolean of a body inside out".into(),
        FacetError::NotPositive(_) if !full => {
            "the Boolean's result has volume not positive".into()
        }
        e => e.to_string(),
    }
}

impl Line {
    fn row(&self, label: &str, full: bool) -> String {
        let values = [
            label.to_string(),
            self.parts.to_string(),
            self.closed.to_string(),
            self.input_triangles.to_string(),
            self.booleans.to_string(),
            self.failed.to_string(),
            self.open_results.to_string(),
            format!("{:.1e}", self.worst_volume),
            self.volumes_off.to_string(),
            format!("{:.4}", self.least_exact),
            self.untraced.to_string(),
            self.triangles.to_string(),
            format!("{:.3}", self.seconds),
            self.inside_out.to_string(),
            self.inside_out_refused.to_string(),
            self.crossing.to_string(),
            self.crossing_refused.to_string(),
            self.first_failure
                .as_ref()
                .map(|e| error_text(e, full))
                .unwrap_or_default(),
            self.first_refusal
                .as_ref()
                .map(|r| r.text(full))
                .unwrap_or_default(),
            self.worst_accepted.clone(),
        ];
        row(&COLUMNS, values, full)
    }
}

fn facets(mesh: &golf_core::mesh::Mesh) -> Option<FacetBody> {
    let triangles = mesh.triangles.iter().map(|t| t.vertices).collect();
    FacetBody::new(mesh.positions.clone(), triangles).ok()
}

/// `body` with each point moved by `f`.
fn moved(body: &FacetBody, f: impl Fn(&Point3) -> Point3) -> Option<FacetBody> {
    FacetBody::new(
        body.points().iter().map(f).collect(),
        body.triangles().to_vec(),
    )
    .ok()
}

/// One body holding both bodies' triangles.
fn both(a: &FacetBody, b: &FacetBody) -> Option<FacetBody> {
    let n = a.points().len() as u32;
    FacetBody::new(
        a.points().iter().chain(b.points()).copied().collect(),
        a.triangles()
            .iter()
            .copied()
            .chain(b.triangles().iter().map(|t| t.map(|i| i + n)))
            .collect(),
    )
    .ok()
}

fn add_part(part: &golf_core::part::Part, line: &mut Line) {
    line.parts += 1;
    let tolerance = tolerance(part);
    // A Boolean of facets needs each owner's mesh whole.
    let owners = part.owners().map(|owner| {
        let meshed = golf_core::mesh::mesh(part, owner, &tolerance, UvSource::Pcurve)?;
        meshed.whole()?;
        Ok(meshed)
    });
    let mesh = match golf_core::mesh::join_owners(owners, &tolerance) {
        Ok(mesh) => mesh,
        Err(e) => {
            // The cause's start, as some list every triangle.
            let cause = e.to_string().chars().take(CAUSE).collect::<String>();
            line.skipped.push(format!("mesh: {cause}"));
            return;
        }
    };
    let Some(a) = facets(&mesh.mesh) else {
        line.skipped.push("mesh: a triangle past its points".into());
        return;
    };
    if !a.is_closed() {
        line.skipped
            .push(format!("open mesh: {} edges", a.open_edges().len()));
        return;
    }
    line.closed += 1;
    line.input_triangles += a.triangles().len();
    let size = a.bounds();
    let middle = (size.min + size.max) / 2.;
    let extent = size.max - size.min;
    let turn = real::rotation3(Vector3::Z, 30f64.to_radians());
    let copies = [
        moved(&a, |p| p + Vector3::new(extent.x / 3., 0., 0.)),
        moved(&a, |p| p + extent / 4.),
        moved(&a, |p| middle + turn * (p - middle)),
    ];
    let Ok(va) = a.volume() else {
        return;
    };
    for b in copies.iter().flatten() {
        let mut volumes = Vec::new();
        for op in [FacetOp::Fuse, FacetOp::Common, FacetOp::Cut] {
            line.booleans += 1;
            let started = Instant::now();
            let result = golf_facets::boolean(&a, b, op);
            line.seconds += started.elapsed().as_secs_f64();
            match result {
                Ok(r) => {
                    line.triangles += r.body.triangles().len();
                    if !r.body.is_closed() {
                        line.open_results += 1;
                    }
                    line.untraced += r.untraced();
                    let exact = r.sources.iter().flatten().filter(|s| s.exact).count();
                    let share = match r.sources.is_empty() {
                        true => 1.,
                        false => exact as f64 / r.sources.len() as f64,
                    };
                    line.least_exact = line.least_exact.min(share);
                    volumes.push(r.body.volume().unwrap_or(f64::NAN));
                }
                Err(e) => {
                    line.failed += 1;
                    line.first_failure.get_or_insert(e);
                }
            }
        }
        // The fuse and the common together hold each body once, and the cut and the common hold
        // the part.
        if let (&[fuse, common, cut], Ok(vb)) = (volumes.as_slice(), b.volume()) {
            for off in [(fuse + common) - va - vb, (cut + common) - va] {
                let off = off.abs() / va;
                line.worst_volume = worst(line.worst_volume, off);
                if off.is_nan() || off > VOLUME_OFF {
                    line.volumes_off += 1;
                }
            }
        }
    }
    // Bad input: the part turned inside out, and the part with its first copy as one body whose
    // two shells cross.
    let inside_out = FacetBody::new(
        a.points().to_vec(),
        a.triangles().iter().map(|&[p, q, r]| [p, r, q]).collect(),
    )
    .ok();
    let crossing = copies[0].as_ref().and_then(|b| both(&a, b));
    for (bad, inside_out) in [(inside_out, true), (crossing, false)] {
        let Some(bad) = bad else {
            continue;
        };
        let refused = match golf_facets::boolean(&bad, &a, FacetOp::Common) {
            Ok(r) => match bad.issues() {
                [] => {
                    let volume = r.body.volume().unwrap_or(f64::NAN);
                    let off = (volume - va).abs() / va;
                    // A NaN change counts as the largest.
                    if line
                        .accepted_off
                        .is_none_or(|was| !was.is_nan() && (off.is_nan() || off > was))
                    {
                        let kind = if inside_out { "inside out" } else { "crossing" };
                        line.accepted_off = Some(off);
                        line.worst_accepted =
                            format!("{kind}: common volume {volume:.6e}, the part's {va:.6e}");
                    }
                    None
                }
                issues @ [first, ..] => Some(Refusal::Issues {
                    count: issues.len(),
                    first: *first,
                }),
            },
            Err(e) => Some(Refusal::Error(e)),
        };
        let (tried, refusals) = match inside_out {
            true => (&mut line.inside_out, &mut line.inside_out_refused),
            false => (&mut line.crossing, &mut line.crossing_refused),
        };
        *tried += 1;
        if let Some(refused) = refused {
            *refusals += 1;
            line.first_refusal.get_or_insert(refused);
        }
    }
}

/// The cube from `at` to `at + size`, each triangle anticlockwise from outside.
fn cube(at: [f64; 3], size: f64) -> Option<FacetBody> {
    let points = (0..8)
        .map(|i| {
            Point3::new(
                at[0] + size * f64::from(i & 1),
                at[1] + size * f64::from((i >> 1) & 1),
                at[2] + size * f64::from((i >> 2) & 1),
            )
        })
        .collect();
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect();
    FacetBody::new(points, triangles).ok()
}

fn main() {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let mut out = None;
    if let Some(i) = args.iter().position(|a| a == "--out") {
        out = args.get(i + 1).map(PathBuf::from);
        args.drain(i..(i + 2).min(args.len()));
    }
    let full = args.iter().any(|a| a == "--full");
    args.retain(|a| a != "--full");
    let files = match args.is_empty() {
        true => golf_test_data::ALL
            .iter()
            .filter(|f| f.is_step())
            .map(|f| (f.label.to_string(), f.path()))
            .collect::<Vec<_>>(),
        false => args.iter().map(|a| (a.clone(), PathBuf::from(a))).collect(),
    };
    let mut text = header(&COLUMNS, full) + "\n";
    let mut skipped = String::new();
    let mut not_read = false;
    for (label, path) in files {
        let mut line = Line {
            least_exact: 1.,
            ..Default::default()
        };
        match std::fs::read(&path).map(|bytes| golf_step_io::read(&bytes, &Default::default())) {
            Ok(Ok(read)) => {
                for (_, p) in read.assembly.parts().take(MOST_PARTS) {
                    add_part(p, &mut line);
                }
                let beyond = read.assembly.parts().skip(MOST_PARTS).count();
                let cause = format!("beyond the first {MOST_PARTS} parts");
                line.skipped.extend(std::iter::repeat_n(cause, beyond));
            }
            Ok(Err(e)) => line.skipped.push(format!("read: {e}")),
            Err(e) => {
                line.skipped.push(format!("file: {e}"));
                not_read = true;
            }
        }
        eprintln!("{}", line.row(&label, true));
        let _ = writeln!(text, "{}", line.row(&label, full));
        let mut causes = line.skipped.clone();
        causes.sort();
        causes.dedup();
        for cause in causes {
            let count = line.skipped.iter().filter(|c| **c == cause).count();
            let _ = writeln!(skipped, "# skipped from {label}: {count} parts, {cause}");
        }
    }
    text.push_str(&skipped);
    // An open input is refused before `boolmesh` sees it.
    let square =
        FacetBody::new(vec![Point3::ZERO; 3], vec![[0, 1, 2]]).expect("the indices are in range");
    let refused = golf_facets::boolean(&square, &square, FacetOp::Fuse);
    let _ = writeln!(
        text,
        "# an open input: {:?}",
        refused.err().map(|e: FacetError| e.to_string())
    );
    // A pinched input: two cubes sharing one corner, as one body.
    let pinched = cube([0., 0., 0.], 1.)
        .zip(cube([1., 1., 1.], 1.))
        .and_then(|(a, b)| {
            let mut points = a.points().to_vec();
            points.extend(b.points().iter().skip(1));
            // The second cube's first corner is the first cube's last.
            let at = |i: u32| match i {
                0 => 7,
                i => i + 7,
            };
            let triangles = a
                .triangles()
                .iter()
                .copied()
                .chain(b.triangles().iter().map(|t| t.map(at)))
                .collect();
            FacetBody::new(points, triangles).ok()
        });
    if let (Some(pinched), Some(other)) = (pinched, cube([0.5, 0.5, 0.5], 1.)) {
        let result = golf_facets::boolean(&pinched, &other, FacetOp::Fuse);
        let _ = writeln!(
            text,
            "# a pinched input: {:?}",
            result
                .map(|r| r.body.volume().ok())
                .map_err(|e| e.to_string())
        );
    }
    match out {
        Some(path) => std::fs::write(path, text).expect("the results file writes"),
        None => print!("{text}"),
    }
    if not_read {
        std::process::exit(1);
    }
}
