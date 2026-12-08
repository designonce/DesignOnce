/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_clearance::ClearanceError;
use golf_clearance::Contacts;
use golf_clearance::How;
use golf_clearance::MeshedFaces;
use golf_clearance::Overlap;
use golf_clearance::State;
use golf_core::geometry::FaceKey;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use rayon::prelude::*;

use crate::AXIS_TOLERANCE;
use crate::FeatureError;
use crate::Hole;

/// How far apart along their axis two holes may be for them to pair, as a share of the larger
/// diameter.
const GAP_DIAMETERS: f64 = 1.;

/// What to look for between instances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssemblyOptions {
    /// How far apart, in mm, two instances may be and be in contact.
    pub within: f64,
    /// The least thickness, in mm, of a piece two instances enclose together for it to be an
    /// overlap: twice its volume over its area, which for a thin slab is how thick it is. `None`
    /// takes the larger of the two parts' tolerances.
    pub overlap_thickness: Option<f64>,
}

/// One of the assembly's parts and its holes, as [`Machined`](crate::Machined) finds them, both
/// in the part's own frame.
#[derive(Clone, Copy, Debug)]
pub struct AssemblyPart<'a> {
    /// The part.
    pub part: &'a Arc<Part>,
    /// Its holes, which [`PlacedHole::hole`] indexes.
    pub holes: &'a [Hole],
}

/// A part placed in the assembly: its place in the parts, and the placement from its frame to the
/// assembly's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    /// The part's place in the assembly's [`AssemblyPart`]s.
    pub part: usize,
    /// The motion from the part's frame to the assembly's.
    pub placement: golf_spaces::Rigid<Isometry3>,
}

/// A piece that two instances' parts enclose together, in the assembly's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct PartOverlap {
    /// Places in the instances, the lower first.
    pub instances: [usize; 2],
    /// The piece's volume, in cubic millimetres.
    pub volume: f64,
    /// The box around the piece, in mm.
    pub bounds: Aabb<Vector3>,
    /// A point on the piece's boundary.
    pub point: Point3,
    /// Whether it was found on the faces, and not on the meshes as the faces' intersection failed.
    pub exact: bool,
}

/// A hole of an instance: their places in the instances and in the instance's part's holes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlacedHole {
    /// The place of the instance in the instances.
    pub instance: usize,
    /// The place of the hole in the instance's [`AssemblyPart::holes`].
    pub hole: usize,
}

/// Two holes of different instances on one axis, near enough along it to be one path through
/// them.
#[derive(Clone, Debug, PartialEq)]
pub struct CoaxialHoles {
    /// The two holes, the lower first.
    pub holes: [PlacedHole; 2],
    /// How far apart they are along the axis, in mm: zero where they touch or overlap.
    pub gap: f64,
}

/// Where two instances touch, overlap or come within the distance asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    /// Places in the instances, the lower first.
    pub instances: [usize; 2],
    /// In the assembly's frame, faces named by their keys in their parts.
    pub contacts: Contacts,
}

impl Contact {
    /// Each instance's faces within the distance of the other's, or whose shapes overlap them,
    /// leaving out faces that meet the other's only at an edge, each in key order.
    pub fn faces(&self) -> [Vec<FaceKey>; 2] {
        [0, 1].map(|side| {
            self.contacts
                .faces
                .iter()
                .filter(|c| c.how != How::Edge)
                .map(|c| c.faces[side])
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        })
    }

    /// The least distance between the instances, in mm, where they neither touch nor overlap;
    /// `None` where they do.
    pub fn clearance(&self) -> Option<f64> {
        (self.contacts.state == State::Gap).then_some(self.contacts.nearest.distance)
    }
}

/// A pair of instances that could not be measured, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct SkippedPair {
    /// Places in the instances, the lower first.
    pub instances: [usize; 2],
    /// Why.
    pub error: ClearanceError,
}

/// What is found between the instances of an assembly, rather than within one part.
#[derive(Clone, Debug, PartialEq)]
pub struct AssemblyFeatures {
    /// By pair of instances, then by piece.
    pub overlaps: Vec<PartOverlap>,
    /// In order of their holes.
    pub coaxial_holes: Vec<CoaxialHoles>,
    /// By pair of instances.
    pub contacts: Vec<Contact>,
    /// By pair of instances.
    pub skipped: Vec<SkippedPair>,
}

