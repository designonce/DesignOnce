/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The classes and functions golf's Python and JavaScript bindings offer, each described once
//! against golf's own API. `golf_bind_macro` writes from them `py` (feature `python`) and `js`
//! (feature `js`), which `golf_py` and `golf_js` export. See README.md.

// Built with neither feature, only for the stubs, the descriptions' imports and helpers go unused.
#![cfg_attr(
    not(any(feature = "python", feature = "js")),
    allow(unused_imports, dead_code)
)]

#[doc(hidden)]
pub mod __convert;
#[cfg(feature = "js")]
#[doc(hidden)]
pub mod __js;
#[cfg(any(feature = "python", feature = "js"))]
#[doc(hidden)]
pub mod __operations;
#[cfg(feature = "python")]
#[doc(hidden)]
pub mod __py;

mod api;
mod assembly_compare;
mod comparison;
mod edits;
mod features;
mod features_extra;
mod files;
mod inspection;
#[cfg(feature = "js")]
mod inspection_js;
mod part;
mod path;
mod placement;
mod possible_threads;
mod printed;
mod recording;
mod results;
mod session;
mod simulation;
mod sketch;
mod system;
mod threads;
mod topology;

pub use topology::Selector;

golf_bind_macro::module! {
    classes: [
        #[python_only]
        simulation::SimulationSettings,
        #[python_only]
        simulation::SimulationBody,
        #[python_only]
        simulation::SimulationJoint,
        #[python_only]
        simulation::SimulationMotor,
        #[python_only]
        simulation::SimulationInsertion,
        #[python_only]
        simulation::Simulation,
        #[python_only]
        simulation::MotionReport,
        #[python_only]
        simulation::AssemblyReport,
        #[python_only]
        simulation::MotionFrame,
        #[python_only]
        simulation::AssemblyFrame,
        #[python_only]
        simulation::PartPose,
        #[python_only]
        simulation::JointPosition,
        #[python_only]
        simulation::SimulationCollision,
        #[python_only]
        simulation::AssemblyObstruction,
        #[python_only]
        system::SystemModel,
        #[python_only]
        system::SystemRun,

        placement::Location,
        placement::Axis,
        placement::Plane,
        placement::Align,
        sketch::SketchCurve,
        sketch::Sketch,
        sketch::Extruded,
        sketch::Extrusion,
        edits::BooleanEdit,
        edits::Changes,
        edits::Continuation,
        edits::CookieCut,
        edits::Drilled,
        edits::ThreadEdit,
        edits::ThreadGroup,
        edits::EdgeTreatment,
        edits::EntitySet,
        edits::Made,
        edits::SheetsEdit,
        edits::SolidEdit,
        edits::Split,
        sketch::Chain,
        sketch::ChainOffset,
        sketch::Corners,
        sketch::OutlineSide,
        sketch::FrameMode,
        path::Path,
        path::PathLoop,
        path::PathSplineBuilder,
        path::EndCondition,
        part::Tolerance,
        path::Spacing,
        path::Knots,
        part::Part,
        part::Keep,
        part::Combine,
        part::FilletSide,
        part::FilletSection,
        part::FilletArc,
        threads::ThreadSpec,
        threads::ThreadEnd,
        threads::ThreadSide,
        threads::ThreadHand,
        threads::ThreadSeries,
        threads::CosmeticThread,
        threads::ThreadOutput,
        threads::ThreadKind,
        threads::ClearanceFit,
        possible_threads::PossibleThread,
        possible_threads::ThreadGuess,
        possible_threads::ThreadGuessStrength,
        possible_threads::ThreadReason,
        possible_threads::ThreadReasonKind,
        possible_threads::PartSource,
        possible_threads::FaceNote,
        possible_threads::FaceNoteKind,
        features::Features,
        features::Hole,
        features::HoleStep,
        features::ThinWall,
        topology::VolatileRecordKey,
        topology::SurfaceKind,
        topology::CurveKind,
        topology::Curvature,
        topology::Body,
        topology::Sheet,
        topology::Wireframe,
        topology::Face,
        topology::Edge,
        topology::Vertex,
        topology::Mark,
        topology::Filter,
        topology::SortBy,
        topology::FaceList,
        topology::EdgeList,
        topology::VertexList,
        inspection::MeasurementSelection,
        inspection::MeasurementSettings,
        inspection::MeasurementReport,
        inspection::MeasurementItem,
        inspection::MeasurementPair,
        inspection::Measurement,
        inspection::MeasurementWitness,
        inspection::MeasurementDiagnostic,
        inspection::MeasurementStatus,
        inspection::MeasurementField,
        inspection::MeasurementShapeKind,
        inspection::MeasurementDiagnosticKind,
        features_extra::Thread,
        features_extra::Pocket,
        features_extra::Fillet,
        features_extra::Chamfer,
        features_extra::Blend,
        features_extra::SharpCorner,
        features_extra::FeatureFaces,
        features_extra::FeatureSkipped,
        features_extra::FeatureDiagnostic,
        features_extra::FeatureStage,
        features_extra::FeatureStageFailure,
        features_extra::FeatureStatus,
        results::BoundingBox,
        results::CurveMoments,
        results::Distance,
        results::FaceMatch,
        results::FaceChange,
        results::Issue,
        results::Record,
        results::RecordSource,
        results::Mesh,
        results::Clash,
        results::ThreadFit,
        results::Diff,
        results::DiffRegion,
        results::DiffTotals,
        results::Pieces,
        results::Imprinted,
        results::Piece,
        results::SharedFaces,
        results::MaterializedRegion,
        results::RegionFace,
        results::MeshIssue,
        results::MeshIssueKind,
        results::IssueKind,
        comparison::EntityMatches,
        comparison::UnmatchedEntities,
        comparison::MatchIssue,
        #[js_only]
        results::StepImport,
        #[js_only]
        results::TransferImport,
        #[js_only]
        files::Group,
        session::Session,
        session::Run,
        #[python_only]
        session::Rendered,
        #[python_only]
        session::RenderedView,
        #[python_only]
        session::Renderer,
        session::Reply,
        session::Output,
    ],
    functions: [
        files::step_text,
        files::transfer_change,
        files::apply_transfer_change,
        files::import_stl,
        results::diff,
        sketch::trim_offsets,
    ],
    js_only: [inspection_js::measure, files::import_transfer, files::import_step, files::export_step, files::export_group, files::export_transfer],
    python_only: [
        assembly_compare::compare_assemblies_json,
        files::import_stl_file,
        recording::record_operations,
        recording::take_operations,
        recording::recorded_parts,
    ],
}

