/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::Domain;
use crate::geometry::FaceLeafParts;
use crate::geometry::FaceLeaves;
use crate::geometry::Location;
use crate::geometry::Surface;
use crate::geometry::UVmm;

/// The fraction of a period within which rounding can place a parameter on either side of a seam.
const SEAM_SHARE: f64 = 1e-9;

/// A face's [`Domain`], borrowed or shared. It reads as the domain through
/// [`Deref`](std::ops::Deref).
#[derive(Clone, Debug)]
pub enum DomainRef<'a> {
    /// A borrowed domain.
    Borrowed(&'a Domain),
    /// A shared domain.
    Shared(Arc<Domain>),
}

impl std::ops::Deref for DomainRef<'_> {
    type Target = Domain;

    fn deref(&self) -> &Domain {
        match self {
            Self::Borrowed(domain) => domain,
            Self::Shared(domain) => domain,
        }
    }
}

impl<'a> From<&'a Domain> for DomainRef<'a> {
    fn from(domain: &'a Domain) -> Self {
        Self::Borrowed(domain)
    }
}

impl From<&Arc<Domain>> for DomainRef<'_> {
    fn from(domain: &Arc<Domain>) -> Self {
        Self::Shared(domain.clone())
    }
}

impl From<Arc<Domain>> for DomainRef<'_> {
    fn from(domain: Arc<Domain>) -> Self {
        Self::Shared(domain)
    }
}

/// A placed surface and the domain that trims it, with the face's bounds, leaves and their parts
/// where they are known.
#[derive(Clone)]
pub struct FaceGeometry<'a> {
    /// The face's surface, placed.
    pub surface: crate::geometry::PlacedOwnerRef<'a, Surface>,
    /// The face's loops, in the surface's parameters.
    pub domain: DomainRef<'a>,
    /// A box that holds the face, where it is known.
    pub bounds: Option<Aabb<Vector3>>,
    /// The face's leaves, where they are known.
    pub leaves: Option<Arc<FaceLeaves>>,
    /// The face's leaves cut to its box of parameters, which must be those
    /// [`leaf_parts`](Self::leaf_parts) would make.
    pub parts: Option<&'a FaceLeafParts<'a>>,
}

impl<'a> FaceGeometry<'a> {
    /// The face's leaves ([`face_leaves`](crate::geometry::face_leaves)) cut to its box of
    /// parameters: its parts where they are given, and otherwise made for this call from its kept
    /// leaves or from its domain; `None` for a face on a mesh.
    pub fn leaf_parts(&self) -> Option<Cow<'a, FaceLeafParts<'a>>> {
        if let Some(parts) = self.parts {
            return Some(Cow::Borrowed(parts));
        }
        let geometry: &'a Surface = self.surface.geometry.as_ref();
        let made = match self.leaves.as_deref() {
            Some(kept) => FaceLeafParts::new(geometry, kept),
            None => FaceLeafParts::of_face(geometry, &self.domain),
        };
        made.map(Cow::Owned)
    }

    /// The lowest corner of the domain's period window, or zero for a domain with no loops.
    pub fn low(&self) -> Point2 {
        self.domain
            .period_window(self.surface.geometry.periods())
            .unwrap_or(Point2::ZERO)
    }

    /// Whether `p`, a point of the surface, is in the face or on its boundary within `tolerance` in
    /// the parameters, its parameters taken in the window that starts at `low`.
    pub fn holds(&self, p: &Point3, low: Point2, tolerance: f64) -> bool {
        let Some(uv) = self.uv_from(p, low) else {
            return false;
        };
        let inside = |uv: UVmm| self.domain.locate(uv, tolerance) != Location::Outside;
        if inside(uv) {
            return true;
        }
        // A point at a side of the window is also at the other side, a period away, where a face
        // round a whole period may hold it instead: as on its seam.
        let periods = self.surface.geometry.periods();
        let mut copies = vec![uv.0];
        for (i, period) in periods.into_iter().enumerate() {
            let Some(period) = period else {
                continue;
            };
            let near = SEAM_SHARE * period;
            let shift = match (uv.0[i] - low[i] <= near, low[i] + period - uv.0[i] <= near) {
                (true, _) => period,
                (_, true) => -period,
                _ => continue,
            };
            copies = copies
                .into_iter()
                .flat_map(|c| {
                    let mut moved = c;
                    moved[i] += shift;
                    [c, moved]
                })
                .collect();
        }
        copies.into_iter().skip(1).any(|c| inside(UVmm(c)))
    }

    /// Whether `p`, a point of the surface, is on the face's boundary within `tolerance` in the
    /// parameters, its parameters taken in the window that starts at `low`.
    pub fn on_boundary(&self, p: &Point3, low: Point2, tolerance: f64) -> bool {
        self.uv_from(p, low)
            .is_some_and(|uv| self.domain.locate(uv, tolerance) == Location::On)
    }

    /// Whether `p`, a point of the surface, is in the face or on its boundary within `tolerance` in
    /// the parameters.
    pub fn contains(&self, p: &Point3, tolerance: f64) -> bool {
        self.holds(p, self.low(), tolerance)
    }

    /// The face's parameters at `p`, a point of its surface, inside its domain's period window.
    pub fn uv(&self, p: &Point3) -> Option<Point2> {
        self.uv_from(p, self.low()).map(|uv| uv.0)
    }

    fn uv_from(&self, p: &Point3, low: Point2) -> Option<UVmm> {
        let uv = self.surface.project(p, None).ok()?;
        Some(uv.into_window(UVmm(low), self.surface.geometry.periods()))
    }

    /// The [`bounds`](Self::bounds) field, or else a box that holds the face, worked out from its
    /// surface and domain.
    pub fn bounds(&self) -> Aabb<Vector3> {
        self.bounds.unwrap_or_else(|| {
            crate::geometry::face_bounds(self.surface.geometry, self.surface.isometry, &self.domain)
        })
    }
}
