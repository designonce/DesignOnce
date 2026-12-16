/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::Weak;

use golf::modelling_api::BoundingBox;
use golf::modelling_api::Location;
use golf::modelling_api::Mesh;
use golf::modelling_api::ModelError;
use golf::modelling_api::Part;
use golf::spaces::Rotation3;
use serde_json::Value;
use serde_json::json;

use crate::run::Shown;

/// The run's chord as a fraction of the part's box's diagonal.
const CHORD_FRACTION: f64 = 1e-3;
/// The finest chord a run meshes at, and `validate` takes, and the coarsest a run meshes at, in
/// millimetres.
pub const FINEST_CHORD: f64 = 1e-3;
const COARSEST_CHORD: f64 = 0.25;
/// The diagonal taken for a part whose box could not be found, in millimetres.
const UNKNOWN_DIAGONAL: f64 = 1.;

/// The chord tolerance a run meshes a part at: `CHORD_FRACTION` of its box's diagonal, from
/// `FINEST_CHORD` to `COARSEST_CHORD`.
pub fn run_chord(shown: &Shown) -> f64 {
    let diagonal = shown
        .part
        .bounding_box()
        .map(|b| b.size().length())
        .unwrap_or(UNKNOWN_DIAGONAL);
    (diagonal * CHORD_FRACTION).clamp(FINEST_CHORD, COARSEST_CHORD)
}

/// The chord tolerance a file of several parts is meshed at: `CHORD_FRACTION` of the diagonal of
/// the box around the parts that are not empty, from `FINEST_CHORD` to `COARSEST_CHORD`.
pub fn scene_chord<'a>(shown: impl IntoIterator<Item = &'a Shown>) -> Result<f64, ModelError> {
    let bounds = shown
        .into_iter()
        .filter(|shown| !shown.is_empty())
        .try_fold(None::<BoundingBox>, |bounds, shown| {
            let next = shown.world_bounds()?;
            Ok::<_, ModelError>(Some(match bounds {
                Some(bounds) => BoundingBox {
                    min: bounds.min.min(next.min),
                    max: bounds.max.max(next.max),
                },
                None => next,
            }))
        })?;
    let diagonal = bounds
        .map(|bounds| bounds.size().length())
        .unwrap_or(UNKNOWN_DIAGONAL);
    Ok((diagonal * CHORD_FRACTION).clamp(FINEST_CHORD, COARSEST_CHORD))
}

/// How far the normals may turn across one triangle, in degrees.
pub const MESH_ANGLE: f64 = 15.;

#[derive(Clone, Debug)]
pub(crate) struct WorldBounds {
    part: Weak<Part>,
    location: Location,
    result: Result<BoundingBox, ModelError>,
}

impl Shown {
    /// Whether the part has no bodies, sheets or wireframes, as a placement of no bodies has none.
    pub fn is_empty(&self) -> bool {
        self.part.part().owners().next().is_none()
    }

    /// Materialize world geometry for operations that require a placed kernel part.
    pub fn world_part(&self) -> Result<Arc<Part>, ModelError> {
        if self.location == Location::IDENTITY {
            return Ok(self.part.clone());
        }
        self.fork_world_part().map(Arc::new)
    }

    pub(crate) fn fork_world_part(&self) -> Result<Part, ModelError> {
        let mut part = self.part.fork()?;
        if self.location != Location::IDENTITY {
            part.move_by(&self.location)?;
        }
        Ok(part)
    }

    pub fn world_bounds(&self) -> Result<BoundingBox, ModelError> {
        if self.location.pose().rotation() == Rotation3::IDENTITY {
            let bounds = self.part.bounding_box()?;
            return Ok(BoundingBox {
                min: self.location.point(bounds.min),
                max: self.location.point(bounds.max),
            });
        }
        let compute = || self.fork_world_part()?.bounding_box();
        let bounds = self.bounds.get_or_init(|| WorldBounds {
            part: Arc::downgrade(&self.part),
            location: self.location,
            result: compute(),
        });
        // A caller can replace the part or location on a cloned Shown.
        if bounds.part.as_ptr() == Arc::as_ptr(&self.part) && bounds.location == self.location {
            bounds.result.clone()
        } else {
            compute()
        }
    }

