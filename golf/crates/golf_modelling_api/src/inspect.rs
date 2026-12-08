/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
pub use golf_inspect::Diagnostic as InspectionDiagnostic;
pub use golf_inspect::DiagnosticKind as InspectionDiagnosticKind;
pub use golf_inspect::Field as InspectionField;
use golf_inspect::FreeCurve;
pub use golf_inspect::Item as InspectionItem;
pub use golf_inspect::Measurement as InspectionMeasurement;
use golf_inspect::Occurrence;
pub use golf_inspect::Options as InspectionOptions;
pub use golf_inspect::Pair as InspectionPair;
pub use golf_inspect::Report as InspectionReport;
use golf_inspect::Selection;
pub use golf_inspect::ShapeKind as InspectionShapeKind;
pub use golf_inspect::Status as InspectionStatus;
use golf_inspect::Target;
pub use golf_inspect::Witness as InspectionWitness;

use crate::Axis;
use crate::EntityId;
use crate::EntityKind;
use crate::Location;
use crate::ModelError;
use crate::Part;
use crate::Path;
use crate::Plane;
use crate::Point2;
use crate::Point3;
use crate::Result;

#[derive(Clone)]
struct PlacedPart {
    part: std::sync::Arc<Part>,
    placement: Location,
    trusted: bool,
}

/// A set of placed parts and selections of them to measure: each selection's properties, and the
/// relations between pairs of selections.
///
/// Add parts with [`add_part`](Self::add_part), select what to measure with the methods that return
/// a selection index, then [`run`](Self::run).
#[derive(Clone, Default)]
pub struct Inspection {
    parts: Vec<PlacedPart>,
    selections: Vec<Selection>,
    /// How values are rounded, which tolerances relations use, the search limits, and which pairs
    /// of selections to relate.
    pub options: InspectionOptions,
}

impl Inspection {
    /// An inspection with no parts, no selections and the default options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a read-only copy of `part` at `placement`, and returns its occurrence index.
    pub fn add_part(&mut self, part: &Part, placement: Location) -> usize {
        let id = self.parts.len();
        self.parts.push(PlacedPart {
            part: std::sync::Arc::new(part.snapshot()),
            placement,
            trusted: false,
        });
        id
    }

    /// Tells the inspection that the part at `occurrence` is closed, faces out and is correctly
    /// nested, so that its volume and centre are reported as checked values rather than as a signed
    /// boundary integral.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where there is no such occurrence.
    pub fn trust_solid(&mut self, occurrence: usize) -> Result<()> {
        self.parts
            .get_mut(occurrence)
            .ok_or_else(|| ModelError::invalid("inspect", "unknown occurrence"))?
            .trusted = true;
        Ok(())
    }

    fn push(&mut self, occurrence: Option<usize>, target: Target) -> usize {
        let id = self.selections.len();
        self.selections.push(Selection {
            id,
            occurrence,
            target,
        });
        id
    }

    fn select(&mut self, occurrence: usize, target: Target) -> Result<usize> {
        let part = self
            .parts
            .get(occurrence)
            .ok_or_else(|| ModelError::invalid("inspect", "unknown occurrence"))?
            .part
            .part();
        if let Some(entity) = target.entity() {
            entity
                .validate(part)
                .map_err(|e| crate::topology::failed("inspect", e))?;
        }
        Ok(self.push(Some(occurrence), target))
    }

    /// Selects the whole part at `occurrence`, and returns the selection index.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where there is no such occurrence.
    pub fn part(&mut self, occurrence: usize) -> Result<usize> {
        self.select(occurrence, Target::Part)
    }

