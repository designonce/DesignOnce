/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_spaces::Point3;
use golf_spaces::Vector3;
use rayon::prelude::*;

use crate::geometry::AccessError;
use crate::geometry::DomainError;
use crate::geometry::FaceMeasure;
use crate::geometry::FaceWalls;
use crate::part::FaceKey;
use crate::part::Part;
use crate::part::ShellKey;

/// How many faces a part needs before they are measured in parallel: below it, starting the
/// threads costs more than they save.
pub(in crate::part) const PARALLEL_FACES: usize = 64;

/// A closed part's volume, the area of its faces, and its centre of mass.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MassProperties {
    /// The volume, in cubic millimetres.
    pub volume: f64,
    /// Estimated error from integration, placement, trim gaps and the residual vector area.
    pub volume_error: f64,
    /// The area of the faces, in square millimetres.
    pub area: f64,
    /// `None` where the volume is zero, as for a part with no faces.
    pub centre: Option<Point3>,
    /// Whether every face's integrals agreed before halving ran out or stopped lowering their
    /// errors.
    pub converged: bool,
}

impl Part {
    /// The box around the faces, wires and points that have bounds.
    pub fn bounds(&self) -> Result<Option<golf_bvh::Aabb<Vector3>>, AccessError> {
        self.placed_bounds.get(self.context(), || {
            let faces = self.faces().map(|(key, _)| {
                crate::geometry::available_geometry(
                    self.face(key)?
                        .bounds()
                        .map(crate::geometry::typed::Bounds::raw),
                )
            });
            let other = self
                .shells()
                .filter(|(_, s)| !matches!(s.contents(), crate::part::ShellContents::Faces(_)))
                .map(|(key, _)| {
                    crate::geometry::available_geometry(
                        self.shell(key)?
                            .bounds()
                            .map(|bounds| bounds.map(crate::geometry::typed::Bounds::raw)),
                    )
                    .map(Option::flatten)
                });
            faces
                .chain(other)
                .try_fold(None, |bounds: Option<golf_bvh::Aabb<_>>, next| {
                    Ok(match next? {
                        Some(next) => Some(bounds.map_or(next, |held| held.union(&next))),
                        None => bounds,
                    })
                })
        })
    }

    /// Whether a closed shell's faces point out of it, found from that shell's faces alone;
    /// `None` where that cannot be decided.
    pub fn shell_faces_out(&self, key: ShellKey) -> Result<Option<bool>, DomainError> {
        let shell = self.shell_record(key)?;
        // Reversing every face preserves the ray domain and reverses its normal. Reversing
        // only some trims leaves an inconsistent boundary, so a ray cannot certify its facing.
        let mut trim_sense = None;
        for face in shell.face_keys() {
            let domain = self.face(face)?.domain()?;
            if let Some(parameters) = domain.parametric() {
                let outer = parameters
                    .domain
                    .loops()
                    .iter()
                    .any(|l| l.kind == crate::geometry::LoopKind::Outer);
                if trim_sense
                    .replace(outer)
                    .is_some_and(|previous| previous != outer)
                {
                    return Ok(None);
                }
            }
        }
        if shell.face_records().all(|face| {
            !matches!(
                face.surface_local().as_geometry(),
                crate::geometry::Surface::Mesh(_)
            )
        }) {
            let crossed = self
                .shell(key)?
                .crossed_off_local(crate::part::BASE_TOLERANCE)?;
            return Ok(crossed.map(|faces| faces.len() % 2 == 0));
        }
        if shell.face_records().any(|face| {
            !matches!(
                face.surface_local().as_geometry(),
                crate::geometry::Surface::Mesh(_)
            )
        }) {
            return Ok(None);
        }
        let measures = shell
            .face_keys()
            .map(|face| {
                self.face(face)?
                    .measure_to_local(crate::geometry::MEASURE_AGREEMENT)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let signed =
            FaceMeasure::enclosed(measures.iter(), self.shell(key)?.bounds_local()?).volume;
        Ok((signed.is_finite() && signed != 0.).then_some(signed > 0.))
    }

    /// The walls of the part's faces, in their bodies' frames: through each shell's kept tree of
    /// its faces' boxes where every face is in one shell, else of every face at once. The shells'
    /// faces must be the part's own records, as they are once an edit ends.
    pub fn face_walls_local(&self, tolerance: f64) -> Result<FaceWalls<'_>, AccessError> {
        if self.each_face_in_one_shell() {
            return self.shell_walls_local(self.shells().map(|(key, _)| key), tolerance);
        }
        let faces = self
            .faces()
            .map(|(key, _)| Ok((key, self.face(key)?.ray_geometry_local())))
            .collect::<Result<Vec<_>, AccessError>>()?;
        let walls = FaceWalls::from_prepared(faces, tolerance);
        self.validate_read()?;
        Ok(walls)
    }

    /// The walls of the faces of `shells`, through each shell's kept tree of its faces' boxes, in
    /// their bodies' frames.
    pub fn shell_walls_local(
        &self,
        shells: impl IntoIterator<Item = ShellKey>,
        tolerance: f64,
    ) -> Result<FaceWalls<'_>, AccessError> {
        let shells = shells
            .into_iter()
            .map(|key| self.shell(key)?.prepared_shell_local())
            .collect::<Result<Vec<_>, AccessError>>()?;
        let walls = FaceWalls::with_prepared_trees(shells, tolerance);
        self.validate_read()?;
        Ok(walls)
    }

