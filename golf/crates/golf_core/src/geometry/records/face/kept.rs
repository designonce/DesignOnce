/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;

use golf_bvh::Aabb;
use golf_spaces::Vector3;

use crate::geometry::DomainError;
use crate::geometry::DomainReport;
use crate::geometry::EdgeKey;
use crate::geometry::FaceMeasure;
use crate::geometry::VertexId;

type PlacedBox = (
    golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    Aabb<Vector3>,
);

#[derive(Debug, Default)]
pub(super) struct PlacedBounds(RwLock<Option<PlacedBox>>);

impl Clone for PlacedBounds {
    fn clone(&self) -> Self {
        Self(RwLock::new(
            *self.0.read().unwrap_or_else(|e| e.into_inner()),
        ))
    }
}

impl PlacedBounds {
    pub(super) fn get_or_try_init(
        &self,
        pose: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        make: impl FnOnce() -> Result<Aabb<Vector3>, DomainError>,
    ) -> Result<Aabb<Vector3>, DomainError> {
        if let Some((held, bounds)) = *self.0.read().unwrap_or_else(|e| e.into_inner())
            && held == pose
        {
            return Ok(bounds);
        }
        let bounds = make()?;
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Some((pose, bounds));
        Ok(bounds)
    }
}

/// A face's values computed when first asked for: its leaves, bounds, measure, tight bounds and
/// edge list.
#[derive(Clone, Debug, Default)]
pub(crate) struct FaceValues {
    pub(super) placed_tight_bounds: PlacedBounds,
    /// Made from the face's domain; empty for a face on a mesh.
    pub(crate) leaves: OnceLock<Arc<crate::geometry::FaceLeaves>>,
    /// A box holding the face, in the record's local frame.
    pub(crate) bounds: OnceLock<Aabb<Vector3>>,
    measure: KeptMeasure,
    pub(crate) tight_bounds: OnceLock<Aabb<Vector3>>,
    pub(crate) edges: OnceLock<Arc<Vec<EdgeKey>>>,
}

impl FaceValues {
    pub(crate) fn measure(&self) -> Option<FaceMeasure> {
        self.measure.get()
    }

    pub(crate) fn restore_measure(&mut self, value: FaceMeasure) {
        self.measure = KeptMeasure(RwLock::new(Some(value)));
    }

    pub(in crate::geometry) fn measure_to(
        &self,
        agree: f64,
        make: impl FnOnce() -> FaceMeasure,
    ) -> FaceMeasure {
        self.measure.get_or_make(agree, make)
    }

    /// Returns cached values valid for a replacement whose prepared values were carried.
    pub(crate) fn for_replacement(mut self, rigid_motion: bool) -> Self {
        self.edges.take();
        if rigid_motion {
            self.measure = KeptMeasure::default();
            self.bounds.take();
            self.tight_bounds.take();
            self.placed_tight_bounds = PlacedBounds::default();
        }
        self
    }
}

/// The tightest measure of a face made so far.
#[derive(Debug, Default)]
pub(in crate::geometry) struct KeptMeasure(RwLock<Option<FaceMeasure>>);

impl Clone for KeptMeasure {
    fn clone(&self) -> Self {
        KeptMeasure(RwLock::new(self.get()))
    }
}

impl KeptMeasure {
    /// The measure held, whether or not a thread panicked while holding the lock: a measure is
    /// only ever stored whole.
    pub(in crate::geometry) fn get(&self) -> Option<FaceMeasure> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The measure held if its agreement is `agree` or tighter, otherwise the one `make` gives,
    /// which is kept unless a tighter one was stored meanwhile.
    pub(in crate::geometry) fn get_or_make(
        &self,
        agree: f64,
        make: impl FnOnce() -> FaceMeasure,
    ) -> FaceMeasure {
        if let Some(held) = self.get().filter(|m| m.agreement <= agree) {
            return held;
        }
        let made = make();
        let mut slot = self.0.write().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(held) if held.agreement <= made.agreement => held.clone(),
            _ => slot.insert(made).clone(),
        }
    }
}