impl AssemblyFeatures {
    /// The overlaps, coaxial holes and contacts of `instances` of `parts`.
    ///
    /// A pair of instances that cannot be measured is listed in [`skipped`](Self::skipped).
    ///
    /// # Errors
    ///
    /// - [`FeatureError::NoPart`] when an instance names a part `parts` does not have.
    /// - [`FeatureError::Clearance`] when a part cannot be meshed or its mesh moved.
    pub fn build(
        parts: &[AssemblyPart<'_>],
        instances: &[Instance],
        options: &AssemblyOptions,
    ) -> Result<Self, FeatureError> {
        let within = options.within;
        let used = instances.iter().map(|i| i.part).collect::<BTreeSet<_>>();
        let meshes = used
            .into_par_iter()
            .filter_map(|p| Some((p, parts.get(p)?)))
            .map(|(p, part)| {
                let meshed = MeshedFaces::of_part(part.part.clone(), None)?;
                Ok((p, (meshed, tolerance(part.part))))
            })
            .collect::<Result<BTreeMap<_, _>, ClearanceError>>()?;
        let placed = instances
            .par_iter()
            .enumerate()
            .map(|(instance, i)| {
                let (mesh, tolerance) = meshes.get(&i.part).ok_or(FeatureError::NoPart {
                    instance,
                    part: i.part,
                })?;
                Ok((mesh.moved_by(i.placement)?, *tolerance))
            })
            .collect::<Result<Vec<_>, FeatureError>>()?;
        let pairs = (0..placed.len())
            .flat_map(|a| (a + 1..placed.len()).map(move |b| [a, b]))
            .filter(|&[a, b]| placed[a].0.may_be_within(&placed[b].0, within))
            .collect::<Vec<_>>();
        let measured = pairs
            .par_iter()
            .map(|&[a, b]| {
                (
                    golf_clearance::contacts_within(&placed[a].0, &placed[b].0, within),
                    [a, b],
                )
            })
            .collect::<Vec<_>>();
        let mut found = Self {
            overlaps: Vec::new(),
            coaxial_holes: coaxial_holes(parts, instances),
            contacts: Vec::new(),
            skipped: Vec::new(),
        };
        for (measured, instances) in measured {
            match measured {
                Ok(Some(contacts)) => {
                    let thickness = options
                        .overlap_thickness
                        .unwrap_or_else(|| placed[instances[0]].1.max(placed[instances[1]].1));
                    match overlaps(instances, &contacts, &placed, thickness) {
                        Ok(pieces) => found.overlaps.extend(pieces),
                        Err(error) => found.skipped.push(SkippedPair { instances, error }),
                    }
                    found.contacts.push(Contact {
                        instances,
                        contacts,
                    });
                }
                Ok(None) => {}
                Err(error) => found.skipped.push(SkippedPair { instances, error }),
            }
        }
        Ok(found)
    }
}

/// The pieces two instances enclose together, where their contacts show an overlap.
fn overlaps(
    instances: [usize; 2],
    contacts: &Contacts,
    placed: &[(MeshedFaces, f64)],
    thickness: f64,
) -> Result<Vec<PartOverlap>, ClearanceError> {
    if contacts.state != State::Overlap {
        return Ok(Vec::new());
    }
    let (pieces, exact) = match &contacts.overlap {
        Overlap::Volume { pieces, .. } => (pieces.clone(), true),
        Overlap::Failed {
            estimate: Some(e), ..
        } => (e.pieces.clone(), false),
        // A piece of one inside the other, with no faces crossing: their intersection is found
        // on its own.
        Overlap::Inside { .. } => {
            let [a, b] = instances.map(|i| &placed[i].0);
            (golf_clearance::common_pieces(a, b)?, true)
        }
        Overlap::Failed {
            error,
            estimate: None,
        } => return Err(error.clone()),
        _ => (Vec::new(), true),
    };
    if pieces.is_empty() {
        return Err(ClearanceError::Failed {
            operation: "overlap",
            message: "the faces' shapes overlap, and no volume was found between them",
        });
    }
    Ok(pieces
        .into_iter()
        .filter(|p| 2. * p.volume > thickness * p.area)
        .map(|p| PartOverlap {
            instances,
            volume: p.volume,
            bounds: p.bounds,
            point: p.point,
            exact,
        })
        .collect())
}

/// The largest tolerance of the part's vertices, edges and faces.
fn tolerance(part: &Part) -> f64 {
    part.vertices()
        .map(|(_, v)| v.tolerance())
        .chain(part.edges().map(|(_, e)| e.tolerance()))
        .chain(part.faces().map(|(_, f)| f.tolerance()))
        .fold(0., f64::max)
}

/// A hole's axis and its two ends, in the assembly's frame.
struct Bore {
    at: PlacedHole,
    diameter: f64,
    origin: Point3,
    direction: Vector3,
    ends: [Point3; 2],
}

impl Bore {
    fn distance_to(&self, p: Point3) -> f64 {
        let off = p - self.origin;
        (off - self.direction * off.dot(self.direction)).length()
    }

    /// Where the bore starts and ends along `self`'s axis, the lower first.
    fn span_on(&self, axis: &Self) -> (f64, f64) {
        let [a, b] = self.ends.map(|e| (e - axis.origin).dot(axis.direction));
        (a.min(b), a.max(b))
    }
}

/// Each pair of holes of different instances whose ends each lie within [`AXIS_TOLERANCE`] of the
/// other's axis, and no further apart along it than the larger diameter.
fn coaxial_holes(parts: &[AssemblyPart<'_>], instances: &[Instance]) -> Vec<CoaxialHoles> {
    let bores = instances
        .iter()
        .enumerate()
        .flat_map(|(instance, i)| {
            parts[i.part]
                .holes
                .iter()
                .enumerate()
                .map(move |(hole, h)| {
                    let axis = h.axis.moved(i.placement);
                    let origin = axis.origin();
                    let direction = axis.direction();
                    Bore {
                        at: PlacedHole { instance, hole },
                        diameter: h.diameter,
                        origin,
                        direction,
                        ends: [origin, origin + direction * h.depth],
                    }
                })
        })
        .collect::<Vec<_>>();
    bores
        .iter()
        .enumerate()
        .flat_map(|(i, a)| bores[i + 1..].iter().map(move |b| (a, b)))
        .filter(|(a, b)| a.at.instance != b.at.instance)
        .filter_map(|(a, b)| {
            let on_axis = a.ends.iter().all(|&e| b.distance_to(e) <= AXIS_TOLERANCE)
                && b.ends.iter().all(|&e| a.distance_to(e) <= AXIS_TOLERANCE);
            if !on_axis {
                return None;
            }
            let ((a_min, a_max), (b_min, b_max)) = (a.span_on(a), b.span_on(a));
            let gap = (b_min - a_max).max(a_min - b_max).max(0.);
            (gap <= a.diameter.max(b.diameter) * GAP_DIAMETERS).then_some(CoaxialHoles {
                holes: [a.at, b.at],
                gap,
            })
        })
        .collect()
}