/// The start of `golf_py.pyi`, before the classes.
pub const PY_STUB_HEADER: &str = r#"# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Written by `buck2 run oss//bindings/golf_bind:stub`, from the descriptions in
# oss/bindings/golf_bind/src: edit those, not this file.

from collections.abc import Callable, Iterator, Mapping, Sequence
from typing import ClassVar, Literal, overload

def measure(selections: Sequence[MeasurementSelection | Face | Edge | Vertex], options: MeasurementOptions | None = None) -> MeasurementReport: ...

class MeasurementInput:
    def __init__(self, part: Part, location: Location | None = None, occurrence_ref: OccurrenceRef | None = None, bodies: Sequence[Body] | None = None, trusted_solid: bool = False) -> None: ...
    @property
    def part(self) -> Part: ...
    @property
    def location(self) -> Location: ...
    @property
    def occurrence_ref(self) -> OccurrenceRef | None: ...
    @property
    def bodies(self) -> list[Body] | None: ...
    @property
    def trusted_solid(self) -> bool: ...

class MeasurementOptions:
    def __init__(self, inputs: Sequence[MeasurementInput] = (), settings: MeasurementSettings | None = None, pairs: Sequence[tuple[int, int]] | None = None) -> None: ...
    @property
    def inputs(self) -> list[MeasurementInput]: ...
    @property
    def settings(self) -> MeasurementSettings: ...
    @property
    def pairs(self) -> list[tuple[int, int]] | None: ...