    /// The part's mesh at the run's chord, made the first time it is asked for.
    pub fn mesh(&self) -> Result<&Mesh, &ModelError> {
        self.mesh
            .get_or_init(|| self.mesh_at(run_chord(self)))
            .as_ref()
    }

    pub(crate) fn mesh_at(&self, chord: f64) -> Result<Mesh, ModelError> {
        placed_mesh(&self.part, self.location, chord)
    }

    /// The part's mesh at the run's chord with the grooves of the threads it records cut, as
    /// [`Part::with_threads_modelled`] cuts them.
    ///
    /// # Errors
    ///
    /// The errors of [`Part::with_threads_modelled`] and of meshing.
    pub fn mesh_with_threads_modelled(&self) -> Result<Mesh, ModelError> {
        placed_mesh(
            &self.part.with_threads_modelled()?,
            self.location,
            run_chord(self),
        )
    }
}

fn placed_mesh(part: &Part, location: Location, chord: f64) -> Result<Mesh, ModelError> {
    let mut mesh = part.mesh(chord, MESH_ANGLE)?;
    if location != Location::IDENTITY {
        mesh.points.iter_mut().for_each(|p| *p = location.point(*p));
        for issue in &mut mesh.issues {
            issue.position = issue.position.map(|p| location.point(p));
        }
    }
    Ok(mesh)
}

/// The part's size, mass properties and counts. A measurement that fails gives `null` and its
/// error in `errors`.
pub fn metrics(shown: &Shown) -> Value {
    let part = &shown.part;
    let mut errors = Vec::new();
    let mut keep = |r: Result<Value, golf::modelling_api::ModelError>| match r {
        Ok(v) => v,
        Err(e) => {
            errors.push(e.to_string());
            Value::Null
        }
    };
    let bounds = keep(shown.world_bounds().map(|b| {
        json!({
            "min": b.min.to_array(),
            "max": b.max.to_array(),
            "size": b.size().to_array(),
        })
    }));
    let volume = keep(part.volume().map(Value::from));
    let area = keep(part.area().map(Value::from));
    let centre = keep(
        part.centre()
            .map(|c| json!(shown.location.point(c).to_array())),
    );
    let converged = keep(part.converged().map(Value::from));
    json!({
        "volume": volume,
        "area": area,
        "centre": centre,
        "bounding_box": bounds,
        "converged": converged,
        "solids": part.num_solids(),
        "sheets": part.num_sheets(),
        "wireframes": part.num_wireframes(),
        "faces": part.faces().len(),
        "edges": part.edges().len(),
        "vertices": part.vertices().len(),
        "errors": errors,
    })
}

#[cfg(test)]
mod tests {
    use golf::modelling_api::Part;

    use super::*;
    use crate::run::Run;

    #[test]
    fn a_small_part_does_not_set_the_chord_of_the_parts_beside_it() {
        let mut run = Run::new();
        for (name, size) in [("large", [30., 40., 120.]), ("small", [1., 1., 1.])] {
            let part =
                Part::cuboid(size[0], size[1], size[2], None).expect("a box of positive sizes");
            run.show(
                &part,
                crate::ShowOptions {
                    name: Some(name.into()),
                    ..Default::default()
                },
            )
            .expect("each part is shown once");
        }
        // The large box's diagonal is 130 mm and holds the small one.
        assert_eq!(
            scene_chord(&run.shown).expect("shown parts have bounds"),
            130. * CHORD_FRACTION
        );
        assert_eq!(
            run_chord(&run.shown[1]),
            FINEST_CHORD.max(3f64.sqrt() * CHORD_FRACTION)
        );
    }
}
