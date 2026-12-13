/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;
use crate::geometry::Location;
use crate::geometry::Mark;
use crate::geometry::Umm;
use crate::geometry::meet::Meet;
use crate::geometry::meet::intersections;
use crate::part::Issue;
use crate::part::PartError;

/// What a mark meets on its face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkContact {
    /// An edge of one of the face's loops.
    Edge(EdgeKey),
    /// Another of the marks compared, by its place among them.
    Mark(usize),
}

/// Where a mark meets an edge of its face or another of its marks: a point, or a stretch along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkMeet {
    /// The edge or mark the mark meets.
    pub with: MarkContact,
    /// On the mark, in its `u`: the same value twice at a point, or the ends of the stretch.
    pub on_mark: (f64, f64),
    /// On the other curve, in its `u`, in the order matching `on_mark`.
    pub on_other: (f64, f64),
    /// Whether the two run along each other over a stretch.
    pub along: bool,
}

impl Part {
    /// The distance within which `mark` meets the curves of `face`: the largest of the base
    /// tolerance, the mark's, the face's and `other`'s.
    fn mark_reach(&self, face: &Face, mark: &Mark, other: f64) -> f64 {
        crate::part::BASE_TOLERANCE
            .max(mark.tolerance)
            .max(face.tolerance)
            .max(other)
    }

    /// Where `mark`, on face `face`, meets the face's edges and each of `others`, sorted along the
    /// mark; `skip` is the place of `mark` itself in `others`, which it is not compared with.
    pub fn mark_meets(
        &self,
        face: FaceKey,
        mark: &Mark,
        others: &[Mark],
        skip: Option<usize>,
    ) -> Result<Vec<MarkMeet>, OperationError> {
        let record = self.face_record(face)?;
        let surface = record.owned_surface_local();
        let curve = mark.curve_on(surface.clone()).map_err(PartError::from)?;
        let range = (mark.range().0.0, mark.range().1.0);
        let mut found = Vec::new();
        let mut add = |with, meets: Vec<Meet<golf_spaces::Vector3>>| {
            found.extend(meets.into_iter().map(|meet| match meet {
                Meet::Point { a, b, .. } => MarkMeet {
                    with,
                    on_mark: (a, a),
                    on_other: (b, b),
                    along: false,
                },
                Meet::Overlap { a, b } => MarkMeet {
                    with,
                    on_mark: a,
                    on_other: b,
                    along: true,
                },
            }));
        };
        for e in record.edges_uncached() {
            let edge = self.edge_record(e)?;
            let (from, to) = edge.range();
            let reach = self.mark_reach(record, mark, edge.tolerance());
            let meets = intersections(
                &curve.borrowed(),
                range,
                &edge.curve_local(),
                (from.0, to.0),
                reach,
            );
            add(MarkContact::Edge(e), meets);
        }
        for (i, other) in others.iter().enumerate() {
            if Some(i) == skip {
                continue;
            }
            let other_curve = other.curve_on(surface.clone()).map_err(PartError::from)?;
            let reach = self.mark_reach(record, mark, other.tolerance);
            let meets = intersections(
                &curve.borrowed(),
                range,
                &other_curve.borrowed(),
                (other.range().0.0, other.range().1.0),
                reach,
            );
            add(MarkContact::Mark(i), meets);
        }
        found.sort_by(|x, y| x.on_mark.0.total_cmp(&y.on_mark.0));
        Ok(found)
    }

    /// Whether the point of `mark` at `u` is within reach of one of the mark's ends.
    pub fn at_mark_end(&self, face: FaceKey, mark: &Mark, u: f64) -> Result<bool, OperationError> {
        let record = self.face_record(face)?;
        let curve = mark
            .curve_on(record.owned_surface_local())
            .map_err(PartError::from)?;
        let reach = self.mark_reach(record, mark, 0.);
        let point = curve.point(Umm(u));
        let (from, to) = mark.range();
        Ok([from, to]
            .into_iter()
            .any(|end| (curve.point(end) - point).length() <= reach))
    }

    /// Where the point of `mark` at `u` lies against face `face`'s domain.
    pub fn locate_on_face(
        &self,
        face: FaceKey,
        mark: &Mark,
        u: f64,
    ) -> Result<Location, OperationError> {
        let record = self.face_record(face)?;
        let query = self.face(face)?;
        // A face whose domain cannot be built holds no point inside it.
        let Ok(domain) = query.domain() else {
            return Ok(Location::Outside);
        };
        let Some(parametric) = domain.parametric() else {
            return Ok(Location::Outside);
        };
        let periods = record.surface_local().geometry.periods();
        let uv = mark.pcurve().point(Umm(u));
        let uv = parametric.domain.in_period_window(periods, uv);
        Ok(parametric.domain.locate(uv, 0.))
    }

    /// An issue for each mark that is on no face of the part, leaves its face's domain, meets the
    /// face's loops or another of its marks other than at its ends, or runs along an edge of the
    /// face or another mark. [`Self::validate`] does not check marks: operations bring them into
    /// line with the faces after rebuilding them.
    pub fn validate_marks(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        for (face, _) in self.marks() {
            if self.face_record(face).is_err() {
                issues.push(Issue::MarkFace { face });
                continue;
            }
            let (keys, marks): (Vec<_>, Vec<_>) = self
                .face_marks(face)
                .map(|(key, mark)| (key, mark.clone()))
                .unzip();
            for (i, &key) in keys.iter().enumerate() {
                let issue = match self.mark_issue(face, (&keys, &marks), i) {
                    Ok(issue) => issue,
                    Err(error) => Some(Issue::MarkUnchecked {
                        face,
                        mark: key,
                        error: error.to_string(),
                    }),
                };
                issues.extend(issue);
            }
        }
        issues
    }

    fn mark_issue(
        &self,
        face: FaceKey,
        (keys, marks): (&[MarkKey], &[Mark]),
        i: usize,
    ) -> Result<Option<Issue>, OperationError> {
        let (key, mark) = (keys[i], &marks[i]);
        let meets = self.mark_meets(face, mark, marks, Some(i))?;
        for meet in &meets {
            let issue = match (meet.with, meet.along) {
                (MarkContact::Edge(edge), true) => Issue::MarkAlong {
                    face,
                    mark: key,
                    edge,
                },
                (MarkContact::Mark(other), true) => Issue::MarksCross {
                    face,
                    first: key,
                    second: keys[other],
                },
                (_, false) if self.at_mark_end(face, mark, meet.on_mark.0)? => continue,
                (MarkContact::Edge(_), false) => Issue::MarkOutside { face, mark: key },
                (MarkContact::Mark(other), false) => {
                    // A crossing at an end of the other mark only is a crossing of this one.
                    Issue::MarksCross {
                        face,
                        first: key,
                        second: keys[other],
                    }
                }
            };
            return Ok(Some(issue));
        }
        let (from, to) = mark.range();
        let middle = (from.0 + to.0) / 2.;
        Ok(
            (self.locate_on_face(face, mark, middle)? != Location::Inside)
                .then_some(Issue::MarkOutside { face, mark: key }),
        )
    }
}