def import_transfer(data: bytes) -> TransferImport: ...

class TransferImport:
    @property
    def assembly(self) -> Assembly: ...
    def entity_rows(self, path: Sequence[int]) -> list[tuple[str, Face | Edge | Vertex | Body | Sheet | Wireframe | Mark | Sketch | Chain | CosmeticThread]]: ...
    def warnings(self) -> list[str]: ...
    def display(self) -> str | None: ...

def import_step(data: bytes, max_length: float | None = None, search_limit: int | None = None) -> StepImport: ...
def import_step_file(path: str, max_length: float | None = None, search_limit: int | None = None) -> StepImport: ...
def export_step(value: Part | Assembly | Sequence[Part], threads: ThreadOutput = ...) -> bytes: ...
def export_step_file(value: Part | Assembly | Sequence[Part], path: str, threads: ThreadOutput = ...) -> None: ...
def export_transfer(assembly: Assembly, chord: float = ..., angle: float = ..., preserve_ids: bool = ...) -> bytes: ...

def import_cad_file(path: str) -> StepImport: ...
def import_cadir(data: bytes) -> StepImport: ...
def import_cadir_file(path: str) -> StepImport: ...

class StepImport:
    @property
    def assembly(self) -> Assembly: ...
    def is_complete(self) -> bool:
        """Whether the reader kept the supplied geometry. For CADIR this covers only the JSON model."""
    def warnings(self) -> list[str]:
        """STEP warnings name their instance.
        If Parasolid conversion is incomplete, warnings give counts by reason.
        """
    def num_faces(self) -> int: ...
    def faces_skipped(self) -> int: ...
    def num_edges(self) -> int: ...
    def recognised(self) -> int: ...
    def surfaces_recognised(self) -> int: ...
    def tolerances_raised(self) -> int: ...
    def largest_gap(self) -> float: ...
    def tolerances_raised_to_faces(self) -> int: ...
    def largest_face_gap(self) -> float: ...
    def largest_recognised(self) -> float: ...
    def tolerances_capped(self) -> int: ...
    def largest_stated_tolerance(self) -> float: ...
    def edges_lowered(self) -> int: ...
    def slivers_collapsed(self) -> int: ...
    def widest_sliver(self) -> float: ...
    def slivers_kept(self) -> int: ...
    def evidence(self) -> ImportEvidence: ...

class FeatureReport:
    """Historical searches indexed by definition. Holds no parts."""
    def __init__(self) -> None: ...
    def add(self, features: Features) -> None: ...
    def for_part(self, part: Part) -> Features: ...
    def resolve(self, part: Part) -> Features: ...