/// A face's domain: its loops in its surface's parameters, or a mesh face's own.
#[derive(Clone, Debug)]
pub enum FaceDomain {
    /// The loops in the surface's parameters, for a face whose surface is not a mesh.
    Parametric(ParametricDomain),
    /// The triangles and loops of a mesh face.
    Facets(FacetDomain),
}

impl FaceDomain {
    /// The domain in the surface's parameters, or `None` for a mesh face.
    pub fn parametric(&self) -> Option<&ParametricDomain> {
        match self {
            FaceDomain::Parametric(d) => Some(d),
            FaceDomain::Facets(_) => None,
        }
    }
}

/// A face's domain in its surface's parameters, with how it was made.
#[derive(Clone, Debug)]
pub struct ParametricDomain {
    /// The loops in the surface's parameters.
    pub domain: Arc<crate::geometry::Domain>,
    /// The approximations and repairs made to build the domain.
    pub report: DomainReport,
}

/// A mesh face's domain: all its patch's triangles, and each loop's points as the indices of the
/// patch's points, in the loop's order.
#[derive(Clone, Debug)]
pub struct FacetDomain {
    /// Each loop, as the indices of the patch's points.
    pub loops: Vec<Vec<u32>>,
    /// The vertex each coedge starts at, and the index of the patch's point matched to it.
    pub vertices: Vec<(VertexId, u32)>,
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use golf_spaces::Isometry3;
    use golf_spaces::Rigid;

    use super::*;

    /// How long a thread waits for another before the test fails.
    const WAIT: Duration = Duration::from_secs(10);

    fn pose(x: f64) -> Rigid<crate::geometry::Isometry<3>> {
        Rigid::new(Isometry3::translation(x, 0., 0.)).expect("a translation")
    }

    fn cube(x: f64) -> Aabb<Vector3> {
        Aabb {
            min: Vector3::new(x, 0., 0.),
            max: Vector3::new(x + 1., 1., 1.),
        }
    }

    #[test]
    fn a_pose_filled_while_another_makes_its_box_gets_its_own_box() {
        let bounds = Arc::new(PlacedBounds::default());
        let (entered, inside) = channel();
        let (resume, paused) = channel::<()>();
        let (first_sent, first_done) = channel();
        // Spawned rather than scoped, so that a thread a lock blocks does not hold up the failure.
        std::thread::spawn({
            let bounds = bounds.clone();
            move || {
                let made = bounds.get_or_try_init(pose(0.), || {
                    entered.send(()).expect("the test waits for the pause");
                    paused
                        .recv_timeout(WAIT)
                        .expect("the test resumes the first pose");
                    Ok(cube(0.))
                });
                first_sent
                    .send(made)
                    .expect("the test waits for the first box");
            }
        });
        inside
            .recv_timeout(WAIT)
            .expect("the first pose is making its box");
        let (second_sent, second_done) = channel();
        std::thread::spawn({
            let bounds = bounds.clone();
            move || {
                let made = bounds.get_or_try_init(pose(5.), || Ok(cube(5.)));
                second_sent
                    .send(made)
                    .expect("the test waits for the second box");
            }
        });
        let second = second_done
            .recv_timeout(WAIT)
            .expect("the second pose is not held up by the first's making");
        assert_eq!(second.ok(), Some(cube(5.)));
        resume.send(()).expect("the first pose is paused");
        let first = first_done
            .recv_timeout(WAIT)
            .expect("the first pose finishes");
        assert_eq!(first.ok(), Some(cube(0.)));
        let unmade = || -> Result<Aabb<Vector3>, DomainError> { panic!("the box is held") };
        assert_eq!(
            bounds.get_or_try_init(pose(0.), unmade).ok(),
            Some(cube(0.))
        );
        assert_eq!(
            bounds.get_or_try_init(pose(5.), || Ok(cube(5.))).ok(),
            Some(cube(5.))
        );
        assert_eq!(
            bounds.get_or_try_init(pose(5.), unmade).ok(),
            Some(cube(5.))
        );
    }
}
