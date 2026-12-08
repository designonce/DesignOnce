/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Ellipse;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::part::Operation;
use golf_ops::MatchOptions;
use golf_ops::PartMatcher;
use golf_spaces::Isometry3;
use golf_spaces::Vector3;

/// The default number of distinct ellipses sharing their major radius.
const DEFAULT_EDGES: usize = 512;
/// The fixture's recorded geometric uncertainty in millimetres.
const INPUT_TOLERANCE: f64 = 1e-7;
/// Minor-radius spacing in millimetres, larger than the candidate dimension slack.
const RADIUS_STEP: f64 = 0.01;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let count = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or(DEFAULT_EDGES);
    let mut operation = Operation::construction()?;
    let mut source = operation.batch()?;
    for i in 0..count {
        let ellipse = Ellipse::full(count as f64 + 2., 1. + i as f64 * RADIUS_STEP)?;
        let period = ellipse.period();
        let curve = SpaceCurve::free(ellipse.into(), golf_spaces::Rigid::IDENTITY);
        let vertex = source.add_vertex(curve.point(Umm(0.)), INPUT_TOLERANCE)?;
        source.add_placed_edge(&curve, (Umm(0.), Umm(period)), [vertex; 2], INPUT_TOLERANCE)?;
    }
    source.materialize()?;
    let (source, _) = operation.commit()?;
    let movement = Isometry3::from_parts(
        Vector3::new(21., -7., 9.),
        golf_spaces::real::rotation3(Vector3::new(1., 2., 3.).normalize(), 0.73),
    );
    let mut target = source;
    let source = target.snapshot()?;
    target.edit(|op| op.move_by(&movement))?;
    let result = PartMatcher::new(&source).compare(
        &PartMatcher::new(&target),
        MatchOptions {
            max_pairs: usize::MAX,
            max_proposals: usize::MAX,
            max_vote_checks: usize::MAX,
            max_verifications: 0,
            ..MatchOptions::default()
        },
    )?;
    println!(
        "edges={count} pairs={} proposals={}",
        result.work.pairs, result.work.proposals
    );
    Ok(())
}