class Assembly:
    name: str
    def __init__(self, name: str = "") -> None: ...
    @property
    def placements(self) -> tuple[Placement, ...]: ...
    def place(self, target: Part | Assembly, name: str | None = None, location: Location | None = None, colour: Sequence[float | None] | None = None, bodies: Sequence[Body] | None = None) -> Placement: ...
    def remove(self, index: int) -> Placement: ...
    def reorder(self, index: int, new_index: int) -> None: ...
    def fork(self) -> Assembly: ...
    def iter_unique_parts(self) -> Iterator[Part]: ...
    def iter_placed_parts(self) -> Iterator[PlacedPart]: ...
    def possible_threads(self) -> list[PlacedThreadReport]:
        """One report per placement in `iter_placed_parts` order. Use `report.occurrence_ref` to
        locate the part for `report.threads`. Only placed bodies contribute candidates or mating
        evidence. Face handles refer to the definition.
        """
    def resolve_occurrence(self, ref: OccurrenceRef) -> PlacedPart: ...
    def resolve_selection(self, selection: str | Mapping[str, object]) -> tuple[PlacedPart, Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread]:
        """The placement and entity a `golf.selection.v1` selection names in this assembly.
        Its `assembly_occurrence`, or else its `occurrence`, starts at this assembly. The placed
        part is the selection's definition, a later version or a load of it; the placement draws
        the entity. Use `part.face_by_id` for a part that is not placed.
        """
    @property
    def read_only(self) -> bool:
        """A saved input an analysis reads: `fork()` gives an editable copy."""
    def measure(self, selections: Sequence[MeasurementSelection | Face | Edge | Vertex], occurrences: Sequence[OccurrenceRef], settings: MeasurementSettings | None = None, pairs: Sequence[tuple[int, int]] | None = None) -> MeasurementReport: ...
    def compare_parts(self, after: Assembly, assignments: PartAssignments | None = None, *, automatic: bool = True, frame: Location | None = None, anchor: tuple[OccurrenceRef, OccurrenceRef] | None = None, anchor_local: Location | None = None, before_import: ImportEvidence | StepImport | object | None = None, after_import: ImportEvidence | StepImport | object | None = None, options: PartMatchOptions | None = None) -> PartMatches:
        """Matches this assembly's parts and placements, the earlier revision, with `after`'s."""

class Placement:
    target: Part | Assembly
    location: Location
    name: str | None
    @property
    def read_only(self) -> bool:
        """Places a saved input an analysis reads: fork the assembly that holds it to edit."""
    @property
    def colour(self) -> tuple[float, float, float, float | None] | None: ...
    @colour.setter
    def colour(self, value: Sequence[float | None] | None) -> None: ...
    bodies: list[Body] | None

class OccurrenceRef:
    """A portable assembly root and placement path."""
    def __init__(self, root: str, path: Sequence[str]) -> None: ...
    @property
    def root(self) -> str: ...
    @property
    def path(self) -> tuple[str, ...]: ...

class PlacedThreadReport:
    @property
    def occurrence_ref(self) -> OccurrenceRef: ...
    @property
    def threads(self) -> list[PossibleThread]: ...

class PlacedPart:
    @property
    def occurrence_ref(self) -> OccurrenceRef: ...
    @property
    def part(self) -> Part: ...
    @property
    def path(self) -> tuple[int, ...]: ...
    @property
    def location(self) -> Location: ...
    @property
    def bodies(self) -> list[Body] | None: ...
    def placed(self) -> Part: ...

class ImportEvidence:
    """What an import read and left out, passed to `compare_parts` beside an assembly."""
    def __init__(self, warnings: Sequence[str] = (), complete: bool = True, faces_skipped: int = 0, repairs: int = 0) -> None: ...
    @property
    def repairs(self) -> int: ...
    @property
    def warnings(self) -> list[str]: ...
    @property
    def complete(self) -> bool: ...
    @property
    def faces_skipped(self) -> int: ...

class PartMatchOptions:
    def __init__(self, *, position_tolerance: float | None = None, angle_tolerance: float | None = None, max_fits: int | None = None) -> None: ...
    @property
    def position_tolerance(self) -> float | None: ...
    @property
    def angle_tolerance(self) -> float | None: ...
    @property
    def max_fits(self) -> int | None: ...

class PartAssignments:
    """Relationships a script already knows, declared before `compare_parts` runs."""
    def __init__(self) -> None: ...
    def match_parts(self, before: Part, after: Part, *, before_bodies: Sequence[Body] | None = None, after_bodies: Sequence[Body] | None = None, local: Location | None = None) -> None: ...
    def split_parts(self, before: Part, after: Sequence[Part]) -> None: ...
    def merge_parts(self, before: Sequence[Part], after: Part) -> None: ...
    def added_part(self, part: Part) -> None: ...
    def removed_part(self, part: Part) -> None: ...
    def match_placements(self, before: OccurrenceRef, after: OccurrenceRef, *, local: Location | None = None) -> None: ...
    def split_placement(self, before: OccurrenceRef, after: Sequence[OccurrenceRef], *, transform: Location | None = None) -> None: ...
    def merge_placements(self, before: Sequence[OccurrenceRef], after: OccurrenceRef, *, transform: Location | None = None) -> None: ...
    def added_placement(self, reference: OccurrenceRef) -> None: ...
    def removed_placement(self, reference: OccurrenceRef) -> None: ...
    def parts(self) -> list[Part]: ...
    def __len__(self) -> int: ...

