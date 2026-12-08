/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The checks every operation runs on its result before returning it.

use std::collections::BTreeSet;

use golf_core::geometry::LoopCrossing;
use golf_core::part::Entity;
use golf_core::part::FaceDomain;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
#[cfg(test)]
use golf_core::part::ShellKey;
#[cfg(test)]
use golf_core::part::ShellKind;
use golf_spaces::Point3;

use crate::OpError;
use crate::boolean::tolerances::Own;
use crate::boolean::tolerances::Tolerances;

/// The distance `tolerance` asks for in an operation on `parts`. Refuses one that is not finite
/// and above zero; the default is golf's base tolerance, or the rounding of the parts' largest
/// coordinate where that is larger.
pub(crate) fn tolerance_for<'p>(
    tolerance: impl golf_spaces::IntoTolerance,
    parts: impl IntoIterator<Item = &'p Part>,
) -> Result<f64, OpError> {
    let tolerance = tolerance.into_tolerance()?;
    if let golf_spaces::Tolerance::Given(given) = tolerance {
        return Ok(given.get());
    }
    let size = parts.into_iter().try_fold(0_f64, |size, part| {
        let bounds = part.bounds()?;
        Ok::<_, OpError>(
            size.max(bounds.map_or(0., |b| golf_spaces::rounding::size_of([b.min, b.max]))),
        )
    })?;
    Ok(tolerance.resolve(golf_core::part::BASE_TOLERANCE, size))
}

/// The agreement a result's volume is first integrated to, to find its sign.
const COARSE_AGREEMENT: f64 = 1e-4;
/// How many times its estimated error a coarse volume must be for its sign to be taken.
const CLEAR_OF_ERROR: f64 = 10.;

/// Whether an operation may give an empty part from a part that is not empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Empty {
    Allowed,
    Refused,
}

pub(crate) fn checked(
    mut operation: Operation,
    empty: Empty,
) -> Result<(Part, OperationRecord), OpError> {
    validate(&mut operation, empty)?;
    let (part, report) = operation.commit_report()?;
    Ok((part, report))
}

/// Whether an operation returns a result whose only issues are `Issue::ShellContainment`, shells
/// of a body that touch, cross or hold one another the wrong way. `Part::validate` on the result
/// lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Containment {
    Returned,
    Refused,
}

pub(crate) fn validate(operation: &mut Operation, empty: Empty) -> Result<(), OpError> {
    validate_from(operation, empty, Containment::Refused, &[])
}

pub(crate) fn validate_from(
    operation: &mut Operation,
    empty: Empty,
    containment: Containment,
    inputs: &[&Part],
) -> Result<(), OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        if part.faces().next().is_none() {
            return match empty {
                Empty::Allowed => Ok(()),
                Empty::Refused => Err(OpError::EmptyResult),
            };
        }
        let issues = part.validate_solid();
        if let Some(bodies) = left_open(part, &issues)? {
            let sheets = crate::sheets::as_sheets(operation, &bodies)?;
            let part = operation.part()?;
            if !part.validate_solid().is_empty() {
                return Err(OpError::InvalidResult(issues).in_part(part.key()));
            }
            // A detached copy outlives this operation, which the error fails, and keeps its keys.
            let (result, _) = part.detach()?;
            return Err(OpError::Opened(Box::new(crate::Opened {
                part: std::sync::Arc::new(result),
                record: operation.report()?,
                sheets,
            })));
        }
        if let [golf_core::part::Issue::ShellOrientation { shell, .. }] = issues.as_slice() {
            return Err(OpError::InsideOut(*shell).in_part(part.key()));
        }
        let returned = containment == Containment::Returned
            && issues
                .iter()
                .all(|issue| matches!(issue, golf_core::part::Issue::ShellContainment { .. }));
        if !issues.is_empty() && !returned {
            return Err(OpError::InvalidResult(issues).in_part(part.key()));
        }
        check_changed_loops(part, &operation.report()?, inputs)
            .map_err(|error| error.in_part(part.key()))?;
        check_orientation(part).map_err(|error| error.in_part(part.key()))
    })
}