    /// [`Self::mass_properties_to`] at [`crate::geometry::MEASURE_AGREEMENT`].
    pub fn mass_properties(&self) -> Result<MassProperties, DomainError> {
        self.mass_properties_to(crate::geometry::MEASURE_AGREEMENT)
    }

    /// The area of every face and the volume and centre of mass of the solids.
    /// Each face is measured to `agree` ([`crate::geometry::FaceQuery::measure_to_local`]).
    pub fn mass_properties_to(&self, agree: f64) -> Result<MassProperties, DomainError> {
        self.validate_read()?;
        let faces = self.faces().map(|(k, _)| k).collect::<Vec<_>>();
        if faces.len() >= PARALLEL_FACES {
            self.warm_derived_parallel().map_err(|_| {
                DomainError::from(crate::geometry::AccessError::Context(
                    crate::geometry::ContextError::Inconsistent,
                ))
            })?;
        }
        let measure = |&key: &FaceKey| {
            self.face(key)
                .map_err(DomainError::from)?
                .measure_to_local(agree)
        };
        // Measured in parallel where there are enough faces to pay for it, and summed in key order
        // so that the sum does not depend on the threads.
        let measures = match faces.len() >= PARALLEL_FACES {
            true => faces.par_iter().map(measure).collect::<Result<Vec<_>, _>>(),
            false => faces.iter().map(measure).collect::<Result<Vec<_>, _>>(),
        }?;
        let area = measures.iter().map(|m| m.area).sum();
        let converged = measures.iter().all(|m| m.converged);
        let enclosed = self.enclosed_faces(faces.into_iter().zip(&measures), false)?;
        self.validate_read()?;
        Ok(MassProperties {
            volume: enclosed.volume,
            volume_error: enclosed.volume_error,
            area,
            centre: enclosed.centre(),
            converged,
        })
    }

    /// Includes cavities with their solid. Faces of no body, sheet or wireframe form a separate
    /// group where `loose`, and add nothing otherwise. Open bodies and sheets add no volume.
    /// `faces` are measured in their bodies' own frames; the result is in the part's.
    pub fn enclosed_faces<'a>(
        &self,
        faces: impl Iterator<Item = (FaceKey, &'a FaceMeasure)>,
        loose: bool,
    ) -> Result<crate::geometry::EnclosedMeasure, DomainError> {
        let mut remaining: BTreeMap<_, _> = faces.collect();
        let mut total = None::<crate::geometry::EnclosedMeasure>;
        let mut add = |faces: Vec<(FaceKey, &FaceMeasure)>,
                       at: Option<golf_spaces::Rigid<golf_spaces::Isometry3>>|
         -> Result<(), DomainError> {
            if faces.is_empty() {
                return Ok(());
            }
            let mut bounds = None::<golf_bvh::Aabb<_>>;
            for &(key, _) in &faces {
                let next = self.face(key)?.bounds_local()?;
                bounds = Some(bounds.map_or(next, |b| b.union(&next)));
            }
            let body = FaceMeasure::enclosed(faces.iter().map(|&(_, m)| m), bounds);
            let body = at.map_or(body, |at| body.placed(at));
            match &mut total {
                Some(sum) => sum.add_body(body),
                None => total = Some(body),
            }
            Ok(())
        };
        for (_, body) in self.bodies() {
            let closed = self.shell_record(body.bounding)?.closed_by_face_uses();
            let mut group = Vec::new();
            for shell in body.shells() {
                for key in self.shell_record(shell)?.face_keys() {
                    if let Some(m) = remaining.remove(&key)
                        && closed
                    {
                        group.push((key, m));
                    }
                }
            }
            add(group, Some(body.placement.rigid()))?;
        }
        for (_, sheet) in self.sheets() {
            for key in self.shell_record(sheet.shell)?.face_keys() {
                remaining.remove(&key);
            }
        }
        if loose {
            add(remaining.into_iter().collect(), None)?;
        }
        Ok(total.unwrap_or_default())
    }
}