class PartMatches:
    """Which parts and placements of two assemblies correspond. Holds no part or geometry."""
    @property
    def automatic(self) -> bool: ...
    @property
    def complete(self) -> bool: ...
    @property
    def issues(self) -> list[str]: ...
    @property
    def before_import(self) -> ImportEvidence | None: ...
    @property
    def after_import(self) -> ImportEvidence | None: ...
    @property
    def frame(self) -> ComparisonFrame: ...
    @property
    def work(self) -> dict[str, int]: ...
    def parts(self) -> list[PartMatch]: ...
    def placements(self) -> list[PlacementMatch]: ...
    def placement(self, row: int) -> PlacementMatch: ...
    def hypotheses(self) -> list[GroupHypothesis]: ...
    def unmatched(self) -> list[Unmatched]: ...
    def validate(self, before: Assembly, after: Assembly) -> None:
        """Raises `RefreshRequiredError` where either assembly no longer holds what was compared."""
    def report(self, before: Assembly, after: Assembly, details: Sequence[PlacementMatch] | Literal["changed"] = (), *, inputs: tuple[str, str] = ("before", "after"), chord: float | None = None, angle: float = 15.0, method: str | None = None) -> object:
        """Returns a comparison report. "changed" includes changed fitted one-to-one placements."""

class ComparisonFrame:
    @property
    def transform(self) -> Location:
        """From after-world to before-world coordinates."""
    @property
    def source(self) -> str: ...
    @property
    def anchor(self) -> tuple[OccurrenceRef, OccurrenceRef] | None: ...

class PartMatch:
    @property
    def row(self) -> int: ...
    @property
    def before(self) -> tuple[OccurrenceRef, ...]:
        """The before placements this match covers."""
    @property
    def after(self) -> tuple[OccurrenceRef, ...]:
        """The after placements this match covers."""
    @property
    def shape(self) -> str: ...
    @property
    def status(self) -> str: ...
    @property
    def geometry(self) -> str: ...
    @property
    def local(self) -> Location | None:
        """From the after part's coordinates to the before part's."""
    @property
    def underconstrained(self) -> bool: ...
    @property
    def confirmed(self) -> bool: ...
    @property
    def reasons(self) -> list[str]: ...

class PlacementMatch:
    @property
    def row(self) -> int: ...
    @property
    def before(self) -> tuple[OccurrenceRef, ...]: ...
    @property
    def after(self) -> tuple[OccurrenceRef, ...]: ...
    @property
    def part(self) -> PartMatch | None: ...
    @property
    def statuses(self) -> frozenset[str]: ...
    @property
    def local(self) -> Location | None: ...
    @property
    def movement(self) -> Location | None: ...
    @property
    def translation(self) -> float | None: ...
    @property
    def angle(self) -> float | None: ...
    @property
    def orientation_uncertain(self) -> bool: ...
    @property
    def assigned(self) -> bool: ...
    @property
    def confirmed(self) -> bool: ...
    @property
    def group_transform(self) -> Location | None: ...
    def member_fits(self) -> list[tuple[OccurrenceRef, OccurrenceRef, Location]]: ...
    def compare_entities(self, before: Assembly, after: Assembly, *, tolerance: float | None = None) -> list[tuple[OccurrenceRef, OccurrenceRef, EntityMatches]]: ...
    def diff(self, before: Assembly, after: Assembly, *, chord: float | None = None, angle: float = 15.0, method: str | None = None) -> MaterialDiff: ...