    /// Selects a face, edge or vertex of the part at `occurrence`, and returns the selection index.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where there is no such occurrence,
    ///   or `entity` is not a face, edge or vertex id.
    /// - [`Failed`](crate::ErrorKind::Failed) where the part has no such entity.
    pub fn entity(&mut self, occurrence: usize, entity: EntityId) -> Result<usize> {
        let target = match entity.kind {
            EntityKind::Face => entity
                .key(EntityKind::Face)
                .map(Target::Face)
                .ok_or("invalid face key"),
            EntityKind::Edge => entity
                .key(EntityKind::Edge)
                .map(Target::Edge)
                .ok_or("invalid edge key"),
            EntityKind::Vertex => entity
                .key(EntityKind::Vertex)
                .map(Target::Vertex)
                .ok_or("invalid vertex key"),
            _ => Err("select a vertex, edge or face"),
        }
        .map_err(|message| ModelError::invalid("inspect", message))?;
        self.select(occurrence, target)
    }

    /// Selects the point of an edge of the part at `occurrence` at curve parameter `u`, and returns
    /// the selection index. `u` is the curve's own parameter, not a share of the edge.
    ///
    /// # Errors
    ///
    /// The errors of [`entity`](Self::entity).
    pub fn edge_point(&mut self, occurrence: usize, entity: EntityId, u: f64) -> Result<usize> {
        let edge = entity
            .key(EntityKind::Edge)
            .ok_or_else(|| ModelError::invalid("inspect", "edge point needs an edge"))?;
        self.select(occurrence, Target::EdgePoint { edge, u: Umm(u) })
    }

    /// Selects the point of a face of the part at `occurrence` at surface parameters `uv`, and
    /// returns the selection index.
    ///
    /// # Errors
    ///
    /// The errors of [`entity`](Self::entity).
    pub fn face_point(&mut self, occurrence: usize, entity: EntityId, uv: Point2) -> Result<usize> {
        let face = entity
            .key(EntityKind::Face)
            .ok_or_else(|| ModelError::invalid("inspect", "face point needs a face"))?;
        self.select(occurrence, Target::FacePoint { face, uv: UVmm(uv) })
    }

    /// Selects a point, in the frame of the part at `occurrence` or else the report's, and returns
    /// the selection index.
    pub fn point(&mut self, point: Point3, occurrence: Option<usize>) -> usize {
        self.push(occurrence, Target::Point(point))
    }
    /// Selects an axis, in the frame of the part at `occurrence` or else the report's, and returns
    /// the selection index.
    pub fn axis(&mut self, axis: &Axis, occurrence: Option<usize>) -> usize {
        self.push(occurrence, Target::Axis(*axis))
    }
    /// Selects the path's curves as one selection, in the frame of the part at `occurrence` or else
    /// the report's, and returns the selection index.
    ///
    /// # Errors
    ///
    /// A [`ModelError::geometry`] error where a curve of the path cannot be made.
    pub fn path(&mut self, path: &Path, occurrence: Option<usize>) -> Result<usize> {
        let pieces = path.space_curves().map_err(|e| e.during("inspect"))?;
        Ok(self.push(
            occurrence,
            Target::Curve(FreeCurve {
                pieces: pieces.into(),
            }),
        ))
    }

    /// Selects a plane, in the frame of the part at `occurrence` or else the report's, and returns
    /// the selection index.
    pub fn plane(&mut self, plane: &Plane, occurrence: Option<usize>) -> usize {
        self.push(
            occurrence,
            Target::Plane {
                origin: plane.origin(),
                normal: plane.z_dir(),
            },
        )
    }

    /// The report: each selection's properties, their totals, and the relations of each pair the
    /// options name, or of the two selections where there are two and the options name none.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the options are not valid, a
    /// pair names an unknown selection, or a placement is not a finite rigid motion.
    pub fn run(&self) -> Result<InspectionReport> {
        let occurrences = self
            .parts
            .iter()
            .enumerate()
            .map(|(id, b)| Occurrence {
                id,
                part: b.part.part(),
                placement: *b.placement.pose().raw(),
                trusted_solid: b.trusted,
            })
            .collect::<Vec<_>>();
        golf_inspect::inspect(&occurrences, &self.selections, &self.options)
            .map_err(|e| ModelError::invalid("inspect", e.to_string()))
    }
}