/// The bodies a result leaves open, where that is all that is wrong with it: each issue is a body
/// that is not closed, or an edge used fewer than twice.
fn left_open(
    part: &Part,
    issues: &[golf_core::part::Issue],
) -> Result<Option<Vec<golf_core::part::BodyKey>>, OpError> {
    let closure = |issue: &golf_core::part::Issue| match issue {
        golf_core::part::Issue::OpenBody { .. } => true,
        golf_core::part::Issue::Unpaired { uses, .. } => *uses < 2,
        _ => false,
    };
    if issues.is_empty() || !issues.iter().all(closure) {
        return Ok(None);
    }
    let mut bodies = Vec::new();
    for (key, body) in part.bodies() {
        for shell in body.shells() {
            if !part.shell_record(shell)?.closed_by_face_uses() {
                bodies.push(key);
                break;
            }
        }
    }
    Ok((!bodies.is_empty()).then_some(bodies))
}

fn check_changed_loops(
    part: &Part,
    record: &OperationRecord,
    inputs: &[&Part],
) -> Result<(), OpError> {
    // Only the faces the operation made or changed can have new loops.
    let touched = record
        .made
        .iter()
        .chain(&record.changed)
        .filter_map(|e| match *e {
            Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for f in touched.into_iter().filter(|&f| part.face_record(f).is_ok()) {
        if let FaceDomain::Parametric(d) = part.face(f)?.domain()?.as_ref()
            && d.domain.loops_cross()
            && !crossed_before(record, inputs, part, f)
        {
            return Err(OpError::CrossingLoops(f));
        }
    }
    Ok(())
}

fn check_orientation(part: &Part) -> Result<(), OpError> {
    if part.check_ownership().is_ok() {
        return Ok(());
    }
    // Loose operation faces have no shell from which to cast a ray.
    let coarse = part.mass_properties_to(COARSE_AGREEMENT)?;
    if coarse.volume > CLEAR_OF_ERROR * coarse.volume_error {
        return Ok(());
    }
    let volume = part.mass_properties()?.volume;
    if volume.is_nan() || volume <= 0. {
        return Err(OpError::NotPositive(volume));
    }
    Ok(())
}

/// Whether each place where the loops of face `f` of `part` cross is one where those of a face of
/// `inputs` it comes from, by `record`, cross, within the reach of the looser of their tolerances.
fn crossed_before(
    record: &OperationRecord,
    inputs: &[&Part],
    part: &Part,
    f: golf_core::part::FaceKey,
) -> bool {
    let Some((here, own)) = crossings(part, f) else {
        return false;
    };
    let before = record
        .sources
        .iter()
        .filter(|(x, _)| *x == Entity::Face(f))
        .filter_map(|(_, s)| match s.key {
            Entity::Face(from) => {
                crossings(inputs.iter().find(|input| input.key() == s.part)?, from)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    each_crossed_before(&here, own, &before)
}

/// Where loops cross, in space: at a point, or along a stretch through the points given.
#[derive(Clone, Debug, PartialEq)]
enum Crossing {
    At(Point3),
    Along(Vec<Point3>),
}

/// Whether there is a crossing in `here`, of a face of tolerance `own`, and each is one `before`,
/// of a face of the tolerance given, within the reach of the looser tolerance: a point at a point
/// or on a stretch, and a stretch all along a stretch.
fn each_crossed_before(here: &[Crossing], own: Own, before: &[(Vec<Crossing>, Own)]) -> bool {
    let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
    // How far `p` is from a crossing: from its point, or from the chords through its points.
    let from = |p: &Point3, c: &Crossing| match c {
        Crossing::At(q) => (p - q).length(),
        Crossing::Along(points) => points
            .windows(2)
            .map(|w| golf_spaces::segment_distance(&[w[0], w[1]], *p))
            .fold(f64::INFINITY, f64::min),
    };
    !here.is_empty()
        && here.iter().all(|c| {
            before.iter().any(|(theirs, tolerance)| {
                let reach = tolerances.reach(own.looser(*tolerance));
                theirs.iter().any(|t| match (c, t) {
                    (Crossing::At(p), _) => from(p, t) <= reach,
                    (Crossing::Along(points), Crossing::Along(_)) => {
                        points.iter().all(|p| from(p, t) <= reach)
                    }
                    (Crossing::Along(_), Crossing::At(_)) => false,
                })
            })
        })
}

/// Where the loops of face `f` of `part` cross, in space, and the face's tolerance; `None` where
/// the face has no parametric domain.
fn crossings(part: &Part, f: golf_core::part::FaceKey) -> Option<(Vec<Crossing>, Own)> {
    let face = part.face(f).ok()?;
    let g = face.ray_geometry_local()?;
    let at = |uv| g.surface.isometry * g.surface.geometry.point(uv);
    let found = g
        .domain
        .loop_crossings()
        .into_iter()
        .map(|c| match c {
            LoopCrossing::At(uv) => Crossing::At(at(uv)),
            LoopCrossing::Along(points) => Crossing::Along(points.into_iter().map(at).collect()),
        })
        .collect();
    Some((found, Own::face(face.record())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOLUME_ROUNDING: f64 = 1e-12;

    fn cube() -> Part {
        crate::cuboid(1., 1., 1.).expect("the box is valid").0
    }

    #[test]
    fn an_empty_result_is_refused_only_where_the_operation_refuses_one() {
        let empty = || Operation::new(Part::new().expect("new stream")).expect("idle empty stream");
        assert_eq!(
            checked(empty(), Empty::Refused).map(|_| ()),
            Err(OpError::EmptyResult)
        );
        assert_eq!(checked(empty(), Empty::Allowed).map(|_| ()), Ok(()));
    }

    #[test]
    fn a_face_s_crossings_are_let_through_only_where_its_source_crossed() {
        let tight = Own::of(golf_core::part::BASE_TOLERANCE);
        let p = |x: f64| Point3::new(x, 0., 0.);
        let at = |x: f64| Crossing::At(p(x));
        let along = |from: f64, to: f64| Crossing::Along(vec![p(from), p((from + to) / 2.), p(to)]);
        let passes = |here: &[Crossing], before: &[Crossing]| {
            each_crossed_before(here, tight, &[(before.to_vec(), tight)])
        };
        // At the source's crossings, to within their reach: the operation made none.
        assert!(passes(&[at(0.), at(1. + 1e-6)], &[at(0.), at(1.)]));
        // A crossing the source does not have, beside one it does.
        assert!(!passes(&[at(0.), at(0.5)], &[at(0.), at(1.)]));
        // A crossing with no source that crossed.
        assert!(!each_crossed_before(&[at(0.)], tight, &[]));
        // Within the reach of a looser source.
        assert!(each_crossed_before(
            &[at(0.05)],
            tight,
            &[(vec![at(0.)], Own::of(0.01))]
        ));
        // A slit kept, or a part of it, and a point on it.
        assert!(passes(
            &[along(0., 1.), along(0.2, 0.6), at(0.4)],
            &[along(0., 1.)]
        ));
        // A slit made longer, or one that starts where the source only crossed at a point.
        assert!(!passes(&[along(0., 2.)], &[along(0., 1.)]));
        assert!(!passes(&[along(0., 1.)], &[at(0.)]));
    }

    #[test]
    fn a_result_with_a_face_missing_is_returned_as_a_sheet_and_leaves_the_target() {
        for containment in [Containment::Refused, Containment::Returned] {
            a_result_with_a_face_missing_is_opened(containment);
        }
    }

    fn a_result_with_a_face_missing_is_opened(containment: Containment) {
        let mut part = cube();
        let face = part.faces().next().expect("box face").0;
        let shells = part
            .face_shells(face)
            .expect("face shell index")
            .iter()
            .map(|&shell| {
                (
                    shell,
                    part.shell(shell)
                        .expect("shell record")
                        .face_keys()
                        .filter(|&key| key != face)
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        let failure = part.edit(|operation| {
            let mut batch = operation.batch().expect("first batch");
            let reference = batch.face(face).expect("existing face");
            batch.remove_face(reference).expect("remove face");
            for (shell, faces) in shells {
                let shell = batch.shell(shell).expect("existing shell");
                let faces = faces
                    .into_iter()
                    .map(|face| batch.face(face))
                    .collect::<Result<Vec<_>, _>>()
                    .expect("remaining faces");
                batch
                    .set_shell_faces(shell, faces)
                    .expect("open shell membership");
            }
            batch
                .materialize()
                .expect("open shell is structurally valid");
            let issues = operation.part().expect("candidate").validate_solid();
            assert_eq!(issues.len(), 4);
            assert!(
                issues
                    .iter()
                    .all(|issue| matches!(issue, golf_core::part::Issue::Unpaired { uses: 1, .. }))
            );
            validate_from(operation, Empty::Refused, containment, &[])
        });
        let Err(OpError::Opened(opened)) = failure else {
            panic!("an open result, not {failure:?}");
        };
        let [sheet] = opened.sheets[..] else {
            panic!("one sheet, not {:?}", opened.sheets);
        };
        let result = &opened.part;
        assert_eq!(result.bodies().count(), 0);
        assert_eq!(result.validate_solid(), []);
        let shell = result.sheet(sheet).expect("the sheet").shell;
        assert_eq!(
            result.shell(shell).expect("its shell").face_keys().count(),
            5
        );
        assert!(
            opened
                .record
                .made
                .contains(&golf_core::part::Entity::Sheet(sheet))
        );
        assert_eq!(part.faces().count(), 6);
        assert_eq!(part.bodies().count(), 1);
        Operation::new(part).expect("the rejected edit releases the box");
    }

    fn turn(operation: &mut Operation, shell: ShellKey) -> ShellKey {
        let part = operation.part().expect("accepted part");
        let faces = part
            .shell(shell)
            .expect("shell exists")
            .face_keys()
            .map(|face| {
                let rec = part.face(face).expect("shell face exists");
                (
                    face,
                    rec.surface_key(),
                    rec.placement_local,
                    rec.same_sense(),
                )
            })
            .collect::<Vec<_>>();
        let mut batch = operation.batch().expect("turn batch");
        for (face, surface, placement, same) in faces {
            let face = batch.face(face).expect("existing face");
            let surface = batch.surface(surface).expect("existing surface");
            batch
                .set_face_surface(face, surface, placement, !same)
                .expect("reverse sense");
        }
        let result = batch
            .materialize()
            .expect("structurally complete reversed shell");
        result
            .changes()
            .shell(shell)
            .expect("valid map")
            .expect("retained shell")
    }

    #[test]
    fn a_result_turned_inside_out_faces_into_the_solid() {
        let part = cube();
        let shell = part.shells().next().expect("box shell").0;
        let mut operation = Operation::new(part).expect("start the edit");
        let shell = turn(&mut operation, shell);
        let context = operation.part().expect("candidate context").key();
        assert_eq!(
            checked(operation, Empty::Refused).map(|_| ()),
            Err(OpError::InsideOut(shell).in_part(context))
        );
    }

    #[test]
    fn a_result_inside_out_with_no_shells_has_no_positive_volume() {
        let part = cube();
        let shell = part.shells().next().expect("box shell").0;
        let mut operation = Operation::new(part).expect("start the edit");
        let shell = turn(&mut operation, shell);
        let owner = operation
            .part()
            .expect("candidate")
            .shell_body(shell)
            .expect("shell exists")
            .expect("box body");
        let mut batch = operation.batch().expect("shell removal batch");
        let owner = batch.body(owner).expect("candidate body");
        batch.remove_body(owner).expect("remove owner");
        let reference = batch.shell(shell).expect("candidate shell");
        batch.remove_shell(reference).expect("remove shell");
        batch.materialize().expect("orphan faces are allowed");
        match checked(operation, Empty::Refused) {
            Err(OpError::NotPositive(volume)) => {
                assert_eq!(volume, 0., "no closed body contributes volume")
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
    }

    fn hollow() -> (Part, ShellKey) {
        let mut part = crate::cuboid(10., 10., 10.).expect("box").0;
        let mut void = crate::cuboid(2., 2., 2.).expect("void box").0;
        void.edit(|op| op.move_by(&golf_spaces::Isometry3::translation(4., 4., 4.)))
            .expect("idle moved void");
        crate::boolean(&mut part, &void, crate::BooleanOp::Cut).expect("cut enclosed void");
        assert_eq!(part.shells().count(), 2);
        let void = part
            .shells()
            .find(|(key, _)| part.shell_kind(*key) == Ok(Some(ShellKind::Void)))
            .expect("void shell")
            .0;
        (part, void)
    }

    #[test]
    fn a_void_touching_its_body_is_returned_only_where_the_operation_returns_one() {
        let mut part = crate::cuboid(10., 10., 10.).expect("box").0;
        let mut ball = crate::sphere(5.).expect("sphere").0;
        ball.edit(|op| op.move_by(&golf_spaces::Isometry3::translation(5., 5., 5.)))
            .expect("idle moved sphere");
        crate::boolean(&mut part, &ball, crate::BooleanOp::Cut).expect("the cut is returned");
        let issues = part.validate();
        assert!(
            matches!(
                issues.as_slice(),
                [golf_core::part::Issue::ShellContainment { .. }]
            ),
            "{issues:?}"
        );
        let (copy, _) = part.fork().expect("fork the hollow box");
        let mut returned = Operation::new(copy).expect("start the edit");
        assert_eq!(
            validate_from(&mut returned, Empty::Refused, Containment::Returned, &[]),
            Ok(())
        );
        let refused = Operation::new(part).expect("start the edit");
        let context = refused.part().expect("candidate context").key();
        assert_eq!(
            checked(refused, Empty::Refused).map(|_| ()),
            Err(OpError::InvalidResult(issues).in_part(context))
        );
    }

    #[test]
    fn a_void_reassigned_to_its_own_body_is_inside_out() {
        let (part, void) = hollow();
        let (key, body) = part.bodies().next().expect("hollow body");
        let (key, outer) = (key, body.bounding);
        let mut operation = Operation::new(part).expect("start edit");
        let mut batch = operation.batch().expect("edit");
        let owner = batch.body(key).expect("owner");
        let outer = batch.shell(outer).expect("bounding shell");
        let inner = batch.shell(void).expect("former void");
        batch
            .set_body_shells(owner, outer, Vec::new())
            .expect("clear void");
        batch
            .add_body(inner, Vec::new(), None)
            .expect("independent shell");
        batch.materialize().expect("ownership complete");
        let context = operation.part().expect("candidate").key();
        assert_eq!(
            checked(operation, Empty::Refused).map(|_| ()),
            Err(OpError::InsideOut(void).in_part(context))
        );
    }

    #[test]
    fn a_void_outside_its_body_is_invalid() -> Result<(), OpError> {
        let mut part = cube();
        let mut other = cube();
        other.edit(|op| op.move_by(&golf_spaces::Isometry3::translation(3., 0., 0.)))?;
        crate::boolean(&mut part, &other, crate::BooleanOp::Fuse)?;
        let mut op = Operation::new(part)?;
        let bodies = op
            .part()?
            .bodies()
            .map(|(_, b)| b.bounding)
            .collect::<Vec<_>>();
        assert_eq!(bodies.len(), 2);
        let inner = turn(&mut op, bodies[1]);
        let part = op.part()?;
        let outer = bodies[0];
        let owner = part.shell_body(outer)?.expect("bounding body");
        let removed = part.shell_body(inner)?.expect("second body");
        let mut batch = op.batch()?;
        let owner = batch.body(owner)?;
        let removed = batch.body(removed)?;
        let a = batch.shell(outer)?;
        let b = batch.shell(inner)?;
        batch.remove_body(removed)?;
        batch.set_body_shells(owner, a, vec![b])?;
        batch.materialize()?;
        assert!(matches!(
            op.part()?.validate().as_slice(),
            [golf_core::part::Issue::ShellContainment { first, second, .. }]
                if *first == outer && *second == inner
        ));
        Ok(())
    }

    #[test]
    fn a_void_turned_to_face_into_the_solid_is_refused_though_the_volume_stays_positive() {
        let (part, void) = hollow();
        let mut operation = Operation::new(part).expect("start the edit");
        let void = turn(&mut operation, void);
        let volume = operation
            .part()
            .expect("candidate")
            .mass_properties()
            .expect("face domains")
            .volume;
        assert!(
            (volume - 1008.).abs() <= VOLUME_ROUNDING * 1008.,
            "{volume}"
        );
        let context = operation.part().expect("candidate context").key();
        assert_eq!(
            checked(operation, Empty::Refused).map(|_| ()),
            Err(OpError::InsideOut(void).in_part(context))
        );
    }

    #[test]
    fn a_box_thinner_than_ten_tolerances_inside_out_is_refused() {
        let mut part = crate::cuboid(1., 5e-7, 1.).expect("thin box").0;
        let shell = part.shells().next().expect("box shell").0;
        let failure = part.edit(|operation| {
            let shell = turn(operation, shell);
            let context = operation.part()?.key();
            let result = validate(operation, Empty::Refused);
            assert_eq!(result, Err(OpError::InsideOut(shell).in_part(context)));
            result
        });
        assert!(failure.is_err());
        let unchanged = Operation::new(part).expect("failed edit releases the source");
        assert!(checked(unchanged, Empty::Refused).is_ok());
    }
}