class GroupHypothesis:
    @property
    def row(self) -> int: ...
    @property
    def before(self) -> tuple[OccurrenceRef, ...]:
        """The before placements that support the hypothesis."""
    @property
    def after(self) -> tuple[OccurrenceRef, ...]:
        """The after placements that support the hypothesis."""
    @property
    def kind(self) -> str: ...
    @property
    def reasons(self) -> list[str]: ...

class Unmatched:
    @property
    def row(self) -> int: ...
    @property
    def side(self) -> str: ...
    @property
    def occurrences(self) -> tuple[OccurrenceRef, ...]: ...
    @property
    def kind(self) -> str: ...
    @property
    def reason(self) -> str: ...

class SourceFace:
    """A face of a compared member's part that a face of a `MaterialDiff` lies on."""
    @property
    def side(self) -> str: ...
    @property
    def occurrence_ref(self) -> OccurrenceRef:
        """Resolve on the assembly named by side to get the part that owns face."""
    @property
    def member(self) -> int:
        """The member's index on its side."""
    @property
    def face(self) -> Face:
        """The face of the member's own part, as it was when compared."""

class MaterialFace:
    @property
    def face(self) -> Face:
        """The face of `MaterialDiff.part`."""
    @property
    def sources(self) -> list[SourceFace]:
        """The members' faces it lies on, before members first; empty where none is known."""

class MaterialRegion:
    @property
    def role(self) -> str: ...
    @property
    def index(self) -> int: ...
    @property
    def body(self) -> Body | None:
        """The region's body in `MaterialDiff.part`, or `None` where it could not be made."""
    @property
    def faces(self) -> list[MaterialFace]: ...
    @property
    def unattributed(self) -> int: ...
    @property
    def unattributed_reasons(self) -> list[str]:
        """Why some faces' sources could not be found; those faces keep no sources."""
    @property
    def error(self) -> str | None: ...

class MaterialDiff:
    """Where the placed solids of two groups of members differ, each side's solids united, in the
    frame of the members' poses. Volumes in mm³, lengths in mm."""
    @property
    def part(self) -> Part: ...
    @property
    def removed(self) -> list[Body]: ...
    @property
    def added(self) -> list[Body]: ...
    @property
    def common(self) -> list[Body]: ...
    @property
    def regions(self) -> list[MaterialRegion]: ...
    def totals(self) -> DiffTotals: ...
    @property
    def volumes(self) -> tuple[float, float]: ...
    @property
    def overlap(self) -> tuple[float, float]: ...
    @property
    def balance(self) -> tuple[float, float]: ...
    @property
    def method(self) -> str: ...
    @property
    def fallback(self) -> str | None: ...
    @property
    def chord(self) -> float: ...
    @property
    def deviation(self) -> float | None: ...
    @property
    def ignored(self) -> int: ...
    @property
    def unmaterialised(self) -> int: ...
    def summary(self) -> str: ...

class GolfError(Exception):
    kind: str
    operation: str
    entities: list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None]
    debug_record_keys: list[VolatileRecordKey]
    operand_indices: list[int | None]

class InvalidArgumentError(GolfError, ValueError): ...
class UnsupportedError(GolfError, NotImplementedError): ...
class FailedError(GolfError, RuntimeError): ...
class WrongPartError(GolfError, ValueError): ...
class NotFoundError(GolfError, LookupError): ...
class AmbiguousError(GolfError, LookupError): ...
class StaleFeatureWarning(UserWarning): ...
class IncompleteFeatureWarning(UserWarning): ...
class FeatureUnavailableError(GolfError, RuntimeError): ...
class UntrackedError(GolfError, LookupError): ...
class WrongBaseError(GolfError, ValueError): ...
class RefreshRequiredError(GolfError, ValueError): ...
class IoError(GolfError, OSError): ...
class AlignmentError(GolfError, RuntimeError): ...
class IncompleteMatchError(GolfError, LookupError): ...
class OpenedError(FailedError):
    part: Part
    sheets: list[Sheet]

"#;
