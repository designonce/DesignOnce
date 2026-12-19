# Copyright (C) 2026 Admix Pty. Ltd.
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

class SimulationSettings:
    def __init__(self, timestep_seconds: float = ..., gravity_mm_s2: Sequence[float] = (0.0, 0.0, 0.0)) -> None: ...
    def with_meshing(self, chord_mm: float, angle_degrees: float) -> SimulationSettings: ...
    def with_contact_error(self, contact_error_mm: float) -> SimulationSettings: ...

class SimulationBody:
    @staticmethod
    def fixed() -> SimulationBody: ...
    @staticmethod
    def dynamic(mass_kg: float) -> SimulationBody: ...

class SimulationJoint:
    @staticmethod
    def revolute(axis: Axis, minimum_degrees: float, maximum_degrees: float) -> SimulationJoint: ...
    @staticmethod
    def prismatic(axis: Axis, minimum_mm: float, maximum_mm: float) -> SimulationJoint: ...

class SimulationMotor:
    def __init__(self, max_effort: float, response_hz: float = 5., damping_ratio: float = 1.) -> None: ...

class SimulationInsertion:
    def __init__(self, part: str, displacement_mm: Sequence[float], clearance_mm: float = 0.) -> None: ...

class Simulation:
    def __init__(self, settings: SimulationSettings | None = None) -> None: ...
    def add_part(self, name: str, part: Part, body: SimulationBody, location: Location | None = None, collision_shape: str = ...) -> None: ...
    def part(self, name: str) -> Part: ...
    def add_joint(self, name: str, parent: str, child: str, joint: SimulationJoint) -> None: ...
    def drive_joint(self, name: str, target: float, motor: SimulationMotor) -> None: ...
    def allow_contact(self, first: str, second: str) -> None: ...
    def frame(self) -> MotionFrame: ...
    def run_for(self, seconds: float) -> MotionReport: ...
    def check_assembly(self, steps: SimulationInsertion | Sequence[SimulationInsertion]) -> AssemblyReport: ...
    def motion_recording(self, report: MotionReport) -> str:
        """JSON for CinemaJS loadSimulation, including the CAD geometry and recorded motion."""
    def assembly_recording(self, report: AssemblyReport, seconds_per_step: float = 1.) -> str: ...

class MotionReport:
    def append(self, next: MotionReport) -> None:
        """Appends a consecutive segment without duplicate boundary samples."""
    def frames(self) -> list[MotionFrame]: ...
    def collisions(self) -> list[SimulationCollision]: ...
    def check_no_collisions(self) -> None: ...
    def check_joint_position(self, name: str, target: float, tolerance: float) -> None: ...

class AssemblyReport:
    def completed_steps(self) -> int: ...
    def obstruction(self) -> AssemblyObstruction | None: ...
    def frames(self) -> list[AssemblyFrame]: ...
    def check_clear(self) -> None: ...

class MotionFrame:
    def time_seconds(self) -> float: ...
    def parts(self) -> list[PartPose]: ...
    def joints(self) -> list[JointPosition]: ...

class AssemblyFrame:
    def step(self) -> int: ...
    def path_fraction(self) -> float: ...
    def parts(self) -> list[PartPose]: ...

class PartPose:
    def name(self) -> str: ...
    def location(self) -> Location: ...

class JointPosition:
    def name(self) -> str: ...
    def position(self) -> float: ...
    def target(self) -> float | None: ...
    def max_effort(self) -> float | None: ...
    def response_hz(self) -> float | None: ...
    def damping_ratio(self) -> float | None: ...
    def motor_effort(self) -> float | None: ...
    def anchor_mm(self) -> tuple[float, float, float]: ...
    def axis(self) -> tuple[float, float, float]: ...
    def kind(self) -> str: ...

class SimulationCollision:
    def time_seconds(self) -> float: ...
    def first(self) -> str: ...
    def second(self) -> str: ...

class AssemblyObstruction:
    def step(self) -> int: ...
    def part(self) -> str: ...
    def obstacle(self) -> str: ...
    def path_fraction(self) -> float: ...

class SystemModel:
    @staticmethod
    def compile(spec_json: str) -> SystemModel:
        """Checks a `golf_simulation::system` model spec, given as JSON, and compiles it."""
    def metadata_json(self) -> str:
        """The hierarchy, variables, units, parameters, connections, owners and digests, as JSON."""
    def model_digest(self) -> str:
        """The digest of the spec without its parameter values."""
    def parameter_digest(self) -> str:
        """The digest of the spec's parameter values."""

class SystemRun:
    """A run of a compiled system model. A call runs to its end without releasing the interpreter,
    so a host that must stay responsive advances in bounded chunks.
    """
    def __init__(self, model: SystemModel) -> None: ...
    def advance(self, seconds: float) -> str:
        """Advances by `seconds` of simulated time; returns the progress as JSON."""
    def advance_steps(self, steps: int) -> str:
        """Takes `steps` steps of the timestep grid; returns the progress as JSON."""
    def step(self) -> str:
        """Takes one step."""
    def time(self) -> float:
        """Seconds."""
    def steps(self) -> int: ...
    def value(self, id: str) -> float:
        """The variable's value in its declared unit."""
    def values(self, ids: Sequence[str]) -> list[float]:
        """The variables' values in their declared units."""
    def set_input(self, id: str, value: float) -> None:
        """Sets an input, in its declared unit; it holds until set again."""
    def set_parameter(self, id: str, value: float) -> str:
        """Sets a parameter, in its declared unit. Returns `"live"`, or `"reinitialized"` when its
        change class reset the run.
        """
    def reset(self) -> None:
        """Returns to time 0, keeping the current parameter and input values."""
    def checkpoint(self) -> str:
        """The run's state as JSON; `restore` continues from it bit for bit."""
    def restore(self, checkpoint: str) -> None:
        """Continues from a checkpoint of a run of the same model."""
    def parameter_digest(self) -> str: ...
    def monitors_json(self) -> str: ...
    def recording_json(self) -> str: ...
    def export_json(self, spec_json: str) -> str:
        """The system recording file of the run so far, as JSON. `spec_json` gives its `parts`,
        `bodies`, `views`, `precision` and `compact`; each variable they read must be recorded.
        """
    def events_json(self) -> str: ...
    def energy_json(self) -> str: ...
    def diagnostics_json(self) -> str: ...
    def status_json(self) -> str:
        """`{"state": "running"}`, or `"stopped"` or `"failed"` with the time and reason."""
    def operating_point(self, spec_json: str) -> str:
        """Solves for an operating point without changing the run; returns it as JSON."""
    def apply_operating_point(self, point_json: str, initial: bool = False) -> None:
        """Puts an operating point returned by `operating_point` into the run; with `initial`,
        `reset` puts it in again.
        """

class Location:
    """A rotation then a translation, which moves locations, parts, sketches, planes and axes."""
    IDENTITY: ClassVar[Location]
    @staticmethod
    def translation(x: float, y: float, z: float) -> Location: ...
    @staticmethod
    def rotation(x: float, y: float, z: float) -> Location:
        """Turns by `x` degrees about the x axis, then `y` about the turned y axis, then `z` about the
        turned z axis.
        """
    @staticmethod
    def about(axis: Axis, angle: float) -> Location:
        """Turns about the axis by the angle in degrees."""
    @staticmethod
    def grid(x_spacing: float, y_spacing: float, x_count: int, y_count: int) -> list[Location]:
        """Locations on a grid in the xy plane, centred on the origin, running along y for each x in
        turn.
        """
    @staticmethod
    def polar(radius: float, count: int, start_angle: float = 0., angular_range: float = 360., rotate: bool = True) -> list[Location]:
        """Locations on a circle about z, from `start_angle` over `angular_range` degrees, each
        turned to face out from the centre where `rotate`.
        """
    def position(self) -> tuple[float, float, float]: ...
    def matrix(self) -> list[list[float]]:
        """The rotation's matrix, by rows; in JavaScript one flat array of nine."""
    def inverse(self) -> Location: ...
    def point(self, p: Sequence[float]) -> tuple[float, float, float]: ...
    def vector(self, v: Sequence[float]) -> tuple[float, float, float]: ...
    def mul(self, other: Location) -> Location:
        """Moves by `other`, then by this."""
    def __mul__(self, other: Location) -> Location: ...
    def __repr__(self) -> str: ...

class Axis:
    """A line through a point along a direction."""
    X: ClassVar[Axis]
    Y: ClassVar[Axis]
    Z: ClassVar[Axis]
    def __init__(self, origin: Sequence[float], direction: Sequence[float]) -> None: ...
    def origin(self) -> tuple[float, float, float]: ...
    def direction(self) -> tuple[float, float, float]: ...
    def moved(self, location: Location) -> Axis: ...
    def position_of(self, p: Sequence[float]) -> float:
        """How far the point is along the axis from its origin."""
    def closest_point(self, p: Sequence[float]) -> tuple[float, float, float]:
        """The point of the axis nearest the point: the same for any origin along the axis."""
    def angle_to(self, other: Axis) -> float:
        """The angle between the two axes' lines in degrees, from 0 (parallel either way) to 90."""
    def __repr__(self) -> str: ...

class Plane:
    """A plane: an origin, and x and z directions, z its normal."""
    XY: ClassVar[Plane]
    YZ: ClassVar[Plane]
    ZX: ClassVar[Plane]
    XZ: ClassVar[Plane]
    YX: ClassVar[Plane]
    ZY: ClassVar[Plane]
    FRONT: ClassVar[Plane]
    BACK: ClassVar[Plane]
    LEFT: ClassVar[Plane]
    RIGHT: ClassVar[Plane]
    TOP: ClassVar[Plane]
    BOTTOM: ClassVar[Plane]
    def __init__(self, origin: Sequence[float] = (0.0, 0.0, 0.0), x_dir: Sequence[float] = (1.0, 0.0, 0.0), z_dir: Sequence[float] = (0.0, 0.0, 1.0)) -> None: ...
    @staticmethod
    def from_location(location: Location) -> Plane: ...
    def origin(self) -> tuple[float, float, float]: ...
    def x_dir(self) -> tuple[float, float, float]: ...
    def y_dir(self) -> tuple[float, float, float]: ...
    def z_dir(self) -> tuple[float, float, float]: ...
    def location(self) -> Location: ...
    def moved(self, location: Location) -> Plane: ...
    def moved_local(self, location: Location) -> Plane:
        """Moved by the location given in the plane's own coordinates."""
    def offset(self, distance: float) -> Plane:
        """Moved along its normal by the distance."""
    def to_world(self, p: Sequence[float]) -> tuple[float, float, float]: ...
    def to_local(self, p: Sequence[float]) -> tuple[float, float, float]: ...
    def __repr__(self) -> str: ...

class Align:
    """Where a box is placed against a point along one axis."""
    Min: ClassVar[Align]
    Centre: ClassVar[Align]
    Max: ClassVar[Align]

class SketchCurve:
    """A line, arc, circle or spline in a sketch's plane."""
    @staticmethod
    def line(start: Sequence[float], end: Sequence[float]) -> SketchCurve: ...
    @staticmethod
    def arc(centre: Sequence[float], start: Sequence[float], angle: float) -> SketchCurve:
        """The arc about `centre` from `start`, turning anticlockwise by `angle` degrees, clockwise
        where negative.
        """
    @staticmethod
    def arc_between(start: Sequence[float], end: Sequence[float], centre: Sequence[float], clockwise: bool) -> SketchCurve:
        """The arc from `start` to `end` about `centre`. Give distinct points with equal radii."""
    @staticmethod
    def arc_through(a: Sequence[float], b: Sequence[float], c: Sequence[float]) -> SketchCurve:
        """The arc from `a` through `b` to `c`."""
    @staticmethod
    def circle(centre: Sequence[float], radius: float) -> SketchCurve: ...
    @staticmethod
    def spline(points: Sequence[Sequence[float]], tangents: Sequence[Sequence[float]] | None = None) -> SketchCurve:
        """The spline through the points in order, leaving the first and reaching the last along the
        two tangents where given.
        """
    def __repr__(self) -> str: ...

class Sketch:
    """Closed regions in a plane, bounded by curves, kept by a part as construction geometry: a handle
    that names the sketch in its part. Its edits change it in place and keep its id, so every handle
    to it sees them; `copy` makes another with an id of its own. Two sketches are equal when they
    are the same entity of the same part.
    """
    @staticmethod
    def text(part: Part, text: str, font: str, height: float) -> Sketch:
        """One line of left-to-right Latin text on XY. Give a font family or a font file path
        and the capital height in millimetres. The baseline starts at the origin.
        """
    @staticmethod
    def from_curves(part: Part, curves: SketchCurve | Sequence[SketchCurve]) -> Sketch:
        """The regions the curves bound, added to `part`."""
    @staticmethod
    def polygon(part: Part, corners: Sequence[Sequence[float]]) -> Sketch: ...
    @staticmethod
    def rectangle(part: Part, width: float, height: float) -> Sketch:
        """A rectangle centred on the origin."""
    @staticmethod
    def rounded_rectangle(part: Part, width: float, height: float, radius: float) -> Sketch: ...
    @staticmethod
    def circle(part: Part, radius: float) -> Sketch: ...
    @staticmethod
    def regular_polygon(part: Part, radius: float, sides: int) -> Sketch:
        """The polygon of `sides` sides with its corners `radius` from the origin."""
    @staticmethod
    def slot(part: Part, centre_distance: float, width: float) -> Sketch:
        """A slot whose end centres are `centre_distance` apart."""
    @staticmethod
    def slot_overall(part: Part, length: float, width: float) -> Sketch:
        """A slot `length` long overall."""
    @staticmethod
    def trapezoid(part: Part, width: float, height: float, left_angle: float, right_angle: float) -> Sketch: ...
    def debug_record_key(self) -> VolatileRecordKey:
        """Its id, such as `Sketch(1v1)`."""
    def stable_id(self) -> str:
        """Its identity in its part's history, such as `Sketch#1@` and the history's key: edits that
        continue it keep it.
        """
    def resolve(self, part: Part) -> list[Sketch]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed.
        """
    def plane(self, part: Part) -> Plane: ...
    def curves(self, part: Part) -> list[SketchCurve]: ...
    def bounds(self, part: Part) -> tuple[tuple[float, float], tuple[float, float]]:
        """The box round the curves in the plane's coordinates: its lowest and highest corners."""
    def area(self, part: Part) -> float: ...
    def copy(self, part: Part) -> Sketch:
        """A copy in `part`, with an id of its own."""
    def copy_to(self, part: Part, to: Part) -> Sketch:
        """A copy of the sketch of `part` in `to`, with an id of its own."""
    def align(self, part: Part, x: Align | None = None, y: Align | None = None) -> Sketch:
        """Moves it so that its bounds are placed against the plane's origin as asked, along x and y."""
    def translate(self, part: Part, x: float, y: float) -> Sketch: ...
    def rotate(self, part: Part, angle: float) -> Sketch:
        """Turns it about the plane's origin by `angle` degrees."""
    def move_by(self, part: Part, location: Location) -> Sketch: ...
    def place_on(self, part: Part, plane: Plane) -> Sketch:
        """Puts the same regions on another plane."""
    def place_at(self, part: Part, locations: Location | Sequence[Location]) -> Sketch:
        """Replaces it with a copy at each location, in the plane's coordinates, fused."""
    def fillet_corners(self, part: Part, radius: float) -> Sketch:
        """Rounds each corner of its loops, where the curves either side meet at an angle, by an arc
        of `radius` touching both.
        """
    def offset(self, part: Part, distance: float) -> Sketch:
        """Grows it by `distance`, with arcs at its corners, or shrinks it where `distance` is
        negative.
        """
    def offset_with(self, part: Part, distance: float, corners: Corners) -> Sketch:
        """Grows it by `distance`, or shrinks it where negative, with the corners it moves away from
        filled by `corners`: `Corners.Extend` runs a line on along each moved side to where the two
        meet.
        """
    def outline(self, part: Part, width: float, side: OutlineSide, corners: Corners) -> Sketch:
        """Replaces it with the band `width` wide along its outlines and holes, on the side asked for,
        its edge moved as `offset_with` moves it. Where the sketch shrunk by `width` leaves nothing,
        the band inside is the whole sketch.
        """
    def split(self, part: Part, through: Sequence[float], direction: Sequence[float], keep: Keep) -> Sketch:
        """Keeps the part on one side of the line through `through` along `direction`: its left for
        `Keep.Above`, its right for `Keep.Below`.
        """
    def fuse(self, part: Part, tool: Sketch) -> Sketch:
        """Adds the regions of `tool`, a sketch of `part`, which stays."""
    def cut(self, part: Part, tool: Sketch) -> Sketch:
        """Removes the regions of `tool`, a sketch of `part`, which stays."""
    def intersect(self, part: Part, tool: Sketch) -> Sketch:
        """Keeps only what is also in `tool`, a sketch of `part`, which stays."""
    def fuse_all(self, part: Part, tools: Sketch | Sequence[Sketch]) -> Sketch:
        """Adds the regions of each of `tools`, sketches of `part`, which stay."""
    def cut_all(self, part: Part, tools: Sketch | Sequence[Sketch]) -> Sketch:
        """Removes the regions of each of `tools`, sketches of `part`, which stay."""
    def extrude(self, part: Part, distance: float) -> Extrusion:
        """Adds to `part` the solid each region sweeps carried `distance` along the plane's normal, or
        against it where negative, each a body. Returns each body with its faces on the sketch's
        plane, at the far end, and swept by its curves. The sketch stays.
        """
    def extrude_add(self, part: Part, target: Body, distance: float) -> Extrusion:
        """Fuses the solid `extrude` would make to `target`, a body of `part`, in one edit. A region
        that would not touch `target` raises `InvalidArgumentError` naming it, and the part is
        unchanged. Returns the bodies made with their faces from the extrusion.
        """
    def extrude_cut(self, part: Part, target: Body, distance: float) -> Extrusion:
        """Cuts the solid `extrude` would make from `target`, a body of `part`, in one edit. A region
        that would remove nothing raises `InvalidArgumentError` naming it, and the part is
        unchanged. Returns the bodies left with their faces from the extrusion: a blind pocket's
        floor is among the end faces; a cut through has none.
        """
    def extrude_open(self, part: Part, distance: float) -> Made:
        """Adds to `part` the sides of `extrude` without its caps, as sheets: one for each loop of
        each region.
        """
    def face(self, part: Part) -> Made:
        """Adds to `part` a sheet for each region: the face of the plane it bounds, with its holes."""
    def extrude_both_ways(self, part: Part, distance: float) -> Made:
        """Adds to `part` the solids of the regions carried `distance` each way along the plane's
        normal.
        """
    def extrude_along(self, part: Part, direction: Sequence[float], distance: float) -> Made: ...
    def extrude_tapered(self, part: Part, distance: float, angle: float) -> Made:
        """Adds to `part` the solids of `extrude` with their sides turned in by `angle` degrees about
        the sketch's plane, out where negative; holes widen where the outside narrows.
        """
    def extrude_tapered_rounded(self, part: Part, distance: float, angle: float) -> Made:
        """As `extrude_tapered`, with each corner the sides move apart at filled by a cone about the
        sketch's normal with its apex at the corner, so each section is the sketch grown or shrunk
        with round corners.
        """
    def revolve(self, part: Part, axis: Axis, angle: float = 360.) -> Made:
        """Adds to `part` the solids of the regions turned about the axis by `angle` degrees."""
    def revolve_open(self, part: Part, axis: Axis, angle: float = 360.) -> Made:
        """Adds to `part` the faces of `revolve` other than the regions at the start and end of the
        turn, as sheets. All the way round, a region's sheets are closed.
        """
    def revolve_about(self, part: Part, axis: Axis, start: Sequence[float], angle: float = 360.) -> Made:
        """Adds to `part` the solids of the regions turned by `angle` degrees about an axis anywhere,
        as drawn on the XY plane with x out from the axis towards `start` and y along the axis.
        """
    def sweep_helical(self, part: Part, axis: Axis, pitch: float, height: float) -> Made:
        """Adds to `part` the solids of the regions turned about `axis`, which lies in the sketch's
        plane, while they advance `pitch` along it each turn, until they have advanced `height`. A
        negative pitch turns the other way, left-handed. The plane through the axis cuts the solid
        in the sketch, once each pitch. Each corner sweeps a helix, and each curve a helicoid face,
        or a cylinder face where it runs along the axis.
        """
    def sweep_helical_tapered(self, part: Part, axis: Axis, pitch: float, height: float, angle: float) -> Made:
        """`sweep_helical`, with every point also moving in towards the axis as it advances, along a
        line `angle` degrees from the axis; out from it where `angle` is negative.
        """
    def sweep_helical_open(self, part: Part, axis: Axis, pitch: float, height: float) -> Made:
        """Adds to `part` the faces of `sweep_helical` other than the sketch at its two ends, as
        sheets.
        """
    def sweep(self, part: Part, path: Path, frame: FrameMode | None = None) -> Made:
        """Adds to `part` the solids of the regions carried along the path, each piece of it in the
        frame its kind has: along a helix they keep their angle to its axis, along a tapered helix
        a Frenet frame carries them, and along a spline one that turns as little as it can. A
        `frame` carries them along every helix and spline in that frame instead; see `FrameMode`
        for where a Frenet frame along a spline is refused.
        """
    def sweep_open(self, part: Part, path: Path, frame: FrameMode | None = None) -> Made:
        """Adds to `part` the faces of `sweep` other than its caps at the path's start and end, as
        sheets. Along a closed path a region's sheets are closed.
        """
    def sweep_translated(self, part: Part, path: Path) -> Made:
        """Adds to `part` the solids of the regions carried along the path without turning: each
        point of the sketch follows the path moved to start there. The path must keep rising along
        the sketch's normal or keep falling, even for a helix with a tilted axis.
        """
    def sweep_translated_open(self, part: Part, path: Path) -> Made:
        """Adds to `part` the faces of `sweep_translated` other than the sketch at the path's start
        and end, as sheets.
        """
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Extruded:
    """One body an extrusion made or changed, with its faces the extrusion made."""
    def body(self) -> Body: ...
    def start_faces(self) -> list[Face]:
        """Its faces on the sketch's plane, where the extrusion starts."""
    def end_faces(self) -> list[Face]:
        """Its faces where the extrusion ends."""
    def walls(self) -> list[Face]:
        """Its faces the sketch's curves swept."""
    def __repr__(self) -> str: ...

class Extrusion:
    """An extrusion edit and its resulting bodies with role-specific faces."""
    def changes(self) -> Changes: ...
    def regions(self) -> list[Extruded]:
        """The resulting bodies with their start, end and wall faces."""

class BooleanEdit:
    """A Boolean edit and its operand-derived faces and edges."""
    def changes(self) -> Changes: ...
    def tool_faces(self) -> FaceList:
        """Faces in the result whose geometry came from a tool face."""
    def intersection_edges(self) -> EdgeList:
        """New edges where faces of different operands meet."""
    def threads_made(self) -> list[CosmeticThread]:
        """The threads the edit made to fit a tool's threads, as a cut does with a tool that records a
        thread, in the order it made them.
        """

class Changes:
    """What an edit changed. Removed and unresolved handles refer to the input revision."""
    def created(self) -> EntitySet:
        """New entities with no predecessor of the same kind in the edited part."""
    def modified(self) -> EntitySet:
        """Current entities that continue at least one affected input entity."""
    def removed(self) -> EntitySet:
        """Input entities that resolve to nothing on the edited part."""
    def unresolved(self) -> EntitySet:
        """Input entities whose successors the edit could not determine."""
    def continuations(self) -> list[Continuation]:
        """Affected input entities and their successors, including splits and merges."""
    def dropped_threads(self) -> list[CosmeticThread]:
        """The part's threads the edit left out, as none of their faces are left on their cylinders,
        in record order. They name the threads in the part before the edit.
        """

class Continuation:
    """An entity of the input and the entities it became."""
    def before(self) -> Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread: ...
    def after(self) -> EntitySet: ...

class CookieCut:
    """A cookie cut and the sheets it kept."""
    def changes(self) -> Changes: ...
    def sheets(self) -> list[Sheet]: ...

class Drilled:
    """A drilling edit."""
    def changes(self) -> Changes: ...
    def num_holes(self) -> int:
        """The number of locations supplied to the edit."""
    def faces(self, location_index: int) -> FaceList:
        """Faces of the hole at the given location index, including any surviving caps."""
    def bore_faces(self, location_index: int) -> FaceList:
        """Cylinder faces at the drill radius, excluding the drill point and any wider recess."""
    def entry_rim(self, location_index: int) -> Edge | None:
        """A circular edge at the entry end of the bore, or None if none survives."""

class ThreadEdit:
    """One threading commit, including any drilling and finishing."""
    def changes(self) -> Changes: ...
    def groups(self) -> list[ThreadGroup]:
        """One group per input in caller order. Repeated inputs share the same resulting handles."""

class ThreadGroup:
    """Handles for one cylinder, location or thread. Unused face roles are empty."""
    def thread(self) -> CosmeticThread | None:
        """The new annotation when recording or tapping. None for physical cuts."""
    def major_faces(self) -> FaceList: ...
    def minor_faces(self) -> FaceList: ...
    def flanks(self) -> FaceList: ...
    def run_out(self) -> FaceList: ...
    def drill_faces(self) -> FaceList: ...
    def chamfer_faces(self) -> FaceList: ...
    def clearance_faces(self) -> FaceList: ...

class EdgeTreatment:
    """A fillet or chamfer edit."""
    def changes(self) -> Changes: ...
    def treatment_faces(self) -> FaceList:
        """Faces built from an edge or a vertex for the treatment."""

class EntitySet:
    """Tracked entities, grouped by kind."""
    def bodies(self) -> list[Body]: ...
    def sheets(self) -> list[Sheet]: ...
    def wireframes(self) -> list[Wireframe]: ...
    def faces(self) -> FaceList: ...
    def edges(self) -> EdgeList: ...
    def vertices(self) -> VertexList: ...
    def marks(self) -> list[Mark]: ...
    def sketches(self) -> list[Sketch]: ...
    def chains(self) -> list[Chain]: ...
    def threads(self) -> list[CosmeticThread]:
        """Threads the part records."""

class Made:
    """The bodies and sheets added by a sketch or chain operation."""
    def changes(self) -> Changes: ...
    def bodies(self) -> list[Body]: ...
    def sheets(self) -> list[Sheet]: ...

class SheetsEdit:
    """The resulting sheets of a trim or a solid converted to sheets."""
    def changes(self) -> Changes: ...
    def sheets(self) -> list[Sheet]: ...

class SolidEdit:
    """The resulting body of a sheet converted to a solid."""
    def changes(self) -> Changes: ...
    def body(self) -> Body: ...

class Split:
    """A solid split and the bodies on each known side."""
    def changes(self) -> Changes: ...
    def above(self) -> list[Body]:
        """Bodies above the tool. Empty for an unsided split."""
    def below(self) -> list[Body]:
        """Bodies below the tool. Empty for an unsided split."""

class Chain:
    """Curves in a plane joined end to end into one open chain, which bounds no area, kept by a part
    as construction geometry: a handle that names the chain in its part, edited and copied as a
    `Sketch` is. The open builders sweep it into sheets.
    """
    @staticmethod
    def from_curves(part: Part, curves: SketchCurve | Sequence[SketchCurve]) -> Chain:
        """The chain the curves make, joined end to end, added to `part`. Curves that close a loop or
        make more than one chain are refused.
        """
    @staticmethod
    def polyline(part: Part, points: Sequence[Sequence[float]]) -> Chain:
        """The straight lines through the points in order, added to `part`."""
    def debug_record_key(self) -> VolatileRecordKey:
        """Its id, such as `Chain(1v1)`."""
    def stable_id(self) -> str:
        """Its identity in its part's history, such as `Chain#1@` and the history's key: edits that
        continue it keep it.
        """
    def resolve(self, part: Part) -> list[Chain]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed.
        """
    def plane(self, part: Part) -> Plane: ...
    def curves(self, part: Part) -> list[SketchCurve]:
        """The curves from the chain's start to its end."""
    def copy(self, part: Part) -> Chain:
        """A copy in `part`, with an id of its own."""
    def copy_to(self, part: Part, to: Part) -> Chain:
        """A copy of the chain of `part` in `to`, with an id of its own."""
    def translate(self, part: Part, x: float, y: float) -> Chain: ...
    def rotate(self, part: Part, angle: float) -> Chain:
        """Turns it about the plane's origin by `angle` degrees."""
    def move_by(self, part: Part, location: Location) -> Chain: ...
    def place_on(self, part: Part, plane: Plane) -> Chain:
        """Puts the same chain on another plane."""
    def offset(self, part: Part, distance: float, corners: Corners) -> ChainOffset:
        """Adds to `part` the chain moved `distance` to its left, seen from the side the plane's
        normal points to, or to its right where `distance` is negative, with the gaps at the
        corners the moved curves part at filled by `corners` and nothing at its ends. The moved
        curves are cut where they cross, the parts nearer the chain than the distance are left out,
        and the rest join into chains that run its way, and into loops, each a sketch: none where
        nothing is left. The chain stays.
        """
    def offset_both(self, part: Part, distance: float, corners: Corners) -> ChainOffset:
        """`offset` to both sides at once, the two sides cut against each other. A distance that is
        not positive is refused.
        """
    def extrude_open(self, part: Part, distance: float) -> Made:
        """Adds to `part` the sheet the chain sweeps carried `distance` along the plane's normal."""
    def revolve_open(self, part: Part, axis: Axis, angle: float = 360.) -> Made:
        """Adds to `part` the sheet the chain sweeps turned about the axis by `angle` degrees."""
    def sweep_helical_open(self, part: Part, axis: Axis, pitch: float, height: float) -> Made:
        """Adds to `part` the sheet the chain sweeps turned about `axis`, which lies in the chain's
        plane, while it advances `pitch` along it each turn, until it has advanced `height`.
        """
    def sweep_open(self, part: Part, path: Path, frame: FrameMode | None = None) -> Made:
        """Adds to `part` the sheet the chain sweeps carried along the path, in the frames
        `Sketch.sweep` uses, or in `frame` along every helix and spline.
        """
    def sweep_translated_open(self, part: Part, path: Path) -> Made:
        """Adds to `part` the sheet the chain sweeps along the path without turning: each point of
        the chain follows the path moved to start there. The path must keep rising along the
        chain's normal or keep falling, even for a helix with a tilted axis.
        """
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ChainOffset:
    """What a chain's offset added to its part: the parts that join into open chains, and those that
    join into loops.
    """
    def changes(self) -> Changes: ...
    def chains(self) -> list[Chain]:
        """The open chains, each running the way the chain offset does."""
    def loops(self) -> list[Sketch]:
        """A sketch for each loop, its curves running the way the chain offset does."""
    def __repr__(self) -> str: ...

class Corners:
    """How an offset fills the corners its outline moves away from: an arc about the corner, or two
    lines on along the moved sides to where they meet.
    """
    Round: ClassVar[Corners]
    Extend: ClassVar[Corners]

class OutlineSide:
    """Which side of its outlines and holes `Sketch.outline` puts the band on; `Both` puts the width
    on each side.
    """
    Inside: ClassVar[OutlineSide]
    Outside: ClassVar[OutlineSide]
    Both: ClassVar[OutlineSide]

class FrameMode:
    """How a sweep's frame turns about the path's tangent along a helix or a spline: `Frenet` keeps
    its angle to the path's principal normal, and `RotationMinimizing` turns as little as it can.
    A `Frenet` sweep along a spline is refused where the spline may straighten, or where its frame
    may turn the sketch round the path faster than along it; the error names the place.
    """
    Frenet: ClassVar[FrameMode]
    RotationMinimizing: ClassVar[FrameMode]

class Path:
    """Lines, arcs, a helix or a spline, end to end: what a sketch is swept along."""
    @staticmethod
    def line(start: Sequence[float], end: Sequence[float]) -> Path: ...
    @staticmethod
    def polyline(points: Sequence[Sequence[float]]) -> Path: ...
    @staticmethod
    def arc(centre: Sequence[float], axis: Sequence[float], start: Sequence[float], angle: float) -> Path:
        """The arc about the axis through `centre` along `axis`, from `start`, turning by `angle`
        degrees.
        """
    @staticmethod
    def arc_through(a: Sequence[float], b: Sequence[float], c: Sequence[float]) -> Path: ...
    @staticmethod
    def helix(pitch: float, height: float, radius: float, centre: Sequence[float] = (0.0, 0.0, 0.0), direction: Sequence[float] = (0.0, 0.0, 1.0)) -> Path:
        """The helix about the axis through `centre` along `direction`, `radius` from it, rising
        `pitch` each turn to `height`.
        """
    @staticmethod
    def helix_tapered(pitch: float, height: float, start_radius: float, end_radius: float, centre: Sequence[float] = (0.0, 0.0, 0.0), direction: Sequence[float] = (0.0, 0.0, 1.0)) -> Path:
        """The helix of `helix` whose distance from the axis changes linearly with the angle, from
        `start_radius` at its start to `end_radius` at its end.
        """
    @staticmethod
    def helix_placed(radius: float, pitch: float, height: float, placement: Location) -> Path:
        """The helix of `radius` rising `pitch` each turn to `height`, about the z axis from
        `(radius, 0, 0)` turning anticlockwise, then moved by `placement`.
        """
    @staticmethod
    def helix_tapered_placed(start_radius: float, end_radius: float, pitch: float, height: float, placement: Location) -> Path:
        """The helix of `helix_placed` whose distance from its axis changes linearly with the angle,
        from `start_radius` at its start to `end_radius` at `height`.
        """
    @staticmethod
    def helix_about(axis: Axis, start: Sequence[float], radius: float, pitch: float, height: float) -> Path:
        """The helix about `axis` of `radius`, rising `pitch` each turn to `height`, starting from
        the axis's origin towards `start`.
        """
    @staticmethod
    def helix_tapered_about(axis: Axis, start: Sequence[float], start_radius: float, end_radius: float, pitch: float, height: float) -> Path:
        """The helix of `helix_about` whose distance from the axis changes linearly with the angle,
        from `start_radius` at its start to `end_radius` at `height`.
        """
    @staticmethod
    def spline(points: Sequence[Sequence[float]], tangents: Sequence[Sequence[float]] | None = None) -> Path:
        """The spline through the points in order, leaving the first and reaching the last along the
        two tangents where given.
        """
    @staticmethod
    def spline_from(builder: PathSplineBuilder) -> Path:
        """The spline the builder describes."""
    @staticmethod
    def nurbs(degree: int, points: Sequence[Sequence[float]], weights: Sequence[float] | None, knots: Sequence[float]) -> Path:
        """The NURBS curve of `degree` through the control `points`, with `weights` where it is
        rational, over the whole clamped knot vector `knots`: as many knots as points and `degree`
        and one more.
        """
    def then(self, next: Path) -> Path:
        """This path, then `next` from where this one ends."""
    def __add__(self, next: Path) -> Path: ...
    def start(self) -> tuple[float, float, float] | None: ...
    def end(self) -> tuple[float, float, float] | None: ...
    def start_direction(self) -> tuple[float, float, float] | None: ...

class PathLoop:
    """Paths end to end round a closed loop, each run either way along: a section of `Part.skin`."""
    def __init__(self, paths: Path | Sequence[Path]) -> None: ...

class PathSplineBuilder:
    """The points and settings of a spline through points. It starts cubic, with chord-length
    parameters, knots at the parameters and free ends; each setting gives a new builder.
    """
    def __init__(self) -> None: ...
    def point(self, point: Sequence[float]) -> PathSplineBuilder: ...
    def points(self, points: Sequence[Sequence[float]]) -> PathSplineBuilder: ...
    def point_at(self, point: Sequence[float], parameter: float) -> PathSplineBuilder:
        """Adds `point` at `parameter`. Either every point has a parameter or none has."""
    def degree(self, degree: int) -> PathSplineBuilder: ...
    def spacing(self, spacing: Spacing) -> PathSplineBuilder: ...
    def knots(self, knots: Knots) -> PathSplineBuilder: ...
    def start(self, condition: EndCondition) -> PathSplineBuilder: ...
    def end(self, condition: EndCondition) -> PathSplineBuilder: ...
    def parameters(self) -> list[float]:
        """The parameter of each point: those given, or else spaced from the first at zero."""

class EndCondition:
    """What a spline does at one of its ends."""
    FREE: ClassVar[EndCondition]
    ESTIMATED: ClassVar[EndCondition]
    @staticmethod
    def derivative(derivative: Sequence[float]) -> EndCondition:
        """This derivative, with respect to the parameters."""

class Tolerance:
    """How far apart, in millimetres, an operation may take two points to be one. A method that takes
    a tolerance also takes a number of millimetres, which must be finite and above zero.
    """
    DEFAULT: ClassVar[Tolerance]
    @staticmethod
    def given(tolerance: float) -> Tolerance:
        """`tolerance` millimetres, finite and above zero."""

class Spacing:
    """How a spline's parameters are spaced where its points are given without them."""
    Uniform: ClassVar[Spacing]
    ChordLength: ClassVar[Spacing]
    Centripetal: ClassVar[Spacing]

class Knots:
    """Where a spline's knots go."""
    AtParameters: ClassVar[Knots]
    Averaged: ClassVar[Knots]

class Part:
    """A solid with its name and the record of the operation that produced it."""
    def resolve(self, handles: Sequence[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread]) -> list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread]:
        """Resolve handles on this definition in order. Expand splits and omit deleted or duplicate entities."""
    def measure(self, selections: Sequence[MeasurementSelection | Face | Edge | Vertex], settings: MeasurementSettings | None = None, pairs: Sequence[tuple[int, int]] | None = None) -> MeasurementReport:
        """Measures selections in the part's own coordinates, using its product."""
    @staticmethod
    def empty() -> Part:
        """A part with nothing in it, to add sketches and bodies to."""
    @staticmethod
    def cuboid(length: float, width: float, height: float, at: Location | None = None) -> Part:
        """A box of the given sizes along x, y and z, centred on the origin."""
    @staticmethod
    def cylinder(radius: float, height: float, at: Location | None = None) -> Part:
        """A cylinder along z, centred on the origin."""
    @staticmethod
    def cone(bottom_radius: float, top_radius: float, height: float, at: Location | None = None) -> Part:
        """A cone along z, centred on the origin."""
    @staticmethod
    def sphere(radius: float, at: Location | None = None) -> Part: ...
    @staticmethod
    def torus(major_radius: float, minor_radius: float, at: Location | None = None) -> Part:
        """A torus about z."""
    def loft(self, sections: Sketch | Sequence[Sketch], match_curves: bool = False, ruled: bool = False) -> Made:
        """The solid joining the sketches, one region each, in order. Their outlines are matched at
        equal shares of their lengths, or, where `match_curves`, curve to curve, so that lines are
        ruled to lines and arcs to arcs: then every sketch needs as many curves. Through more than
        two sketches the sides follow a smooth spline, or where `ruled` are ruled from each sketch
        to the next, with edges at the sketches between.

        The sketches are the part's; the solid is added to it, and they stay.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    @staticmethod
    def skin(sections: PathLoop | Sequence[PathLoop], match_curves: bool = False, ruled: bool = False, capped: bool = True) -> Part:
        """The solid through closed loops of paths in space, in order, matched and joined as `loft`
        matches and joins sketches. A section's paths may close several loops, the largest the
        outer one and the rest holes; sections of one open run each give an uncapped sheet. Where
        `capped`, each end is closed by a plane where its paths lie in one, and otherwise by an
        exact NURBS surface: the ruled surface between two paths,
        or a Coons patch of one path's quarters, of three paths, or of more with the paths between
        the four sharpest corners as its sides; a cap whose surface may fold is refused. Without
        caps the sides are one sheet.
        """
    def loft_open(self, sections: Sketch | Sequence[Sketch], match_curves: bool = False) -> Made:
        """The side faces of `loft` without its caps, as one sheet added to the part.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def loft_open_chains(self, sections: Chain | Sequence[Chain], match_curves: bool = False) -> Made:
        """The sheet through the part's chains in order, matched end to end, added to the part; each
        chain after the first runs the way that puts its ends nearer the one before's.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def sketches(self) -> list[Sketch]:
        """The sketches the part keeps, in the order they were added."""
    def chains(self) -> list[Chain]:
        """The chains the part keeps, in the order they were added."""
    def remove_body(self, body: Body) -> Changes:
        """Removes `body`, a body of the part, with its faces, edges and vertices.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def remove_sketch(self, sketch: Sketch) -> Changes:
        """Removes `sketch`, a sketch of the part.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def remove_chain(self, chain: Chain) -> Changes:
        """Removes `chain`, a chain of the part.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def revision_id(self) -> str:
        """The part's version: its build, part and version numbers as 48, 16 and 16 hex digits
        joined by dots. Record sources name their part by it.
        """
    def part_stream(self) -> str:
        """The part's history, which its edits keep and a fork or load leaves: the first two fields
        of `revision_id`.
        """
    def name(self) -> str | None: ...
    def source(self) -> PartSource:
        """Where the part was read from: its name and the program that wrote its file."""
    def flatten_tracking(self) -> None:
        """Shortens the record of what each entity identity became, so that resolving a handle reads
        one step however many edits it went through. Every handle resolves as before, and the
        part's version and ids do not change.
        """
    def set_name(self, name: str) -> None:
        """Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def set_product(self, bodies: Body | Sequence[Body], sheets: Sheet | Sequence[Sheet], wireframes: Wireframe | Sequence[Wireframe]) -> None:
        """Chooses the bodies, sheets and wireframes that make up the part: what placing the whole
        part, exporting it, measuring it and checking it for overlap use. The others stay in the
        part for modelling. Owners a later edit makes join only when chosen again. Give each
        list, empty where none of that kind is wanted; three empty lists make the product empty.
        `set_automatic_product` undoes the choice.

        Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def set_automatic_product(self) -> None:
        """Makes the part's product automatic: all its bodies where it has any, otherwise all its
        sheets, otherwise all its wireframes, as the part is at each read.

        Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def with_only_bodies(self, bodies: Body | Sequence[Body]) -> Part:
        """A read-only copy of the part holding only what `bodies` became in it, with the automatic
        product: what a placement of those bodies places. No bodies give an empty copy.
        """
    def product_is_automatic(self) -> bool:
        """Whether the part's product is the automatic choice rather than lists given to
        `set_product`.
        """
    def product_bodies(self) -> list[Body]:
        """The bodies of the part's product now, in key order."""
    def product_sheets(self) -> list[Sheet]:
        """The sheets of the part's product now, in key order."""
    def product_wireframes(self) -> list[Wireframe]:
        """The wireframes of the part's product now, in key order."""
    def volume(self) -> float: ...
    def area(self) -> float: ...
    def centre(self) -> tuple[float, float, float]:
        """The centre of mass."""
    def converged(self) -> bool:
        """Whether every face's integrals agreed before halving ran out or stopped lowering their
        errors.
        """
    def bounding_box(self) -> BoundingBox: ...
    def distance_to(self, other: Part) -> Distance:
        """The nearest points of the two parts, the faces they are on and the distance between them,
        measured on the faces.
        """
    def match_faces(self, other: Part, tolerance: float | Tolerance = ...) -> list[FaceMatch]:
        """Each face of this part and of `other`, in the same place, sorted by how it is in the other:
        faces on one surface, within `tolerance` mm or their own tolerances, are the same. Groups of
        faces come first, then this part's faces alone, then `other`'s. The tolerance is a number of
        millimetres above zero or a `Tolerance`; by default it is golf's base tolerance, or more for
        a very large model.
        """
    def compare_entities(self, other: Part, transform: Location | None = None, tolerance: float | Tolerance = ..., all_owners: bool = False, include_freeform: bool = False) -> EntityMatches:
        """Which faces, edges and vertices of this part and `other` cover the same geometry. By default
        it fits a rigid transform moving `other` onto this part; a `transform`, such as
        `Location.IDENTITY`, is used instead of fitting. The tolerance is a number of millimetres
        above zero or a `Tolerance`. It compares each part's product, or every owner where
        `all_owners`. The error is `Alignment` where no transform fits. An ambiguous fit warns once.
        Automatic fitting uses vertices and analytic curves and surfaces. Set `include_freeform`
        to use freeform geometry for fitting too. Both modes compare all geometry at the chosen pose.
        """
    def validate(self) -> list[Issue]:
        """What is wrong with the part: none for a valid part."""
    def is_valid(self) -> bool: ...
    def num_solids(self) -> int:
        """How many solids the part is: its shells that face out, each with any voids inside it."""
    def solids(self) -> list[Part]:
        """Each solid as a part of its own, with the voids inside it, keeping the part's ids and name."""
    def bodies(self) -> list[Body]:
        """The bodies of this part in ascending body-key order."""
    def debug_body_by_record_key(self, id: VolatileRecordKey) -> Body: ...
    def num_sheets(self) -> int:
        """How many sheets the part holds: connected face shells, open or closed, with no inside."""
    def sheets(self) -> list[Sheet]:
        """The sheets of this part in ascending key order."""
    def debug_sheet_by_record_key(self, id: VolatileRecordKey) -> Sheet: ...
    def num_wireframes(self) -> int:
        """How many wireframes the part holds: wires and lone points."""
    def wireframes(self) -> list[Wireframe]:
        """The wireframes of this part in ascending key order."""
    def debug_wireframe_by_record_key(self, id: VolatileRecordKey) -> Wireframe: ...
    def num_faces(self) -> int: ...
    def faces(self) -> FaceList: ...
    def features(self, chord: float = 0.1, angle: float = 15.0, occlusion: bool = True) -> Features:
        """Analyze this part's holes, thin walls and other recognized features.
        Positive finite `chord` (mm) and `angle` (degrees) control mesh preparation.
        Disable occlusion to skip visibility meshing. Hole entry and exit checks still run.
        """
    def num_edges(self) -> int: ...
    def edges(self) -> EdgeList: ...
    def num_vertices(self) -> int: ...
    def vertices(self) -> VertexList: ...
    def face_by_id(self, id: str) -> Face:
        """The face that `id`, a face's `stable_id()`, names in this part: one this part's history
        gave out, or the history it was loaded from. Edits since then resolve as `resolve` does.
        A fork needs `resolve` on a handle instead.
        """
    def edge_by_id(self, id: str) -> Edge:
        """The edge that `id`, an edge's `stable_id()`, names in this part, as `face_by_id` finds a
        face.
        """
    def vertex_by_id(self, id: str) -> Vertex:
        """The vertex that `id`, a vertex's `stable_id()`, names in this part, as `face_by_id` finds
        a face.
        """
    def debug_face_by_record_key(self, id: VolatileRecordKey) -> Face:
        """Look up a volatile face record in this exact revision, such as `"Face(3v1)"`."""
    def debug_edge_by_record_key(self, id: VolatileRecordKey) -> Edge: ...
    def debug_vertex_by_record_key(self, id: VolatileRecordKey) -> Vertex: ...
    def debug_record(self) -> Record | None:
        """The accepted operation's made, changed and removed record keys and qualified sources, for
        inspecting this revision and its input. None where no operation report is attached. Use
        `Changes` or the operation's result to follow entities across edits.
        """
    def colour(self) -> tuple[float, float, float, float | None] | None: ...
    def set_colour(self, colour: Sequence[float | None] | None = None) -> None:
        """Sets or clears the part's colour.

        Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def set_face_colour(self, face: Face, colour: Sequence[float | None] | None = None) -> None:
        """Sets or clears the face's own colour. The record lists the face under its unchanged id.

        Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def marks(self) -> list[Mark]:
        """Every mark of the part, grouped by face. A mark is a curve on a face that bounds
        nothing; operations carry marks along with their faces.
        """
    def add_mark(self, face: Face, chain: Chain) -> list[Mark]:
        """Adds the parts of the curves of `chain`, a chain of the part, that lie inside `face` to it
        as marks, and returns
        them. The curves must lie on the face's surface. A curve is split where it crosses the
        face's loops or its other marks, which are split there too; parts outside the face or along
        its edges or other marks are left out. A chain with no part inside the face raises
        `InvalidArgumentError`.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def add_mark_sketch(self, face: Face, sketch: Sketch) -> list[Mark]:
        """The same as `add_mark`, with the closed curves of `sketch`, a sketch of the part, such as a
        circle drawn on a face.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def fork(self) -> Part:
        """Returns an independently editable part from the current version."""
    def move_by(self, location: Location) -> None:
        """Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def align(self, x: Align | None = None, y: Align | None = None, z: Align | None = None) -> None:
        """Moved so that its box is placed against the origin as asked, along x, y and z.

        Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def placed_at(self, locations: Location | Sequence[Location]) -> list[Part]:
        """A copy at each location."""
    def fuse(self, other: Part) -> BooleanEdit:
        """Changes this part. To keep the original, call `fork()` first and select from the fork."""
    def cut(self, other: Part) -> BooleanEdit:
        """Changes this part. To keep the original, call `fork()` first and select from the fork."""
    def intersect(self, other: Part) -> BooleanEdit:
        """Changes this part. To keep the original, call `fork()` first and select from the fork."""
    def exclusive_or(self, other: Part) -> BooleanEdit:
        """Changes this part. To keep the original, call `fork()` first and select from the fork."""
    def pieces(self, other: Part) -> Pieces:
        """A new part of this part less `other`, what they share, and `other` less this part, each a
        solid of its own, with the pairs of their faces that lie on each other. Neither input
        changes. Where `other` holds only sheets, the pieces are this part's solids cut by them, as
        `split_by` cuts them, and `sheets()` the parts of the sheets outside this part; what
        `split_by` refuses raises `UnsupportedError`. Sheets in this part raise `UnsupportedError`.
        """
    def extrude_entities(self, faces: Face | Sequence[Face], edges: Edge | Sequence[Edge], vertices: Vertex | Sequence[Vertex], direction: Sequence[float], distance: float) -> Pieces:
        """A new part of this part with the faces, edges and vertices swept `distance` along
        `direction` beside it: each face a solid, each edge a sheet and each vertex a wireframe
        line. Each face's solid is a piece of its own, split where it overlaps another's or this
        part's, as `pieces` splits two parts; a face of a sheet becomes what it sweeps. A face moved
        along its plane sweeps a sheet in it, and an edge moved along its line a longer line. An
        edge of a face swept, and a vertex of a face or edge swept, add nothing. Faces must be
        planar, and their edges and the edges swept lines, arcs of circles or ellipses, or splines.
        This part does not change.
        """
    def revolve_entities(self, faces: Face | Sequence[Face], edges: Edge | Sequence[Edge], vertices: Vertex | Sequence[Vertex], axis: Axis, angle: float) -> Pieces:
        """The same as `extrude_entities`, with each turned `angle` degrees about `axis`, anticlockwise
        looking against it: all the way round for 360 or more. A vertex sweeps an arc, or stays a
        point on the axis. A face turned about its normal sweeps a sheet in its plane, and an edge
        skew to the axis part of a hyperboloid. An arc across an axis through its centre, turned
        more than 180 degrees, is refused as unsupported.
        """
    def cookie_cut(self, tool: Part, op: Combine) -> CookieCut:
        """The part's faces that `op` with `tool` keeps, cut where `tool`'s faces cross them, as
        sheets in place of its solids, without `tool`'s faces. Returns the sheets; none where `op`
        keeps no face of the part, which leaves it empty. No part of a face of `tool` is kept, where
        `op` joins it with one of the part's faces too.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def fuse_sheets(self, other: Part) -> BooleanEdit:
        """The area inside either part's sheets, as sheets in their plane. Every face of both parts'
        sheets must lie in one plane. The part's solids are kept as they are.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def cut_sheets(self, other: Part) -> BooleanEdit:
        """The area inside this part's sheets and outside `other`'s, in one plane.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def intersect_sheets(self, other: Part) -> BooleanEdit:
        """The area inside both parts' sheets, in one plane.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    @staticmethod
    def union(parts: Part | Sequence[Part]) -> Part:
        """Boolean-fuses material into a new independent Part; invalid or open geometry can fail.
        To group parts without fusing, use `Assembly.place` for each part. One part gives a fork.
        """
    @staticmethod
    def sew(parts: Part | Sequence[Part], tolerance: float | Tolerance = ...) -> Part:
        """A new part of the sheets that every face of the parts sews into, edges and vertices within
        `tolerance` of each other made one. An edge on one face is first split at each vertex
        within `tolerance` of a point inside it. Each set of joined faces is one sheet, facing one
        way, and a closed sheet faces out. The tolerance is a number of millimetres above zero or a
        `Tolerance`; by default golf picks it.
        """
    @staticmethod
    def sew_limited(parts: Part | Sequence[Part], tolerance: float | Tolerance, vertices: Vertex | Sequence[Vertex], edges: Edge | Sequence[Edge]) -> Part:
        """The same as `sew`, where two vertices join only if one of them is in `vertices`, and two
        edges only if one of them is in `edges`; a vertex or edge that joins a listed one is listed
        from then on. Only an edge in `edges` is split at a vertex on it. Listing every vertex and
        edge of the parts is `sew`. Each vertex and edge must
        be of one of the parts.
        """
    @staticmethod
    def sew_solid(parts: Part | Sequence[Part], tolerance: float | Tolerance = ...) -> Part:
        """The same as `sew`, splitting edges at vertices as it does, with each sheet made a solid.
        Where a sheet is open, the error is `Opened`, holding the result with its open sheets.
        """
    @staticmethod
    def difference(first: Part, tools: Part | Sequence[Part]) -> Part:
        """Cuts the tools from a fork of the first part."""
    @staticmethod
    def intersection(first: Part, second: Part) -> Part:
        """Intersects two parts in an independent stream."""
    def difference_at(self, location: Location, other: Part, other_location: Location) -> Part:
        """An independent difference at the supplied placements, without editing either input."""
    def intersection_at(self, location: Location, other: Part, other_location: Location) -> Part:
        """An independent intersection at the supplied placements, without editing either input."""
    def fuse_all(self, others: Part | Sequence[Part]) -> BooleanEdit:
        """Changes this part. To keep the original, call `fork()` first and select from the fork."""
    def cut_all(self, others: Part | Sequence[Part]) -> BooleanEdit:
        """Changes this part. To keep the original, call `fork()` first and select from the fork."""
    def fillet(self, edges: Edge | Sequence[Edge], radius: float) -> EdgeTreatment:
        """The edges rounded to `radius`, convex or concave. Supported: lines between planes, at
        vertices of three edges whose faces are planes; whole circles between a plane and a cylinder
        or cone about the circle's axis; and chains of lines and arcs that meet tangentially on a
        plane, as round an extruded rounded rectangle; and other edges between faces of any kind
        (ellipses, splines, where two cylinders meet), alone or in chains through vertices where the
        faces beside them meet smoothly, corners of two or three of them, ends at vertices of more
        faces or where a face runs on smoothly, convex and concave edges meeting at a vertex (the
        concave ones first), and edges of sheets; seams are left as they are. Not supported: a
        radius larger than a chain's arc's, which would reach past its axis; one equal to it closes
        the corner with a sphere. A whole circle's fillet must not reach its axis. Raises
        `UnsupportedError` for those; try `fillet_cut` then.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def fillet_varying(self, edges: Edge | Sequence[Edge], start_radius: float, end_radius: float) -> EdgeTreatment:
        """Each edge rounded by a radius that changes linearly from `start_radius` at the edge's
        start, the first of `Edge.ends`, to `end_radius` at its end. Equal radii round the edges as
        `fillet` does; with different radii each edge must be at vertices no other edge shares, and
        be a line between two planes ending at vertices of three planes, or an arc in a plane beside a
        cylinder or cone about its axis, ending on planes square to it.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def fillet_law(self, edges: Edge | Sequence[Edge], knots: Sequence[float], radii: Sequence[float]) -> EdgeTreatment:
        """Each edge rounded by a radius that follows a B-spline law along it: `radii` are the law's
        control values over the clamped `knots`, of degree 1 to 3, whose first knot is at the
        edge's start, the first of `Edge.ends`, and last at its end, in proportion to length
        between. Equal radii round the edges as `fillet` does; otherwise each edge must be a line
        between two planes, ending at vertices of three planes no other edge shares, or be in a chain
        of lines and arcs on a plane that meet tangentially, each beside a plane or a cylinder or cone
        about the arc's axis, whose open ends are on planes square to it. Along a chain each section
        square to an edge is the arc of the law's radius there. Where two edges' radii differ at the
        vertex they share, a plane face between their two sections joins them.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def chamfer_law(self, edges: Edge | Sequence[Edge], knots: Sequence[float], distances: Sequence[float]) -> EdgeTreatment:
        """Each edge bevelled back along each face by a distance that follows a B-spline law along it,
        with `knots` and control `distances` taken as `fillet_law` takes its radii. Equal distances
        bevel the edges as `chamfer` does; otherwise each edge must be a line between two planes
        whose end faces are square to it, ending at vertices of three planes no other edge shares, or
        be in a chain that `fillet_law` takes, each section square to an edge the line between the
        points its distances back.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    @staticmethod
    def fillet_between(first: Part, a: Face, second: Part, b: Face, radius: float, side_a: FilletSide = FilletSide.Front, side_b: FilletSide = FilletSide.Front, section: FilletSection = FilletSection.Circle, arc: FilletArc = FilletArc.Short) -> Part:
        """A new part holding, as sheets, the fillet of `radius` between face `a` of `first` and face
        `b` of `second`: the face a ball makes while it is on the given sides of the faces and
        touches both inside their bounds. `Flat` gives the straight section between the ball's
        contacts. `arc` picks the arc of a circular section: `Mirror` reflects the ball's arc about
        the line between the contacts, giving a groove, and `Complement` takes the longer arc. The
        faces are not changed.
        """
    def fillet_cut(self, edges: Edge | Sequence[Edge], radius: float) -> EdgeTreatment:
        """The edges rounded to `radius` by cutting or adding Boolean tools; `fillet` blends faces and
        never retries this strategy. Supported: lines and arcs, convex ones alone or in chains that
        meet at sharp corners, and concave ones that meet no other chosen edge. Not supported: more
        than two blends at a vertex, concave blends meeting at a vertex, and convex and concave
        edges in one call.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def chamfer(self, edges: Edge | Sequence[Edge], distance: float) -> EdgeTreatment:
        """The edges bevelled `distance` back along each face: lines between planes and chains of
        lines and arcs on a plane. Use `chamfer_offsets` for other pairs of faces and sheets.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def chamfer_two_distances(self, edges: Edge | Sequence[Edge], first: float, second: float, reference: Face) -> EdgeTreatment:
        """The edges bevelled back `first` along `reference` and `second` along each edge's other
        face, which must bound `reference`.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def chamfer_offsets(self, edges: Edge | Sequence[Edge], first: float, second: float, reference: Face | None = None) -> EdgeTreatment:
        """The edges bevelled by a face `first` from `reference` and `second` from each edge's other
        face, measured along each face's normal, on edges between faces of any kind that `fillet`
        rounds. Two different distances need a reference face each edge bounds.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def offset(self, distance: float) -> Changes:
        """Every face moved out by `distance`, in where it is negative, the edges it opens rounded.
        Supported: faces that are planes, cylinders, cones, spheres, tori or turned arcs, with edges
        that are lines and circles, at vertices of three faces, or of more where the moved faces
        still meet in one point and the move rounds no edge there. Not supported: other edges, loft
        and sweep faces, and other vertices of more than three faces. Each sheet moves `distance`
        along its normals and stays a sheet, as `thicken` moves it.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def offset_sharp(self, distance: float) -> Changes:
        """Every face moved out by `distance`, in where it is negative, with each edge and corner where
        the moved faces, extended, meet, so that a box stays a box. Supported faces and edges are as
        for `offset`; a corner of more than three faces is supported where its moved faces still
        meet in one point. Refused: a face moved to nothing or past a neighbour, and a sheet crease
        whose faces move apart.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def thicken(self, distance: float) -> Changes:
        """Each sheet replaced by a solid between it and its faces moved `distance` along their
        normals, against them where negative. Solids stay as they are. At a crease the moved faces
        are rounded where they move apart and trimmed where they move into each other. Supported:
        boundary edges that are lines or circles on planes, cylinders or cones, or any edges on
        planes, and creases that are lines or circles. Not supported: a corner where a crease that
        opens meets one that closes. A part with no sheets is refused.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def shell(self, thickness: float, openings: Face | Sequence[Face]) -> Changes:
        """Hollowed to walls `thickness` thick, open at the faces given. It moves faces as `offset`
        does, with the same limits, and an opening may not be tangent to a wall.
        With openings, only their solid owners are shelled. Without openings, every solid is
        shelled. Sheets stay unchanged. Any failure rolls back the entire edit.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def shell_outward(self, thickness: float, openings: Face | Sequence[Face]) -> Changes:
        """Walled outside its faces by walls `thickness` thick, open at the faces given, so that the
        solid becomes the cavity. The wall is the part's outward offset, with the edges it opens
        rounded. As for `offset`, the faces must be planes, cylinders, cones, spheres, tori or
        turned arcs, with edges that are lines and circles, at vertices of three faces, or of more
        where the moved faces still meet in one point and the wall rounds no edge there.
        Selection, sheets and rollback are as for `shell`.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def shell_outward_sharp(self, thickness: float, openings: Face | Sequence[Face]) -> Changes:
        """Walled outside its faces by walls `thickness` thick, open at the faces given, so that the
        solid becomes the cavity. The wall's outside is the part's `offset_sharp`, with its limits:
        its edges and corners stay sharp. Selection, sheets and rollback are as for `shell`.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def heal(self) -> Changes:
        """The same shape with faces on one surface, and edges along one curve, joined, and seams
        taken out, as an imported part often needs before other operations accept it.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def remove_faces(self, faces: Face | Sequence[Face]) -> Changes:
        """The part without the feature `faces` make: the faces beside each opening are extended only
        when needed so they meet and close over where `faces` were. Handles holes, bosses, pockets,
        slots breaking out across edges or corners, fillets, chamfers, fillet rings, and split or
        seamed neighbouring faces. A neighbour keeps its area, except it may lose a cut-off region
        bounded only by its edges against the removed faces and its own new or lengthened edges.
        This happens, for example, at the end caps of a concave fillet. That cut-off region may also
        include the shortened end of a kept edge between two neighbours where a third neighbour
        crosses strictly inside it. One of those two neighbours must grow across the cut-off span, and the shortened edge
        cannot be removed whole or joined or extended at its other end. No kept vertex, inner loop,
        or mark may lie inside the lost region, and the face must stay one non-empty piece.
        Coincident neighbours that join into one region merge under the lowest face key, while
        those remaining in separate regions stay separate faces with their own handles and marks. A torus or sphere corner patch may also be removed with another fillet
        while an adjacent cylindrical fillet keeps running. Raises `UnsupportedError` (naming the
        offending faces in the error message and `entities`) when a surface cannot be extended, an
        opening does not close, a face would shrink outside those rules, neighbours meet
        tangentially (or a partial fillet chain is removed outside that corner-patch case), the
        closure is ambiguous, the closure search reaches its limit, a grown face would cross
        another face, coincident neighbours have opposite sense, a seam cannot be removed, or an
        intersection trace fails.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def split_face(self, face: Face, sketch: Sketch) -> Imprinted:
        """The part with `face` split along the curves of `sketch` where they are inside it, keeping
        every piece; a sheet stays one sheet and a solid stays closed. The curves must lie on the
        face's surface; their parts outside the face or along its edges are left out. A curve, or
        the part of one, that does not reach the face's edges at both ends becomes a mark: a curve
        on the face that bounds nothing. Returns the marks made, so a split that cut nothing off is
        seen.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def imprint(self, other: Part) -> Imprinted:
        """The part with its faces cut where `other`'s faces cross them, and along `other`'s edges
        that lie on them, keeping every piece; its volume does not change, nor does `other`. Returns
        the new edges and the pieces of the faces cut, to select from. `heal` joins the pieces again.
        Either part may hold sheets. A wire in either part raises `UnsupportedError`. A cut that
        ends inside a face, such as along a sheet's edge, becomes a mark there.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def project(self, sketch: Sketch) -> Imprinted:
        """The part with each face split where the placed sketch's curves, projected along the normal
        of the sketch's plane either way, land on it first, keeping every piece; a sheet stays one
        sheet and a solid stays closed. A projection that lands on no face raises
        `InvalidArgumentError`; one that ends inside a face becomes a mark there.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def draft(self, faces: Face | Sequence[Face], neutral: Plane, angle: float) -> Changes:
        """The faces turned by `angle` degrees about where they meet the neutral plane. Planes turn,
        cylinders along the plane's normal become cones, and faces extruded along it from splines
        lean in along the spline's offsets; the faces next to them must meet them in lines and
        circles, or, beside an extruded face, in its offset sections and the curves up its sides.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def mirror_by(self, plane: Plane) -> None:
        """Changes this part and returns nothing. To keep the original, call `fork()` first and select
        from the fork.
        """
    def scaled(self, factor: float) -> Part:
        """A new part, this one scaled by `factor` about the origin. Planes, cylinders, cones,
        spheres, tori and NURBS surfaces scale; a part with other surfaces, such as lofts, sweeps
        and extruded or turned splines, raises `UnsupportedError`.
        """
    def split(self, plane: Plane, keep: Keep) -> Split:
        """The part's solids cut by the plane, keeping the side asked for; `Keep.Both` keeps each side
        as a solid of its own in the one part. Sheets and wires stay as they are.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def split_by(self, tool: Part, keep: Keep) -> Split:
        """The part's solids cut by `tool`'s sheets, keeping the side asked for, `Keep.Above` being
        the side the sheets' faces point to; `Keep.Both` keeps each side as solids of their own.
        Sheets that stop inside a solid, only touch it or lie along one of its faces, and solids or
        wires in `tool`, and a tool that cuts no solid, raise `UnsupportedError`. With `Keep.Above`
        or `Keep.Below`, so does a solid between two sheets that face the same way, which is on both
        sides of the tool; `Keep.Both` takes it. A solid the sheets do not cut takes the side of the
        tool face whose surface, extended past the face's edges, is nearest it. Sheets and wires in
        the part stay as they are.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def hole(self, locations: Location | Sequence[Location], radius: float, depth: float | None = None, tip_angle: float | None = None) -> Drilled:
        """Drills along each location's -z. Give `depth` in millimetres to the end of the cylinder
        or omit it to drill through. With a depth, `tip_angle` adds a point of that included
        angle in degrees. Use `bore_faces(i)` and `entry_rim(i)` to thread hole i.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def thread(self, faces: Face | Sequence[Face] | Hole, spec: ThreadSpec | str, length: float | None = None, start_finish: ThreadEnd | None = None, far_finish: ThreadEnd | None = None, through: Sequence[float] | None = None, start: Edge | None = None) -> ThreadEdit:
        """Records the thread `spec`, a `ThreadSpec` or a designation such as `"M6"`, on the cylinder
        the faces make, outside a shaft or inside a hole, as the faces' material is, and returns
        one group with its annotation. `faces` may be a `Hole` that `features()` found, which threads its narrowest cylinder
        step. The faces stay plain cylinders; `model_threads` cuts the groove. The faces' diameter
        must be the thread's. `length` is how far it goes, by default to the other end;
        `start_finish` and `far_finish` how it ends, by default on through a chamfer or a fillet
        into the air at an open end, onto the point at a pointed end, and `ThreadEnd.RunOut`
        elsewhere, with `ThreadEnd.Chamfer`
        cutting its chamfer now; `through` a point the middle of a ridge passes through; `start` an
        edge round the end of the cylinder the thread starts from, by default its lowest end along
        its axis. A custom groove raises `InvalidArgumentError`: cut it with `cut_thread`. A taper
        thread (`R`, `Rc`, NPT) goes on a cone of its taper, 1 in 16 on the diameter, whose
        diameter at the gauge plane (the gauge length from an external thread's small end, at an
        internal thread's wide end) is the thread's crest diameter within a turn of the taper;
        its record's axis points to the cone's wide end.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def cut_thread(self, faces: Face | Sequence[Face] | Hole, spec: ThreadSpec | str, length: float | None = None, start_finish: ThreadEnd | None = None, far_finish: ThreadEnd | None = None, through: Sequence[float] | None = None, start: Edge | None = None) -> ThreadEdit:
        """Cuts the groove of `spec`, a custom groove from `ThreadSpec.custom`, into the cylinder the
        faces make, or with `ThreadSpec.with_taper` into a cone of its angle, with the options
        `thread` takes. A standard thread raises
        `InvalidArgumentError`: record it with `thread`, then cut it with `model_threads`. A groove
        that cuts through a wall is refused and the part is unchanged.
        The returned `ThreadEdit` has one group for the groove and its chamfer faces.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def tapped_hole(self, locations: Location | Sequence[Location], spec: ThreadSpec | str, depth: float | None = None, thread_depth: float | None = None, entry: ThreadEnd | None = None, tip_angle: float | None = None) -> ThreadEdit:
        """A hole of the thread's minor diameter at each location, along its -z, `depth` deep or
        through the part, with the thread recorded from the location for `thread_depth` or all of
        it; returns one group per location in input order. `entry` is how the thread ends at the
        location: `ThreadEnd.Chamfer` chamfers the hole's mouth now. The middle of the groove
        crosses the location's xy plane along its +x, where `threaded_rod` puts the middle of its
        ridge. With a depth, `tip_angle` adds a drill point beyond it, as in `hole`. A taper thread
        raises `UnsupportedError`: cut a conical hole and record the thread with `thread`.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    @staticmethod
    def threaded_rod(spec: ThreadSpec | str, length: float, at: Location | None = None, ends: ThreadEnd | None = None) -> Part:
        """A rod of the thread's major diameter with the thread recorded all along: along z, its
        middle at the origin as `cylinder` places it, the middle of a ridge crossing the xy plane
        along +x. `ends` is how the thread ends at both ends: `ThreadEnd.Chamfer` chamfers them
        now. `threads()` gives the recorded thread. A taper thread's rod is a cone of its taper, its
        small end at the bottom and its gauge plane the gauge length up.
        """
    def bore_clearance(self, threads: CosmeticThread | Sequence[CosmeticThread], fit: ClearanceFit = ClearanceFit.Medium, diameter: float | None = None) -> ThreadEdit:
        """Opens each of `threads`, internal threads of this part, to a clearance hole for its bolt,
        in one edit: every cylinder on its axis narrower than the hole, from end to end of the run
        of such cylinders, is bored out, and the thread's record is removed and listed in
        `Changes.dropped_threads()`. The hole is the standard's for `fit` (ISO 273 for metric
        threads, or JIS B 1001 class 4 for `ExtraCoarse`; ASME B18.2.8 for unified ones), or
        `diameter` where given, which must be larger than the thread's major diameter and is for
        threads of one size. External threads raise `InvalidArgumentError`, as do sizes the
        standard does not list. The returned `ThreadEdit` has one group per input thread with
        the new `clearance_faces()`.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def threads(self) -> list[CosmeticThread]:
        """The threads the part records on plain cylinders, in record order."""
    def possible_threads(self) -> list[PossibleThread]:
        """The plain cylinders that may be threads, the strongest guess first: most programs write a
        thread to a STEP file as a plain cylinder at its minor diameter, tap drill or major
        diameter. Each has guesses at its thread with the reasons for each, from its size, the
        shapes at its ends, and the callouts, names, colours and program the file gave. Cylinders
        with a thread, recorded or modelled, are left out. Accept a `Strong` guess with
        `thread(t.faces(), g.spec())` without asking; check `Likely` and `Possible` guesses against
        design documents or the user first. An accepted thread is not listed again.
        """
    def model_threads(self, threads: CosmeticThread | Sequence[CosmeticThread] | None = None) -> ThreadEdit:
        """Cuts the grooves of `threads`, or of every recorded thread where None or empty, and
        removes their records, in one edit: each on the cylinder as it is now, ending as it was
        recorded. A groove that cuts through a wall raises `InvalidArgumentError`
        naming its thread, and the part is unchanged. The returned `ThreadEdit` groups the flanks,
        major and minor faces and run-out by input thread.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def with_threads_modelled(self) -> Part:
        """A copy of the part with every recorded thread's groove cut, as `model_threads` cuts them.
        The part keeps the copy, so asking again cuts nothing.
        """
    def counter_bore_hole(self, locations: Location | Sequence[Location], radius: float, bore_radius: float, bore_depth: float, depth: float | None = None, tip_angle: float | None = None) -> Drilled:
        """A hole with a counterbore of `bore_radius`, `bore_depth` deep, at each location.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def counter_sink_hole(self, locations: Location | Sequence[Location], radius: float, sink_radius: float, depth: float | None = None, angle: float = 90.0, tip_angle: float | None = None) -> Drilled:
        """A hole with a countersink of `sink_radius`, its sides `angle` degrees apart, at each
        location.

        Changes this part. To keep the original, call `fork()` first and select from the fork.
        """
    def mesh(self, chord: float, angle: float) -> Mesh:
        """Triangles within `chord` of the faces, each side turning by at most `angle` degrees. A face
        that cannot be meshed has no triangles, and `issues` lists it. Recorded threads are not in
        the mesh: their cylinders are plain; mesh `with_threads_modelled()` for the grooves.
        """
    def closed_mesh(self, chord: float, angle: float) -> Mesh:
        """`mesh` where the mesh is a closed surface, with points that are one in single precision
        joined so that it is closed in an STL or GLB file too; otherwise an error naming its issues'
        faces and edges.
        """
    def diff(self, other: Part, chord: float | None = None, angle: float = 15.0, method: str | None = None) -> Diff:
        """Where `other` differs from this part: what is removed (in this part, not `other`), added
        (in `other`, not this part) and common to both. `method="auto"` takes the exact Booleans
        where their results pass the kernel's checks and their volumes add up, and otherwise the
        Booleans of the parts' meshes; `"exact"` or `"mesh"` takes just one. `chord` defaults to a
        thousandth of the larger part's box diagonal, from 0.001 to 0.25.
        """
    def overlap(self, other: Part, chord: float | None = None) -> Clash:
        """The intersection where kernel checks pass, otherwise the meshes' intersection, as a `Clash`.
        Default chord is 3e-5 of the larger box diagonal, clamped to 0.001–0.05 mm.
        """
    def __repr__(self) -> str: ...

class Keep:
    """Which side of a plane `Part.split` keeps."""
    Above: ClassVar[Keep]
    Below: ClassVar[Keep]
    Both: ClassVar[Keep]

class Combine:
    """Which Boolean `Part.cookie_cut` keeps the part's faces of."""
    Fuse: ClassVar[Combine]
    Cut: ClassVar[Combine]
    Intersect: ClassVar[Combine]

class FilletSide:
    """Which side of a face the ball of `Part.fillet_between` is on: `Front` is the side the face's
    outward normal points to.
    """
    Front: ClassVar[FilletSide]
    Back: ClassVar[FilletSide]

class FilletSection:
    """The cross section of `Part.fillet_between`: an arc of the ball, or the straight line between
    its two contacts.
    """
    Circle: ClassVar[FilletSection]
    Flat: ClassVar[FilletSection]

class FilletArc:
    """The arc of a circular section of `Part.fillet_between`, between the ball's two contacts: the
    ball's shorter arc; that arc mirrored about the line between the contacts, a groove of the same
    radius; the ball's longer arc; or the mirrored circle's longer arc.
    """
    Short: ClassVar[FilletArc]
    Mirror: ClassVar[FilletArc]
    Complement: ClassVar[FilletArc]
    MirrorComplement: ClassVar[FilletArc]

class ThreadSpec:
    """A thread: a standard thread a designation names, or a groove of one's own drawn in the
    plane through the axis. With no class, a standard thread has its standard's basic profile,
    which an external and an internal thread of one spec share; a class moves its side's profile
    away from the mating thread by its allowance. Each constructor takes `left_handed` and
    `starts`, which `left_handed` and `with_starts` also give.
    """
    @staticmethod
    def named(designation: str, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """The thread a designation names: `"M6"`, `"M8x1-6g"`, `"1/4-20 UNC-2A"`, `"G1/2"`, `"Rp1/2"`,
        `"Tr20x8P4-LH"`. A size or pitch its standard does not list is refused.
        """
    @staticmethod
    def metric(diameter: float, pitch: float, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """The ISO metric thread of `diameter` and `pitch`, a size ISO 261 lists."""
    @staticmethod
    def metric_coarse(diameter: float, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """The ISO metric coarse thread of `diameter`."""
    @staticmethod
    def unified(diameter_inches: float, threads_per_inch: float, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """The unified inch thread of `diameter_inches` and `threads_per_inch`, a size ASME B1.1 lists."""
    @staticmethod
    def trapezoidal(diameter: float, pitch: float, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """The ISO metric trapezoidal thread of `diameter` and `pitch`, a size ISO 2902 lists."""
    @staticmethod
    def iso_form(diameter: float, pitch: float, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """A thread of the ISO metric form at any `diameter` and `pitch`, with no tolerance."""
    @staticmethod
    def custom(part: Part, groove: Chain, pitch: float, left_handed: bool = False, starts: int = 1) -> ThreadSpec:
        """A groove of one's own: the chain `groove` of `part`, x its depth into the material and y
        along the axis, from a point at x = 0 to another at x = 0, never above x = 0 and narrower
        along y than `pitch`. A line at x = 0 closes it.
        """
    def left_handed(self) -> ThreadSpec:
        """The same thread, left-handed."""
    def with_starts(self, starts: int) -> ThreadSpec:
        """The same thread with `starts` starts, its lead `starts` pitches. Pipe threads have one."""
    def with_class(self, name: str) -> ThreadSpec:
        """The same thread with the class `name`, such as `"6g"`, `"6H"`, `"2A"` or `"A"`."""
    def with_allowance(self, on_diameter: float) -> ThreadSpec:
        """The same thread with its profile moved away from the mating thread by `on_diameter`
        millimetres on the diameter, in place of its class's allowance: for printed parts.
        """
    def with_taper(self, angle: float) -> ThreadSpec:
        """The same custom groove on a cone `angle` degrees from the axis, narrowing from the end the
        thread starts at where `angle` is positive, as `Part.cut_thread` cuts it: its outline
        turned by the angle, so that it closes along the cone.
        """
    def designation(self) -> str | None:
        """Its designation, such as `"M6x1-6g"`; none for a custom groove."""
    def pitch(self) -> float:
        """The distance between neighbouring ridges, in millimetres."""
    def starts(self) -> int: ...
    def lead(self) -> float:
        """How far a turn advances it: the pitch times the starts."""
    def hand(self) -> ThreadHand: ...
    def side(self) -> ThreadSide | None:
        """The side its class or designation names: none where neither names one."""
    def major_diameter(self, side: ThreadSide) -> float | None:
        """The side's major diameter in millimetres, its class's allowance taken; none for a custom
        groove.
        """
    def pitch_diameter(self, side: ThreadSide) -> float | None: ...
    def minor_diameter(self, side: ThreadSide) -> float | None: ...
    def clearance_diameter(self, fit: ClearanceFit = ClearanceFit.Medium) -> float:
        """The diameter of the clearance hole for a bolt of this thread, in millimetres: ISO 273's
        for an ISO metric thread (JIS B 1001's class 4 for `ExtraCoarse`), ASME B18.2.8's for a
        unified one. Other threads raise `InvalidArgumentError`, as do `ExtraCoarse` for a unified
        thread and a size the standard does not list, naming the nearest sizes it lists.
        """
    def tap_drill_diameter(self) -> float:
        """The diameter of the drill for tapping the thread, in millimetres: ISO 2306's for an ISO
        metric thread, and the common drill for a UNC or UNF thread to 1 inch. Other threads, and
        threads of more than one start, raise `InvalidArgumentError`.
        """
    @staticmethod
    def listed(series: ThreadSeries) -> list[str]:
        """The designations of the series' sizes."""
    def __repr__(self) -> str: ...

class ThreadEnd:
    """How a thread ends: `Through` at full depth to the end, on through a chamfer or a fillet into
    the air at an open end, on over a pointed end's cone with its depth falling to nothing at the
    point, and square elsewhere; `RunOut` rising out of the face over its last
    pitch; `Chamfer` as `Through`, with the open end chamfered when the thread is recorded, or
    keeping its own chamfer.
    """
    Through: ClassVar[ThreadEnd]
    RunOut: ClassVar[ThreadEnd]
    Chamfer: ClassVar[ThreadEnd]

class ThreadSide:
    """The side of a thread: `External` outside a shaft, `Internal` inside a hole."""
    External: ClassVar[ThreadSide]
    Internal: ClassVar[ThreadSide]

class ThreadHand:
    """Which way a thread turns: `Right` advances when turned clockwise."""
    Right: ClassVar[ThreadHand]
    Left: ClassVar[ThreadHand]

class ThreadSeries:
    """A family of standard threads, whose sizes `ThreadSpec.listed` gives."""
    Metric: ClassVar[ThreadSeries]
    Unified: ClassVar[ThreadSeries]
    ParallelPipe: ClassVar[ThreadSeries]
    TaperPipe: ClassVar[ThreadSeries]
    Npt: ClassVar[ThreadSeries]
    Trapezoidal: ClassVar[ThreadSeries]

class CosmeticThread:
    """A thread a part records on a plain cylinder, or a taper thread on a plain cone, and does not
    model, as `Part.thread`,
    `Part.tapped_hole` and `Part.threaded_rod` make it. The part's mass, meshes and images leave
    out its groove; `Part.model_threads` cuts it. An edit keeps the thread while it keeps some of
    its faces on its cylinder. Two threads are equal when they are the same entity of the same
    part.
    """
    def debug_record_key(self) -> VolatileRecordKey:
        """Its id, such as `Thread(2v1)`."""
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change
        `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[CosmeticThread]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        an edit removed it or `model_threads` cut it.
        """
    def spec(self, part: Part) -> ThreadSpec:
        """The thread it records, with its class."""
    def side(self, part: Part) -> ThreadSide:
        """Outside a shaft or inside a hole."""
    def faces(self, part: Part) -> list[Face]:
        """The faces of its cylinder."""
    def axis(self, part: Part) -> Axis:
        """Its axis, through the point it was placed from and pointing the way it runs."""
    def band(self, part: Part) -> tuple[float, float]:
        """From where to where along its axis it runs, in millimetres: as it was placed, cut short
        where its cylinder now ends sooner.
        """
    def length(self, part: Part) -> float:
        """How far along its axis it runs, in millimetres."""
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ThreadOutput:
    """How an exported file gives a part's cosmetic threads: `Cosmetic` keeps the cylinders plain,
    and a STEP file notes each thread on its faces, which golf reads back as a thread, with circles
    at its ends at the other diameter for other programs; `Modelled` cuts each groove, as
    `Part.with_threads_modelled` does.
    """
    Cosmetic: ClassVar[ThreadOutput]
    Modelled: ClassVar[ThreadOutput]

class ThreadKind:
    """What a found thread is: `Modelled` in the part's faces, or `Cosmetic`, a thread the part
    records on a plain cylinder.
    """
    Modelled: ClassVar[ThreadKind]
    Cosmetic: ClassVar[ThreadKind]

class ClearanceFit:
    """How closely a clearance hole fits its bolt. The thread gives the standard: ISO 273's fine,
    medium and coarse holes for a metric bolt, ASME B18.2.8's close, normal and loose holes for a
    unified bolt. `ExtraCoarse` is JIS B 1001's class 4, mainly for cast-in holes, for metric bolts
    from M4 to M39 (not M7); unified bolts have none. JIS B 1001's classes 1 to 3 are ISO 273's.
    """
    Fine: ClassVar[ClearanceFit]
    Medium: ClassVar[ClearanceFit]
    Coarse: ClassVar[ClearanceFit]
    ExtraCoarse: ClassVar[ClearanceFit]

class PossibleThread:
    """A plain cylinder of a part that may be a thread, from `Part.possible_threads`: its faces, which
    `Part.thread` takes, and guesses at its thread, the strongest first. Accept a `Strong` guess;
    check a `Likely` or `Possible` one against design documents or the user first.
    """
    def faces(self) -> list[Face]:
        """The cylinder's faces."""
    def side(self) -> ThreadSide:
        """Outside a shaft or inside a hole."""
    def axis(self) -> Axis:
        """The cylinder's axis, from one end of its faces."""
    def diameter(self) -> float:
        """The cylinder's diameter, in millimetres."""
    def length(self) -> float:
        """How far the faces reach along the axis from its origin, in millimetres."""
    def guesses(self) -> list[ThreadGuess]:
        """The guesses at its thread, the strongest first."""
    def __repr__(self) -> str: ...

class ThreadGuess:
    """A guess at a possible thread's spec, with how sure it is and why."""
    def spec(self) -> ThreadSpec:
        """The thread, with the class the file gave it, if any."""
    def strength(self) -> ThreadGuessStrength: ...
    def reasons(self) -> list[ThreadReason]:
        """The reasons for it, and against it."""
    def length(self) -> float | None:
        """How long the thread is, in millimetres, where a callout gives its depth; None for the
        cylinder's whole length.
        """
    def __repr__(self) -> str: ...

class ThreadGuessStrength:
    """How sure a thread guess is: `Strong`, the file names the thread on its faces or a mating part
    fits it, so accept it; `Likely`, its size is one CAD programs give threads, or more than one
    shape agrees; `Possible`, its size fits, or the file names a thread that does not fit. Check
    `Likely` and `Possible` guesses against design documents or the user.
    """
    Strong: ClassVar[ThreadGuessStrength]
    Likely: ClassVar[ThreadGuessStrength]
    Possible: ClassVar[ThreadGuessStrength]

class ThreadReason:
    """One reason for a thread guess: its kind and a line of text with the numbers."""
    def kind(self) -> ThreadReasonKind: ...
    def text(self) -> str:
        """The reason in one line, such as "Ø6.647 is M8's basic minor diameter"."""
    def __repr__(self) -> str: ...

class ThreadReasonKind:
    """What a thread reason rests on: a `Callout` or `Name` in the file, a `MatingPart` placed with
    it, Solid Edge's `ThreadColour`, the thread's `MinorDiameter`, `TapDrill` or `MajorDiameter`, a
    `ChamferedEnd` about one thread depth deep, a `DrillPoint`; or against it, a `ClearanceSize`.
    """
    Callout: ClassVar[ThreadReasonKind]
    Name: ClassVar[ThreadReasonKind]
    MatingPart: ClassVar[ThreadReasonKind]
    ThreadColour: ClassVar[ThreadReasonKind]
    MinorDiameter: ClassVar[ThreadReasonKind]
    TapDrill: ClassVar[ThreadReasonKind]
    MajorDiameter: ClassVar[ThreadReasonKind]
    ChamferedEnd: ClassVar[ThreadReasonKind]
    DrillPoint: ClassVar[ThreadReasonKind]
    ClearanceSize: ClassVar[ThreadReasonKind]

class PartSource:
    """Where a part was read from: its name and the program that wrote its file."""
    def name(self) -> str | None:
        """The part's name: a file's product or solid name for a part read from one."""
    def program(self) -> str | None:
        """The program that wrote the file the part was read from, as the file names it."""
    def __repr__(self) -> str: ...

class FaceNote:
    """Text the file a part was read from gave about a face, from `Face.notes`."""
    def kind(self) -> FaceNoteKind: ...
    def text(self) -> str:
        """The text, as the file gave it."""
    def __repr__(self) -> str: ...

class FaceNoteKind:
    """What a face note's text is: a `Callout` that points at the face, or the face's `Name`."""
    Callout: ClassVar[FaceNoteKind]
    Name: ClassVar[FaceNoteKind]

class Features:
    """Historical measurements and tracked geometry for one definition in local coordinates."""
    def holes(self) -> list[Hole]: ...
    def thin_walls(self) -> list[ThinWall]: ...
    def is_current(self, part: Part) -> bool:
        """True only on the same definition without edits since capture."""
    def status(self) -> FeatureStatus: ...
    def occlusion_status(self) -> FeatureStatus: ...
    def occlusion_enabled(self) -> bool: ...
    def chord(self) -> float: ...
    def angle(self) -> float: ...
    def skipped(self) -> list[str]: ...
    def threads(self) -> list[Thread]: ...
    def pockets(self) -> list[Pocket]: ...
    def fillets(self) -> list[Fillet]: ...
    def chamfers(self) -> list[Chamfer]: ...
    def blends(self) -> list[Blend]:
        """Connected groups covering every fillet chain and chamfer once, together with joining corner
        or fillet-end patches. Pass `blend.faces()` to `part.remove_faces(...)` to try removing a
        group in one call; a group is a candidate selection rather than a promise that removal
        succeeds (S-blends with no step wall and half cylinders are expected refusals, and a group
        can miss a face that removal needs, which the refusal then names).
        """
    def sharp_corners(self) -> list[SharpCorner]: ...
    def occluded(self) -> list[FeatureFaces]:
        """Verified occluded regions. Warns for partial coverage and raises if unavailable."""
    def recognition_skipped(self) -> list[FeatureSkipped]:
        """Records skipped during recognition. Preparation diagnostics are reported separately."""
    def preparation_skipped(self) -> list[FeatureDiagnostic]: ...
    def stage_failures(self) -> list[FeatureStageFailure]: ...

class Hole:
    """A hole found in a part."""
    def is_current(self, part: Part) -> bool: ...
    def faces(self) -> list[Face]: ...
    def axis(self) -> Axis: ...
    def entry(self) -> tuple[float, float, float]: ...
    def depth(self) -> float: ...
    def diameter(self) -> float: ...
    def kind(self) -> str: ...
    def entry_occluded(self) -> bool:
        """Raises FeatureUnavailableError if the entry ray was inconclusive."""
    def exit_occluded(self) -> bool:
        """Raises FeatureUnavailableError if the exit ray was inconclusive."""
    def steps(self) -> list[HoleStep]: ...
    def thread(self) -> Thread | None:
        """The cosmetic thread that taps it, as `Features.threads()` lists it; None where none does."""
    def possible_thread(self) -> PossibleThread | None:
        """The possible thread on its faces, as `Part.possible_threads()` lists it, with the guesses
        at its thread; None where there is none, and for a hole read back from a pickle.
        """

class HoleStep:
    """One section of a hole, in order from its entry."""
    def is_current(self, part: Part) -> bool: ...
    def faces(self) -> list[Face]: ...
    def kind(self) -> str: ...
    def min_radius(self) -> float | None: ...
    def max_radius(self) -> float | None: ...
    def depth(self) -> float | None: ...
    def start(self) -> float: ...
    def length(self) -> float: ...
    def half_angle(self) -> float | None: ...
    def tip_angle(self) -> float | None: ...

class ThinWall:
    """Two faces separated by a thin region of material."""
    def is_current(self, part: Part) -> bool: ...
    def faces(self) -> list[Face]: ...
    def thickness(self) -> float: ...
    def nearest_points(self) -> list[tuple[float, float, float]]: ...

class VolatileRecordKey:
    """A revision-local record key. Only use it for diagnostics or file interchange."""
    @staticmethod
    def parse(text: str) -> VolatileRecordKey:
        """Parse an exact key for a single revision."""
    def text(self) -> str:
        """The wire spelling, for example Face(3v1)."""
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class SurfaceKind:
    Plane: ClassVar[SurfaceKind]
    Cylinder: ClassVar[SurfaceKind]
    Cone: ClassVar[SurfaceKind]
    Sphere: ClassVar[SurfaceKind]
    Torus: ClassVar[SurfaceKind]
    Revolution: ClassVar[SurfaceKind]
    Extrusion: ClassVar[SurfaceKind]
    Loft: ClassVar[SurfaceKind]
    Sweep: ClassVar[SurfaceKind]
    Helicoid: ClassVar[SurfaceKind]
    Offset: ClassVar[SurfaceKind]
    Nurbs: ClassVar[SurfaceKind]
    Mesh: ClassVar[SurfaceKind]

class CurveKind:
    Line: ClassVar[CurveKind]
    Circle: ClassVar[CurveKind]
    Ellipse: ClassVar[CurveKind]
    Nurbs: ClassVar[CurveKind]
    Helix: ClassVar[CurveKind]
    Polyline: ClassVar[CurveKind]
    Other: ClassVar[CurveKind]

class Curvature:
    """Which way a face bends against its outward normal."""
    Flat: ClassVar[Curvature]
    Convex: ClassVar[Curvature]
    Concave: ClassVar[Curvature]
    Saddle: ClassVar[Curvature]
    Varies: ClassVar[Curvature]

class Body:
    def debug_record_key(self) -> VolatileRecordKey: ...
    def __repr__(self) -> str: ...
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Body]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was split.
        """
    def colour(self, part: Part) -> tuple[float, float, float, float | None] | None: ...
    def mesh(self, part: Part, chord: float, angle: float) -> Mesh:
        """Triangles of this body alone, in its part's frame, whether or not it is in the part's
        product. Its issues, single precision included, are checked on this mesh alone. Where an
        edit split or removed it, the error is `Ambiguous` or `NotFound`, and for a part of another
        history it is `WrongPart`.
        """
    def closed_mesh(self, part: Part, chord: float, angle: float) -> Mesh:
        """`mesh` where it is a closed surface, with points that are one in single precision joined;
        otherwise an error naming its issues' faces and edges. It raises as `mesh` does for a body
        that is split, removed or of another part (`Ambiguous`, `NotFound` or `WrongPart`).
        """
    def move_by(self, part: Part, location: Location) -> Body:
        """Moves this body in its part and returns its revised handle."""
    def into_sheet(self, part: Part) -> SheetsEdit:
        """Turns this body into sheets in its part, one for each shell, or for each set of a shell's
        faces that join, and returns them.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Sheet:
    """A sheet of a part: one connected face shell, open or closed, with no inside. Two sheets are
    equal when they are the same entity of the same part.
    """
    def debug_record_key(self) -> VolatileRecordKey: ...
    def __repr__(self) -> str: ...
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Sheet]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was split.
        """
    def faces(self, part: Part) -> FaceList:
        """Its faces, in the order of its shell."""
    def edges(self, part: Part) -> EdgeList:
        """Its edges, each once."""
    def vertices(self, part: Part) -> VertexList:
        """Its vertices, each once."""
    def area(self, part: Part) -> float:
        """The sum of its faces' areas."""
    def bounding_box(self, part: Part) -> BoundingBox: ...
    def is_closed(self, part: Part) -> bool:
        """Whether every edge of its faces is used twice, so that it has no free edges."""
    def mesh(self, part: Part, chord: float, angle: float) -> Mesh:
        """Triangles of this sheet alone, in its part's frame, whether or not it is in the part's
        product. Its issues, single precision included, are checked on this mesh alone; its free
        edges are no issue. Where an edit split or removed it, the error is `Ambiguous` or
        `NotFound`, and for a part of another history it is `WrongPart`.
        """
    def closed_mesh(self, part: Part, chord: float, angle: float) -> Mesh:
        """`mesh` where it is a closed surface, with points that are one in single precision joined;
        otherwise an error naming its issues' faces and edges, or, where it is open, the sheet. It
        raises as `mesh` does for a sheet that is split, removed or of another part (`Ambiguous`,
        `NotFound` or `WrongPart`).
        """
    def placement(self, part: Part) -> Location:
        """Where it is placed in its part."""
    def colour(self, part: Part) -> tuple[float, float, float, float | None] | None: ...
    def move_by(self, part: Part, location: Location) -> Sheet:
        """Moves this sheet in its part and returns its revised handle."""
    def into_solid(self, part: Part, tolerance: float | Tolerance = ...) -> SolidEdit:
        """Replaces this sheet in its part with a solid, its free edges first sewn within
        `tolerance` as `Part.sew` sews them, and returns the solid. Where the sheet does not close,
        the error is `Opened`, holding the part as it was and this sheet; the part is unchanged.
        The tolerance is a number of millimetres above zero or a `Tolerance`; by default golf picks
        it.
        """
    def trim(self, part: Part, sketch: Sketch, keep: Sequence[float]) -> SheetsEdit:
        """Trims this sheet along the placed sketch's curves, projected along the normal of the
        sketch's plane either way, keeping the side joined to the face nearest `keep`. Returns the
        one sheet kept, the piece containing that face: this one, revised.
        """
    @staticmethod
    def from_faces(part: Part, faces: Face | Sequence[Face]) -> Part:
        """A new part holding copies of the faces, all of one part, as sheets: one for each set of
        faces that join. The copies keep the faces' ids; the part is unchanged. The new part has
        the automatic product. A sheet of the part resolves in it to the sheets made of its faces;
        a body resolves to nothing.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Wireframe:
    """A wireframe of a part: one wire of edges, or one lone point. Two wireframes are equal when they
    are the same entity of the same part.
    """
    def debug_record_key(self) -> VolatileRecordKey: ...
    def __repr__(self) -> str: ...
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Wireframe]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was split.
        """
    def edges(self, part: Part) -> EdgeList:
        """Its edges, each once."""
    def vertices(self, part: Part) -> VertexList:
        """Its vertices, each once."""
    def bounding_box(self, part: Part) -> BoundingBox:
        """The box round its edges, or its point."""
    def placement(self, part: Part) -> Location:
        """Where it is placed in its part."""
    def colour(self, part: Part) -> tuple[float, float, float, float | None] | None: ...
    def move_by(self, part: Part, location: Location) -> Wireframe:
        """Moves this wireframe in its part and returns its revised handle."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Face:
    """A face of a part. Two faces are equal when they are the same entity of the same part."""
    def debug_record_key(self) -> VolatileRecordKey: ...
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Face]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was split.
        """
    def kind(self, part: Part) -> SurfaceKind: ...
    def area(self, part: Part) -> float: ...
    def notes(self, part: Part) -> list[FaceNote]:
        """The text the file the part was read from gave about the face: callouts that point at it
        and were not read as a thread, and its name. Edits keep the notes of the faces they keep.
        """
    def centre(self, part: Part) -> tuple[float, float, float]: ...
    def normal(self, part: Part) -> tuple[float, float, float]:
        """The normal at the face's centre, pointing out of the part."""
    def normal_at(self, part: Part, p: Sequence[float]) -> tuple[float, float, float]:
        """The normal at the point of the face nearest `p`."""
    def closest_point(self, part: Part, p: Sequence[float]) -> tuple[float, float, float]:
        """The point of the face nearest `p`: on its edges where the nearest point of its surface is
        outside it.
        """
    def distance_to(self, part: Part, other: Face, other_part: Part | None = None) -> Distance:
        """The nearest points of this face and another, of this part or another, measured on the
        faces.
        """
    def plane(self, part: Part) -> Plane:
        """The face's plane, for a flat face."""
    def radius(self, part: Part) -> float | None:
        """The radius of a cylinder or sphere; none otherwise."""
    def axis(self, part: Part) -> Axis | None:
        """The axis of a cylinder, cone, torus or surface of revolution, its origin where the centre of
        the face's bounding box is nearest; none otherwise.
        """
    def extent_along(self, part: Part, axis: Axis) -> list[float]:
        """The lowest and highest positions of the face's points along the axis, from its origin."""
    def angular_range(self, part: Part) -> float | None:
        """How far round its axis, in degrees, a face of a cylinder, cone, sphere, torus or surface
        of revolution turns; none otherwise.
        """
    def curvature(self, part: Part) -> Curvature | None:
        """Which way the face bends against its outward normal; none for a mesh face or a surface
        with no second derivatives.
        """
    def is_coaxial(self, part: Part, other: Face, other_part: Part | None = None) -> bool:
        """Whether the two faces turn about one axis, within their tolerances over the box round
        both; a sphere turns about every axis through its centre.
        """
    def edges(self, part: Part) -> EdgeList: ...
    def vertices(self, part: Part) -> VertexList: ...
    def bounding_box(self, part: Part) -> BoundingBox: ...
    def colour(self, part: Part) -> tuple[float, float, float, float | None] | None: ...
    def marks(self, part: Part) -> list[Mark]:
        """The face's marks, in order: curves on it that bound nothing."""
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Edge:
    """An edge of a part. Two edges are equal when they are the same entity of the same part."""
    def debug_record_key(self) -> VolatileRecordKey: ...
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Edge]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was split.
        """
    def kind(self, part: Part) -> CurveKind: ...
    def length(self, part: Part) -> float: ...
    def moments(self, part: Part) -> CurveMoments:
        """The edge's length and the integrals along it of its points and of the products of their
        coordinates: the mass properties of a wire of unit mass per unit length.
        """
    def point_at(self, part: Part, t: float) -> tuple[float, float, float]:
        """The point `t` of the way along the edge, from 0 at its start to 1 at its end."""
    def tangent_at(self, part: Part, t: float) -> tuple[float, float, float]: ...
    def ends(self, part: Part) -> tuple[tuple[float, float, float], tuple[float, float, float]]:
        """The start and end; in JavaScript, one flat array of six."""
    def centre(self, part: Part) -> tuple[float, float, float]:
        """The point half way along the edge, on the curve: for a circle or arc, not its centre,
        which is `axis().origin()`.
        """
    def radius(self, part: Part) -> float | None:
        """The radius of a circle or arc; none otherwise."""
    def axis(self, part: Part) -> Axis | None:
        """The axis of a circle or arc, through its centre, about which the edge runs anticlockwise;
        none otherwise.
        """
    def is_coaxial(self, part: Part, other: Edge, other_part: Part | None = None) -> bool:
        """Whether the two edges are circles or arcs about one axis, within their tolerances."""
    def faces(self, part: Part) -> FaceList: ...
    def is_boundary(self, part: Part) -> bool:
        """Whether one face uses the edge once, as along the edge of a sheet; a seam is not."""
    def is_free(self, part: Part) -> bool:
        """Whether no face uses the edge, as for an edge of a wire."""
    def vertices(self, part: Part) -> VertexList: ...
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Vertex:
    """A vertex of a part. Two vertices are equal when they are the same entity of the same part."""
    def debug_record_key(self) -> VolatileRecordKey: ...
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Vertex]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was split.
        """
    def point(self, part: Part) -> tuple[float, float, float]: ...
    def edges(self, part: Part) -> EdgeList: ...
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Mark:
    """A curve on a face that bounds nothing: it is in none of the face's loops, so the face's area,
    mass, mesh and edges do not include it. An edit that keeps the mark keeps the handle's mark;
    one that cuts it leads to its pieces. Two marks are equal when they are the same entity of the
    same part.
    """
    def debug_record_key(self) -> VolatileRecordKey:
        """Its id, such as `Mark(2v1)`."""
    def stable_id(self) -> str:
        """Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
        Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
        """
    def resolve(self, part: Part) -> list[Mark]:
        """What this handle names in `part`, a later version of its part or a fork of it: none where
        it was removed, more than one where it was cut.
        """
    def face(self, part: Part) -> Face:
        """The face that holds the mark in `part`."""
    def point_at(self, part: Part, t: float) -> tuple[float, float, float]:
        """The point `t` of the way along the mark's parameter, from 0 at its start to 1 at its end."""
    def ends(self, part: Part) -> tuple[tuple[float, float, float], tuple[float, float, float]]:
        """The start and end; in JavaScript, one flat array of six."""
    def is_closed(self, part: Part) -> bool:
        """Whether it ends where it starts, within its tolerance, as a circle drawn on a face does."""
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Filter:
    """What a selection keeps."""
    @staticmethod
    def parallel(axis: Axis) -> Filter:
        """Flat faces whose normal, and straight edges whose direction, is along the axis either way."""
    @staticmethod
    def parallel_to_plane(plane: Plane) -> Filter:
        """Flat faces parallel to the plane, and edges that lie in a plane parallel to it."""
    @staticmethod
    def surface(kind: SurfaceKind) -> Filter: ...
    @staticmethod
    def curve(kind: CurveKind) -> Filter: ...

class SortBy:
    """What a selection is sorted or grouped by."""
    LENGTH: ClassVar[SortBy]
    AREA: ClassVar[SortBy]
    RADIUS: ClassVar[SortBy]
    DISTANCE: ClassVar[SortBy]
    @staticmethod
    def axis(axis: Axis) -> SortBy:
        """How far each one's centre is along the axis."""

class FaceList(Sequence[Face]):
    """A selection of faces, with selectors that each give a new selection."""
    def stable_ids(self) -> list[str]: ...
    def debug_record_keys(self) -> list[VolatileRecordKey]: ...
    def resolve(self, part: Part) -> FaceList:
        """Resolve in first-seen order, expanding splits and deduplicating merges."""
    def filter_by(self, part: Part, filter: Filter | Callable[[Face], object]) -> FaceList:
        """The shapes the filter matches, in order. In Python the filter may be a function
        given each shape, which matches where it returns a true value.
        """
    def filter_out(self, part: Part, filter: Filter | Callable[[Face], object]) -> FaceList:
        """The shapes the filter does not match, in order. In Python the filter may be a
        function given each shape, which matches where it returns a true value.
        """
    def filter_by_position(self, part: Part, axis: Axis, min: float, max: float) -> FaceList:
        """The shapes placed from `min` to `max` along the axis, both included, sorted along it."""
    def sort_by(self, part: Part, by: SortBy) -> FaceList: ...
    def union(self, other: FaceList) -> FaceList:
        """These shapes, then those of `other` that are not among them, in order."""
    def __add__(self, other: FaceList) -> FaceList: ...
    def difference(self, other: FaceList) -> FaceList:
        """These shapes that are not among those of `other`, in order."""
    def __sub__(self, other: FaceList) -> FaceList: ...
    def sort_along(self, part: Part, axis: Axis) -> FaceList:
        """Sorted by how far each one's centre is along the axis."""
    def group_by(self, part: Part, by: SortBy) -> list[FaceList]:
        """Groups of equal measure, in order."""
    def group_along(self, part: Part, axis: Axis) -> list[FaceList]:
        """Groups at the same place along the axis, in order along it."""
    def reversed(self) -> FaceList: ...
    def highest(self, part: Part, axis: Axis) -> FaceList:
        """The ones furthest along the axis."""
    def lowest(self, part: Part, axis: Axis) -> FaceList:
        """The ones least far along the axis."""
    def __repr__(self) -> str: ...
    def parallel_to(self, part: Part, axis: Axis) -> FaceList:
        """The flat faces whose normal is along the axis either way."""
    def parallel_to_plane(self, part: Part, plane: Plane) -> FaceList:
        """The flat faces parallel to the plane."""
    def of_kind(self, part: Part, kind: SurfaceKind) -> FaceList: ...
    def __eq__(self, other: object) -> bool: ...
    def __len__(self) -> int: ...
    def __iter__(self) -> Iterator[Face]: ...
    @overload
    def __getitem__(self, index: int) -> Face: ...
    @overload
    def __getitem__(self, index: slice) -> FaceList: ...

class EdgeList(Sequence[Edge]):
    """A selection of edges, with selectors that each give a new selection."""
    def stable_ids(self) -> list[str]: ...
    def debug_record_keys(self) -> list[VolatileRecordKey]: ...
    def resolve(self, part: Part) -> EdgeList:
        """Resolve in first-seen order, expanding splits and deduplicating merges."""
    def filter_by(self, part: Part, filter: Filter | Callable[[Edge], object]) -> EdgeList:
        """The shapes the filter matches, in order. In Python the filter may be a function
        given each shape, which matches where it returns a true value.
        """
    def filter_out(self, part: Part, filter: Filter | Callable[[Edge], object]) -> EdgeList:
        """The shapes the filter does not match, in order. In Python the filter may be a
        function given each shape, which matches where it returns a true value.
        """
    def filter_by_position(self, part: Part, axis: Axis, min: float, max: float) -> EdgeList:
        """The shapes placed from `min` to `max` along the axis, both included, sorted along it."""
    def sort_by(self, part: Part, by: SortBy) -> EdgeList: ...
    def union(self, other: EdgeList) -> EdgeList:
        """These shapes, then those of `other` that are not among them, in order."""
    def __add__(self, other: EdgeList) -> EdgeList: ...
    def difference(self, other: EdgeList) -> EdgeList:
        """These shapes that are not among those of `other`, in order."""
    def __sub__(self, other: EdgeList) -> EdgeList: ...
    def sort_along(self, part: Part, axis: Axis) -> EdgeList:
        """Sorted by how far each one's centre is along the axis."""
    def group_by(self, part: Part, by: SortBy) -> list[EdgeList]:
        """Groups of equal measure, in order."""
    def group_along(self, part: Part, axis: Axis) -> list[EdgeList]:
        """Groups at the same place along the axis, in order along it."""
    def reversed(self) -> EdgeList: ...
    def highest(self, part: Part, axis: Axis) -> EdgeList:
        """The ones furthest along the axis."""
    def lowest(self, part: Part, axis: Axis) -> EdgeList:
        """The ones least far along the axis."""
    def __repr__(self) -> str: ...
    def between(self, part: Part, faces_a: Face | Sequence[Face], faces_b: Face | Sequence[Face]) -> EdgeList:
        """The edges shared by distinct faces from the two sets, in selection order."""
    def parallel_to(self, part: Part, axis: Axis) -> EdgeList:
        """The straight edges along the axis either way."""
    def parallel_to_plane(self, part: Part, plane: Plane) -> EdgeList:
        """The edges that lie in a plane parallel to the plane."""
    def of_kind(self, part: Part, kind: CurveKind) -> EdgeList: ...
    def __eq__(self, other: object) -> bool: ...
    def __len__(self) -> int: ...
    def __iter__(self) -> Iterator[Edge]: ...
    @overload
    def __getitem__(self, index: int) -> Edge: ...
    @overload
    def __getitem__(self, index: slice) -> EdgeList: ...

class VertexList(Sequence[Vertex]):
    """A selection of vertices, with selectors that each give a new selection."""
    def stable_ids(self) -> list[str]: ...
    def debug_record_keys(self) -> list[VolatileRecordKey]: ...
    def resolve(self, part: Part) -> VertexList:
        """Resolve in first-seen order, expanding splits and deduplicating merges."""
    def filter_by(self, part: Part, filter: Filter | Callable[[Vertex], object]) -> VertexList:
        """The shapes the filter matches, in order. In Python the filter may be a function
        given each shape, which matches where it returns a true value.
        """
    def filter_out(self, part: Part, filter: Filter | Callable[[Vertex], object]) -> VertexList:
        """The shapes the filter does not match, in order. In Python the filter may be a
        function given each shape, which matches where it returns a true value.
        """
    def filter_by_position(self, part: Part, axis: Axis, min: float, max: float) -> VertexList:
        """The shapes placed from `min` to `max` along the axis, both included, sorted along it."""
    def sort_by(self, part: Part, by: SortBy) -> VertexList: ...
    def union(self, other: VertexList) -> VertexList:
        """These shapes, then those of `other` that are not among them, in order."""
    def __add__(self, other: VertexList) -> VertexList: ...
    def difference(self, other: VertexList) -> VertexList:
        """These shapes that are not among those of `other`, in order."""
    def __sub__(self, other: VertexList) -> VertexList: ...
    def sort_along(self, part: Part, axis: Axis) -> VertexList:
        """Sorted by how far each one's centre is along the axis."""
    def group_by(self, part: Part, by: SortBy) -> list[VertexList]:
        """Groups of equal measure, in order."""
    def group_along(self, part: Part, axis: Axis) -> list[VertexList]:
        """Groups at the same place along the axis, in order along it."""
    def reversed(self) -> VertexList: ...
    def highest(self, part: Part, axis: Axis) -> VertexList:
        """The ones furthest along the axis."""
    def lowest(self, part: Part, axis: Axis) -> VertexList:
        """The ones least far along the axis."""
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __len__(self) -> int: ...
    def __iter__(self) -> Iterator[Vertex]: ...
    @overload
    def __getitem__(self, index: int) -> Vertex: ...
    @overload
    def __getitem__(self, index: slice) -> VertexList: ...

class MeasurementSelection:
    """A geometry target and optional input slot for one measurement."""
    @staticmethod
    def part(occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def face(face: Face, occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def edge(edge: Edge, occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def vertex(vertex: Vertex, occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def edge_point(edge: Edge, u: float, occurrence: int | None = None) -> MeasurementSelection:
        """A point at parameter `u` on the edge's curve."""
    @staticmethod
    def face_point(face: Face, uv: Sequence[float], occurrence: int | None = None) -> MeasurementSelection:
        """A point at parameters `uv` on the face's surface."""
    @staticmethod
    def point(point: Sequence[float], occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def axis(axis: Axis, occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def plane(plane: Plane, occurrence: int | None = None) -> MeasurementSelection: ...
    @staticmethod
    def path(path: Path, occurrence: int | None = None) -> MeasurementSelection: ...

class MeasurementSettings:
    """Precision, search limits and requested quantities for a measurement."""
    def __init__(self, significant_figures: int | None = None, length_increment: float | None = None, area_increment: float | None = None, volume_increment: float | None = None, relation_tolerance: float | None = None, angular_tolerance: float | None = None, search_limit: int | None = None, integration_limit: int | None = None, properties: bool | None = None, integrals: bool | None = None, maximum: bool | None = None) -> None: ...

class MeasurementReport:
    @property
    def minimum_distance(self) -> float:
        """Minimum distance in millimetres, for a report with exactly one measured pair."""
    @property
    def minimum_distance_points(self) -> tuple[tuple[float, float, float], tuple[float, float, float]]:
        """Two closest points in report coordinates, in pair order."""
    @property
    def angle(self) -> float:
        """Angle in degrees, for a report with exactly one pair that supports an angle."""
    def items(self) -> list[MeasurementItem]: ...
    def totals(self) -> list[Measurement]: ...
    def pairs(self) -> list[MeasurementPair]: ...
    def diagnostics(self) -> list[MeasurementDiagnostic]: ...
    def search_used(self) -> int: ...
    def integrations(self) -> int: ...

class MeasurementItem:
    def selection(self) -> int: ...
    def kind(self) -> MeasurementShapeKind | None: ...
    def measurements(self) -> list[Measurement]: ...
    def position(self) -> tuple[float, float, float] | None: ...
    def endpoints(self) -> list[tuple[float, float, float]]: ...
    def direction(self) -> tuple[float, float, float] | None: ...
    def curvature(self) -> Curvature | None: ...
    def tolerance(self) -> float | None: ...

class MeasurementPair:
    def selections(self) -> list[int]: ...
    def measurements(self) -> list[Measurement]: ...

class Measurement:
    def field(self) -> MeasurementField: ...
    def unit(self) -> str: ...
    def value(self) -> float | None: ...
    def estimated_error(self) -> float | None: ...
    def status(self) -> MeasurementStatus: ...
    def sources(self) -> list[int]: ...
    def witnesses(self) -> list[MeasurementWitness]: ...

class MeasurementWitness:
    def selection(self) -> int: ...
    def occurrence(self) -> int | None: ...
    def occurrence_ref(self) -> OccurrenceRef | None: ...
    def entity(self) -> Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None: ...
    def point(self) -> tuple[float, float, float]: ...
    def local(self) -> tuple[float, float, float]: ...
    def tolerance(self) -> float | None: ...
    def boundary_by_construction(self) -> bool: ...
    def loop_index(self) -> int | None: ...
    def coedge(self) -> int | None: ...
    def derived(self) -> bool: ...
    def u(self) -> float | None: ...
    def uv(self) -> tuple[float, float] | None: ...
    def triangle(self) -> int | None: ...

class MeasurementDiagnostic:
    def selection(self) -> int | None: ...
    def kind(self) -> MeasurementDiagnosticKind: ...
    def message(self) -> str: ...

class MeasurementStatus:
    ClosedForm: ClassVar[MeasurementStatus]
    Estimated: ClassVar[MeasurementStatus]
    EstimatedTargetMet: ClassVar[MeasurementStatus]
    WorkLimit: ClassVar[MeasurementStatus]
    Unavailable: ClassVar[MeasurementStatus]
    Unbounded: ClassVar[MeasurementStatus]
    Unchecked: ClassVar[MeasurementStatus]
    Incomplete: ClassVar[MeasurementStatus]

class MeasurementField:
    Length: ClassVar[MeasurementField]
    Area: ClassVar[MeasurementField]
    Volume: ClassVar[MeasurementField]
    SignedVolume: ClassVar[MeasurementField]
    CentreX: ClassVar[MeasurementField]
    CentreY: ClassVar[MeasurementField]
    CentreZ: ClassVar[MeasurementField]
    Radius: ClassVar[MeasurementField]
    Diameter: ClassVar[MeasurementField]
    MajorRadius: ClassVar[MeasurementField]
    MinorRadius: ClassVar[MeasurementField]
    IncludedAngle: ClassVar[MeasurementField]
    MinimumRadius: ClassVar[MeasurementField]
    MaximumRadius: ClassVar[MeasurementField]
    ExtentX: ClassVar[MeasurementField]
    ExtentY: ClassVar[MeasurementField]
    ExtentZ: ClassVar[MeasurementField]
    AxialSpan: ClassVar[MeasurementField]
    AngularCoverage: ClassVar[MeasurementField]
    Inward: ClassVar[MeasurementField]
    MinimumDistance: ClassVar[MeasurementField]
    MaximumDistance: ClassVar[MeasurementField]
    PlaneSeparation: ClassVar[MeasurementField]
    AxisSeparation: ClassVar[MeasurementField]
    CentreDistance: ClassVar[MeasurementField]
    AxialOffset: ClassVar[MeasurementField]
    RadiusDifference: ClassVar[MeasurementField]
    Angle: ClassVar[MeasurementField]
    DeltaX: ClassVar[MeasurementField]
    DeltaY: ClassVar[MeasurementField]
    DeltaZ: ClassVar[MeasurementField]
    VertexCount: ClassVar[MeasurementField]
    EdgeCount: ClassVar[MeasurementField]
    FaceCount: ClassVar[MeasurementField]
    ShellCount: ClassVar[MeasurementField]

class MeasurementShapeKind:
    Point: ClassVar[MeasurementShapeKind]
    Axis: ClassVar[MeasurementShapeKind]
    Plane: ClassVar[MeasurementShapeKind]
    Part: ClassVar[MeasurementShapeKind]
    Line: ClassVar[MeasurementShapeKind]
    Circle: ClassVar[MeasurementShapeKind]
    Ellipse: ClassVar[MeasurementShapeKind]
    Helix: ClassVar[MeasurementShapeKind]
    Polyline: ClassVar[MeasurementShapeKind]
    Nurbs: ClassVar[MeasurementShapeKind]
    Cylinder: ClassVar[MeasurementShapeKind]
    Cone: ClassVar[MeasurementShapeKind]
    Sphere: ClassVar[MeasurementShapeKind]
    Torus: ClassVar[MeasurementShapeKind]
    Extrusion: ClassVar[MeasurementShapeKind]
    Revolution: ClassVar[MeasurementShapeKind]
    Loft: ClassVar[MeasurementShapeKind]
    Sweep: ClassVar[MeasurementShapeKind]
    Helicoid: ClassVar[MeasurementShapeKind]
    Offset: ClassVar[MeasurementShapeKind]
    Mesh: ClassVar[MeasurementShapeKind]
    Other: ClassVar[MeasurementShapeKind]

class MeasurementDiagnosticKind:
    MissingOccurrence: ClassVar[MeasurementDiagnosticKind]
    MissingEntity: ClassVar[MeasurementDiagnosticKind]
    InvalidParameter: ClassVar[MeasurementDiagnosticKind]
    Domain: ClassVar[MeasurementDiagnosticKind]
    IntegrationLimit: ClassVar[MeasurementDiagnosticKind]
    SearchLimit: ClassVar[MeasurementDiagnosticKind]
    Empty: ClassVar[MeasurementDiagnosticKind]
    UncheckedSolid: ClassVar[MeasurementDiagnosticKind]

class Thread:
    """A thread found in a part: modelled in its faces, or a cosmetic thread the part records on a
    plain cylinder, read from its record.
    """
    def is_current(self, part: Part) -> bool: ...
    def kind(self) -> ThreadKind: ...
    def axis(self) -> Axis: ...
    def major_diameter(self) -> float: ...
    def minor_diameter(self) -> float: ...
    def major_faces(self) -> list[Face]: ...
    def minor_faces(self) -> list[Face]: ...
    def flanks(self) -> list[Face]: ...
    def faces(self) -> list[Face]: ...
    def pitch_diameter(self) -> float | None:
        """The diameter at which the ridges are half a pitch long along the axis, at the axis's
        origin; None where the flanks are not straight.
        """
    def side(self) -> ThreadSide:
        """Outside a shaft or inside a hole."""
    def hand(self) -> ThreadHand | None:
        """Which way it turns; None for a thread of NURBS flanks that are not helicoids."""
    def pitch(self) -> float | None: ...
    def starts(self) -> int | None: ...
    def flank_angle(self) -> float | None:
        """The angle between the two flanks of a ridge, in radians."""
    def taper(self) -> float:
        """How much the diameters grow for each millimetre along the axis."""
    def length(self) -> float:
        """How far the flanks reach along the axis."""
    def designation(self) -> str | None:
        """The standard thread it is, such as "M6" or "1/2-14 NPT": for a modelled thread the listed
        thread that agrees with it, with no class, or None; for a cosmetic thread the one it
        records, with its class.
        """
    def cosmetic(self) -> CosmeticThread | None:
        """The part's record of a cosmetic thread, which `model_threads` and `bore_clearance` take;
        None for a modelled thread.
        """

class Pocket:
    def is_current(self, part: Part) -> bool: ...
    def region(self) -> int: ...
    def floors(self) -> list[Face]: ...
    def up(self) -> tuple[float, float, float]: ...
    def faces(self) -> list[Face]: ...

class Fillet:
    """A connected chain of fillet faces joined across smooth edges with the same bend."""
    def is_current(self, part: Part) -> bool: ...
    def faces(self) -> list[Face]: ...
    def min_radius(self) -> float:
        """The smallest radius among the chain's faces, in millimetres."""
    def max_radius(self) -> float:
        """The largest radius among the chain's faces, in millimetres."""
    def is_convex(self) -> bool:
        """Whether the fillet bends outwards."""
    def is_concave(self) -> bool:
        """Whether the fillet bends inwards."""

class Chamfer:
    """A band of chamfer faces of one slant width between two rims."""
    def is_current(self, part: Part) -> bool: ...
    def faces(self) -> list[Face]: ...
    def width(self) -> float:
        """The slant width across the band, in millimetres."""

class Blend:
    """A connected group of blend faces: fillet chains, chamfers, and joining corner or fillet-end
    patches. `features.blends()` covers every fillet chain and chamfer once; pass `blend.faces()`
    to `part.remove_faces(...)` to try removing the group together. A group is a candidate
    selection rather than a promise that removal succeeds (S-blends with no step wall and half
    cylinders are expected refusals).
    """
    def is_current(self, part: Part) -> bool: ...
    def fillets(self) -> list[Fillet]:
        """The fillet chains in the group."""
    def chamfers(self) -> list[Chamfer]:
        """The chamfer bands in the group."""
    def others(self) -> list[Face]:
        """Joining corner patches and fillet-end faces that are neither a fillet nor a chamfer."""
    def faces(self) -> list[Face]:
        """Every face of the group, for `part.remove_faces(blend.faces())`."""

class SharpCorner:
    def is_current(self, part: Part) -> bool: ...
    def vertices(self) -> list[Vertex]: ...
    def faces(self) -> list[Face]: ...
    def edges(self) -> list[Edge]: ...

class FeatureFaces:
    def is_current(self, part: Part) -> bool: ...
    def faces(self) -> list[Face]: ...

class FeatureSkipped:
    def debug_record_key(self) -> VolatileRecordKey: ...
    def entity(self) -> Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None: ...
    def message(self) -> str: ...

class FeatureDiagnostic:
    def stage(self) -> FeatureStage: ...
    def debug_record_key(self) -> VolatileRecordKey: ...
    def entity(self) -> Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None: ...
    def message(self) -> str: ...

class FeatureStage:
    Product: ClassVar[FeatureStage]
    Hints: ClassVar[FeatureStage]
    Groups: ClassVar[FeatureStage]
    VisibilityMesh: ClassVar[FeatureStage]
    Approaches: ClassVar[FeatureStage]

class FeatureStageFailure:
    def stage(self) -> FeatureStage: ...
    def message(self) -> str: ...

class FeatureStatus:
    Complete: ClassVar[FeatureStatus]
    Partial: ClassVar[FeatureStatus]
    Disabled: ClassVar[FeatureStatus]
    Failed: ClassVar[FeatureStatus]

class BoundingBox:
    """The box round a part or face, along the axes."""
    def min(self) -> tuple[float, float, float]: ...
    def max(self) -> tuple[float, float, float]: ...
    def size(self) -> tuple[float, float, float]: ...
    def centre(self) -> tuple[float, float, float]: ...
    def __repr__(self) -> str: ...

class CurveMoments:
    """An edge's length and the integrals along it, by arc length, of its points and of the products
    of their coordinates, in the part's frame.
    """
    def length(self) -> float: ...
    def first(self) -> tuple[float, float, float]:
        """The integral of the point."""
    def squares(self) -> tuple[float, float, float]:
        """The integrals of x², y² and z²."""
    def products(self) -> tuple[float, float, float]:
        """The integrals of yz, zx and xy."""
    def converged(self) -> bool:
        """Whether every integral is exact or agreed to golf's measuring agreement."""
    def __repr__(self) -> str: ...

class Distance:
    """The nearest points of two parts or faces, the faces they are on, and the distance between
    them, measured on the faces.
    """
    def distance(self) -> float: ...
    def points(self) -> list[tuple[float, float, float]]:
        """The point on the first part or face, then the one on the second."""
    def faces(self) -> list[Face]:
        """The faces the points are on, in the same order."""
    def __repr__(self) -> str: ...

class FaceMatch:
    """Faces of two parts that are the same, or a face of one alone, and how it changed."""
    def change(self) -> FaceChange: ...
    def faces(self, part: int) -> list[Face]:
        """The faces of the first part, the one `match_faces` was called on, for 0, or of
        the second for 1, each in key order.
        """
    def __repr__(self) -> str: ...

class FaceChange:
    """How a face of one part is in another, as `match_faces` finds it."""
    Identical: ClassVar[FaceChange]
    Reshaped: ClassVar[FaceChange]
    Flipped: ClassVar[FaceChange]
    Split: ClassVar[FaceChange]
    Merged: ClassVar[FaceChange]
    Regrouped: ClassVar[FaceChange]
    Added: ClassVar[FaceChange]
    Removed: ClassVar[FaceChange]

class Issue:
    """Something wrong with a part, and the entities it is about."""
    def kind(self) -> IssueKind: ...
    def message(self) -> str: ...
    def debug_record_keys(self) -> list[VolatileRecordKey]: ...
    def entities(self) -> list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None]: ...
    def __repr__(self) -> str: ...

class Record:
    """What an operation made, changed and removed, by record key: a diagnostic view of one edit."""
    def input_revision_id(self) -> str: ...
    def output_revision_id(self) -> str: ...
    def made_handles(self) -> list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None]: ...
    def changed_handles(self) -> list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None]: ...
    def made_keys(self) -> list[VolatileRecordKey]:
        """The record keys the operation made, valid in the output revision only."""
    def changed_keys(self) -> list[VolatileRecordKey]:
        """The record keys the operation changed, valid in the output revision only."""
    def removed_keys(self) -> list[VolatileRecordKey]:
        """The input revision's record keys the output does not have. One can have a tracked
        successor under another key.
        """
    def target_bodies(self) -> list[RecordSource]:
        """The target bodies that contributed to each Boolean result body."""
    def tool_bodies(self) -> list[RecordSource]:
        """The tool bodies that contributed to each Boolean result body."""
    def sources(self) -> list[RecordSource]:
        """Where each made or changed entity came from."""
    def dropped_marks(self) -> list[RecordSource]:
        """The faces of the parts operated on whose marks the operation left out: those of a face
        removed or rebuilt on another surface, and those now part of a boundary. How many each
        lost is in `dropped_mark_counts`, in the same order.
        """
    def dropped_mark_counts(self) -> list[int]:
        """How many marks each face of `dropped_marks` lost."""

class RecordSource:
    """A made or changed entity, its source part version, and the source entity."""
    def source_handle(self, part: Part) -> Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None:
        """The source handle only on the exact operand revision."""
    def entity(self) -> VolatileRecordKey:
        """The record key of the made or changed entity, valid in the record's output revision only."""
    def part(self) -> str:
        """The source part's complete stream slot and version."""
    def from_entity(self) -> VolatileRecordKey:
        """The record key of the entity it came from, valid in its source part version only."""

class Mesh:
    """Triangles of a part's faces. Each call of `points`, `triangles`, `unique_faces` or `open_edges`
    gives a new list, so keep the list to use it many times.
    """
    def points(self) -> list[tuple[float, float, float]]:
        """In JavaScript, one flat array of x, y and z."""
    def triangles(self) -> list[list[int]]:
        """Three point indices each; in JavaScript, one flat array."""
    def unique_faces(self) -> list[Face]:
        """The distinct faces of this mesh, in first triangle order."""
    def triangle_face_indices(self) -> list[int]:
        """One index into unique_faces per triangle."""
    def face(self, triangle_index: int) -> Face:
        """The face a triangle belongs to."""
    def deviation(self) -> float | None:
        """How far the triangles may be from the faces, where a bound was found."""
    def open_edges(self) -> list[list[int]]:
        """The sides of triangles, as two point indices each, that leave the mesh open; in
        JavaScript, one flat array.
        """
    def issues(self) -> list[MeshIssue]:
        """What keeps the mesh from being a closed surface: none where it is one."""

class Clash:
    """What two parts enclose together, as `Part.overlap` finds it."""
    def regions(self) -> list[DiffRegion]:
        """Each solid the parts enclose together, largest first. For the mesh method, each region's
        `sources()` gives the face of either part each of its faces lies on.
        """
    def method(self) -> str:
        """`"exact"` where the kernel's intersection made the regions, `"mesh"` where the meshes' did."""
    def fallback(self) -> str | None:
        """Why the exact intersection was not used, for the mesh method."""
    def volume(self) -> float: ...
    def uncertainty(self) -> float:
        """Zero for exact intersections; otherwise each triangle's area times its source face's mesh
        deviation, which is zero for flat faces.
        """
    def thread_fits(self) -> list[ThreadFit]:
        """Each thread of the first part in a thread of the second that it fits. What the threads'
        plain cylinders enclose together is here, not in `regions()` or `volume()`.
        """
    def __repr__(self) -> str: ...

class ThreadFit:
    """A thread of one part in a thread of the other that it fits, as `Part.overlap` finds it. A
    shaft's plain cylinder is at the major diameter and a hole's at the minor, so the parts enclose
    up to the thread's depth together there.
    """
    def threads(self) -> list[CosmeticThread]:
        """The first part's thread and the second's."""
    def regions(self) -> list[DiffRegion]:
        """Each solid the parts enclose together between the two cylinders, over the length both
        threads run, largest first.
        """
    def volume(self) -> float: ...
    def __repr__(self) -> str: ...

class Diff:
    """Where two parts differ and what they share, each as its solids, largest first."""
    def removed(self) -> list[DiffRegion]:
        """Inside the first part and outside the second."""
    def added(self) -> list[DiffRegion]:
        """Inside the second part and outside the first."""
    def common(self) -> list[DiffRegion]:
        """Inside both. With `removed` it makes up the first part, so the removed and added regions
        can be drawn on it.
        """
    def method(self) -> str:
        """`"exact"` where the kernel's Booleans made the regions, `"mesh"` where Booleans of the
        parts' meshes did.
        """
    def fallback(self) -> str | None:
        """Why the exact Booleans were not used, where `method="auto"` fell back to the meshes."""
    def face_matching_fallback(self) -> str | None: ...
    def chord(self) -> float:
        """The chord the regions were meshed at."""
    def deviation(self) -> float | None:
        """For the mesh Booleans, how far either part's mesh may be from its faces."""
    def ignored(self) -> int:
        """How many removed or added regions of the mesh Booleans were left out: those no deeper than
        `deviation()`, those of no volume, and pairs of a removed and an added region that fill the
        same space, with each mesh vertex within twice `deviation()` of the other's triangles.
        """
    def totals(self) -> DiffTotals:
        """The volumes of the added, removed and common regions in mm³, and added minus removed."""
    def is_same(self) -> bool:
        """Whether no region is in one part only, and none was left out as too shallow."""
    def summary(self) -> str:
        """How the difference was computed, each kind of region's count and total volume, then each
        region's summary, at most twenty of each kind.
        """
    def __repr__(self) -> str: ...

class DiffRegion:
    """One solid of a difference: a closed mesh in the parts' coordinates, with its measurements.
    Each call of `points` or `triangles` gives a new list.
    """
    def points(self) -> list[tuple[float, float, float]]:
        """In JavaScript, one flat array of x, y and z."""
    def triangles(self) -> list[list[int]]:
        """Three point indices each, anticlockwise from outside; in JavaScript, one flat array."""
    def volume(self) -> float: ...
    def centre(self) -> tuple[float, float, float]: ...
    def bounding_box(self) -> BoundingBox: ...
    def depth(self) -> float | None:
        """For a removed or added region of the mesh Booleans, the furthest the corners, side
        midpoints and centres of its triangles are from the other part's mesh.
        """
    def part(self) -> Part:
        """The region as a part: the exact solid where the exact Booleans made it, otherwise a part
        of mesh faces.
        """
    def part_with_sources(self) -> MaterializedRegion:
        """Each mesh-region face with its source faces, grouping faces of both parts on one surface.
        Empty for an exact region.
        """
    def summary(self) -> str:
        """The region's volume, depth, centre and box, in one line."""
    def __repr__(self) -> str: ...

class DiffTotals:
    """The volumes of a difference's regions in mm³."""
    def added(self) -> float: ...
    def removed(self) -> float: ...
    def common(self) -> float: ...
    def net(self) -> float:
        """Added minus removed."""

class Pieces:
    """Two parts as the solids of one part: the first less the second, what they share, and the
    second less the first, with the pairs of their faces that lie on each other.
    """
    def part(self) -> Part:
        """A new editable fork on each call. Resolve the result's handles on the fork you keep."""
    def pieces(self) -> list[Piece]:
        """Each piece in that order, the empty ones left out."""
    def shared(self) -> list[SharedFaces]:
        """The pairs of faces of different pieces on one surface, facing opposite ways, over the same
        area.
        """
    def sheets(self) -> list[Sheet]:
        """For an entity sweep, the sheets it added. For a sheet tool, the portions outside the
        target. Resolve these handles on the fork returned by `part()`.
        """
    def __repr__(self) -> str: ...

class Imprinted:
    """What `imprint` made, as entities of the imprinted part."""
    def changes(self) -> Changes: ...
    def edges(self) -> EdgeList:
        """The edges along the other part's faces and edges."""
    def faces(self) -> FaceList:
        """The pieces of each face cut."""
    def marks(self) -> list[Mark]:
        """The marks made where a cut ends inside a face."""
    def __repr__(self) -> str: ...

class Piece:
    """One solid of `Pieces` and the parts it lies inside."""
    def body(self) -> Body: ...
    def in_target(self) -> bool:
        """Whether the piece lies inside the part `pieces` was called on."""
    def in_tool(self) -> bool:
        """Whether the piece lies inside the other part."""
    def __repr__(self) -> str: ...

class SharedFaces:
    """Two faces of two pieces that lie on each other, facing opposite ways."""
    def a(self) -> Face:
        """The face of the piece listed first."""
    def b(self) -> Face: ...
    def __repr__(self) -> str: ...

class MaterializedRegion:
    """An explicit read-only part and its corresponding source map."""
    def part(self) -> Part: ...
    def sources(self) -> list[RegionFace]: ...

class RegionFace:
    """A face of a mesh region's part and the faces of the two parts it lies on."""
    def face(self) -> Face: ...
    def sources(self, part: int) -> list[Face]:
        """Source faces in key order: the first operand's for 0, the second's for 1."""
    def __repr__(self) -> str: ...

class MeshIssue:
    """Something that keeps a mesh from being a closed surface, where it is, the faces whose
    triangles it is in, and the edge it is on where it is on one.
    """
    def kind(self) -> MeshIssueKind: ...
    def message(self) -> str: ...
    def position(self) -> tuple[float, float, float] | None: ...
    def debug_face_keys(self) -> list[VolatileRecordKey]: ...
    def faces(self) -> list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None]: ...
    def debug_edge_keys(self) -> list[VolatileRecordKey]: ...
    def edges(self) -> list[Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread | None]: ...
    def __repr__(self) -> str: ...

class MeshIssueKind:
    """What kind of defect a `MeshIssue` is."""
    BadTriangle: ClassVar[MeshIssueKind]
    NotFinite: ClassVar[MeshIssueKind]
    Collapsed: ClassVar[MeshIssueKind]
    Side: ClassVar[MeshIssueKind]
    Fans: ClassVar[MeshIssueKind]
    FaceNotMeshed: ClassVar[MeshIssueKind]
    PointNotJoined: ClassVar[MeshIssueKind]
    SamePointInF32: ClassVar[MeshIssueKind]

class IssueKind:
    """What kind of disagreement an `Issue` is."""
    ShellContainment: ClassVar[IssueKind]
    MissingVertex: ClassVar[IssueKind]
    MissingEdge: ClassVar[IssueKind]
    MissingFace: ClassVar[IssueKind]
    EdgeRange: ClassVar[IssueKind]
    VertexOff: ClassVar[IssueKind]
    OpenLoop: ClassVar[IssueKind]
    EdgeIndex: ClassVar[IssueKind]
    EdgeUses: ClassVar[IssueKind]
    Flipped: ClassVar[IssueKind]
    MissingGeometry: ClassVar[IssueKind]
    CurveSupport: ClassVar[IssueKind]
    StaleHandle: ClassVar[IssueKind]
    CacheIndex: ClassVar[IssueKind]
    SheetShell: ClassVar[IssueKind]
    DisconnectedSheet: ClassVar[IssueKind]
    WireframeShell: ClassVar[IssueKind]
    Mark: ClassVar[IssueKind]

class EntityMatches:
    """Which faces, edges and vertices of two parts cover the same geometry, as
    `before.compare_entities(after)` found it. It holds handles, not the parts: a lookup gives the
    handles the comparison recorded, which `resolve(part)` follows to later versions.
    """
    def transform(self) -> Location:
        """The rigid transform that moved `after` into `before`'s frame for the comparison."""
    def ambiguous(self) -> bool:
        """Whether the automatic alignment chose among transforms that fitted equally well."""
    def complete(self) -> bool:
        """Whether every lookup has a certain answer: no geometric evidence was left undecided."""
    def issues(self) -> list[MatchIssue]:
        """What kept the comparison from being certain or exact, in order: none where there is
        nothing to report.
        """
    def forward_faces(self, faces: Face | Sequence[Face]) -> FaceList:
        """The faces of `after` that share positive area with the given faces of `before`, facing the
        same way. The error is `IncompleteMatch` where undecided geometry could change the result.
        """
    def forward_edges(self, edges: Edge | Sequence[Edge]) -> EdgeList:
        """The edges of `after` that share positive length with the given edges of `before`, in
        either direction.
        """
    def forward_vertices(self, vertices: Vertex | Sequence[Vertex]) -> VertexList:
        """The vertices of `after` at the positions of the given vertices of `before`."""
    def reverse_faces(self, faces: Face | Sequence[Face]) -> FaceList:
        """The faces of `before` that share positive area with the given faces of `after`."""
    def reverse_edges(self, edges: Edge | Sequence[Edge]) -> EdgeList:
        """The edges of `before` that share positive length with the given edges of `after`."""
    def reverse_vertices(self, vertices: Vertex | Sequence[Vertex]) -> VertexList:
        """The vertices of `before` at the positions of the given vertices of `after`."""
    def unmatched_before(self) -> UnmatchedEntities:
        """The compared entities of `before` that match nothing in `after`."""
    def unmatched_after(self) -> UnmatchedEntities:
        """The compared entities of `after` that match nothing in `before`."""
    def __repr__(self) -> str: ...

class UnmatchedEntities:
    """The faces, edges and vertices of one side of a comparison that match nothing on the other,
    where the search finished. Undecided entities are in the comparison's issues instead.
    """
    def faces(self) -> FaceList: ...
    def edges(self) -> EdgeList: ...
    def vertices(self) -> VertexList: ...
    def __repr__(self) -> str: ...

class MatchIssue:
    """Something that kept a comparison from being certain or exact, and the entities of the side it
    names that it affects: none where it concerns the whole comparison.
    """
    def code(self) -> str:
        """What kind of issue it is, such as `"ambiguous_alignment"` or `"unproven_support"`."""
    def message(self) -> str: ...
    def side(self) -> str:
        """The side its entities are on: `"before"`, `"after"` or `"both"`."""
    def faces(self) -> FaceList: ...
    def edges(self) -> EdgeList: ...
    def vertices(self) -> VertexList: ...
    def __repr__(self) -> str: ...

class Session:
    """The parts of the committed run of a script, and what is asked about them, in requests and
    replies of JSON.
    """
    def __init__(self) -> None: ...
    def start_run(self) -> Run:
        """A run that collects shown parts. Nothing it does changes the session."""
    def check_run(self, run: Run, renderer: Renderer, preview: bool = True, events: Callable[[str], object] | None = None) -> Reply:
        """Checks the run's parts: metrics, validation, STEP and, with `preview`, the preview. The
        session is unchanged. `events` is called with each phase's name as it starts.
        """
    def commit(self, run: Run) -> None:
        """Makes the run's parts the session's, leaving the run empty."""
    def restore(self, run: Run, events: Callable[[str], object] | None = None) -> Reply:
        """Makes the run's parts the session's if the run has parts."""
    def handle(self, request: str, renderer: Renderer, events: Callable[[str], object] | None = None) -> Reply:
        """Answers a request, as JSON with `method` and `params`: `inspect`, `features`, `validate`,
        `contacts`, `render`, `export` or `describe`.
        """
    def names(self) -> list[str]: ...
    def fork_part(self, name: str) -> Part:
        """A fork of the part shown as `name`: edits to it never change the session's part."""
    def extras(self, run: Run) -> Reply:
        """The names of the run's parts, and their transfer file, without checking them."""

class Run:
    """The parts one run of a script showed."""
    def __init__(self) -> None: ...
    def show(self, part: Part, name: str | None = None, colour: Sequence[float | None] | None = None, group: str | None = None, solids: int | None = None, faint: bool = False, hidden: bool = False, highlight: Sequence[Face | Edge] | None = None, opaque: bool = False, sheets: int | None = None) -> None:
        """Marks a part as an output, with a name, a colour, a group to put it in when written
        together, and the numbers of solids and sheets it should have. Without a name it takes the
        part's own name, else `part`, `part_2` and so on. A part shown twice, or two parts with one
        name, is an error.
        """
    def set_display(self, display_json: str) -> None:
        """Sets the display options for this run from JSON. A later call replaces the earlier one."""
    def show_diff(self, diff: Diff, name: str | None = None) -> None:
        """Marks each region of a diff as an output, in red where removed, green where added and the
        usual colour where common, named `<name>/removed[0]` and so on. Without a name it is `diff`,
        `diff_2` and so on.
        """
    def show_clash(self, clash: Clash, name: str | None = None, colour: Sequence[float | None] | None = None) -> None:
        """Shows clash regions as `<name>[0]` and so on, grouped under `name`, defaulting to `clash`,
        `clash_2`, and so on. An empty clash shows no part.
        """
    def names(self) -> list[str]:
        """The names of the parts shown, in order."""
    def render(self, request: str, renderer: Renderer) -> Rendered:
        """Draws the shown parts from JSON. Without views, uses the display view, the section's two views,
        the sheet's four views, or iso.
        """
    def render_with_features(self, request: str, renderer: Renderer, holes: Hole | Sequence[Hole], walls: ThinWall | Sequence[ThinWall], order: str) -> Rendered:
        """Draws parts with local features. `order` is a JSON array of indices into holes followed by walls."""

class Rendered:
    """The images and information from a render request."""
    def views(self) -> list[RenderedView]: ...
    def sheet(self) -> bytes | None: ...
    def sheet_png(self) -> bytes:
        """Tiles the views as a PNG, or returns the sheet made during rendering."""
    def json(self) -> str:
        """The renderer, warnings, view labels and resolved render request as JSON."""

class RenderedView:
    """A named PNG image of one view."""
    def label(self) -> str: ...
    def png(self) -> bytes: ...

class Renderer:
    """What draws images of the session's parts."""
    @staticmethod
    def cpu() -> Renderer:
        """Draws on the CPU: shaded triangles and the parts' edges, without perspective."""
    @staticmethod
    def unavailable() -> Renderer:
        """Draws nothing: every image is reported unavailable."""
    def describe(self) -> str:
        """Which renderer this is, as JSON: `{"name": "golf_render"}`, or `{"name": "none"}` for
        `unavailable`.
        """

class Reply:
    """A reply: its JSON, `{"ok": ...}` or `{"error": ...}`, and the files it made, each named in the
    JSON.
    """
    def json(self) -> str: ...
    def outputs(self) -> list[Output]: ...
    def is_ok(self) -> bool: ...

class Output:
    """A file a reply made, and the name the reply's JSON gives it, such as `parts/plate.step`."""
    def name(self) -> str: ...
    def kind(self) -> str:
        """`step`, `stl`, `glb` or `png`."""
    def bytes(self) -> bytes: ...

def step_text(parts: Part | Sequence[Part], threads: ThreadOutput = ThreadOutput.Cosmetic) -> str:
    """The parts as one STEP file's text, each at its own place, named by its name or else `part<i>`,
    with their cosmetic threads as `threads` asks: notes on plain cylinders by default.
    """

def transfer_change(before: Part, after: Part, chord: float = 0.1, angle: float = 15.) -> bytes:
    """The delta between ordered part versions, or from a Boolean's exact left operand to its result."""

def apply_transfer_change(model: bytes, change: bytes) -> bytes:
    """A transfer file's bytes of a whole model with a change file applied."""

def import_stl(data: bytes, angle: float = 10.) -> Part:
    """A part of mesh faces from an STL file's bytes: triangles that meet at edges turning by less
    than `angle` degrees are one face.
    """

def diff(a: Part, b: Part, chord: float | None = None, angle: float = 15.0, method: str | None = None) -> Diff:
    """Where `b` differs from `a`, as `a.diff(b)` gives it."""

def trim_offsets(part: Part, curves: SketchCurve | Sequence[SketchCurve], chains: Chain | Sequence[Chain], distance: float) -> list[SketchCurve]:
    """The parts of the curves at least `distance` from every curve of the chains, chains of `part`:
    each curve is cut where it crosses itself or another and where it passes that distance from a
    chain, and the parts nearer a chain are left out. The curves are in the chains' plane's
    coordinates.
    """

def compare_assemblies_json(old: bytes, new: bytes, corrections: str | None = None, options: str | None = None) -> str:
    """The complete assembly comparison report as JSON, from the original STEP bytes."""

def import_stl_file(path: str, angle: float = 10.) -> Part:
    """`import_stl` of the file at the path."""

def record_operations() -> None:
    """Records calls on this thread that make a part or sketch or edit a part. Clears previous records."""

def take_operations() -> str:
    """The calls recorded since `record_operations`, as a JSON list of objects with `owner` (the class,
    or "" for a function), `name`, `args` (pairs of name and value), `file` and `line` of the
    Python code that called it, `millis`, `made` or `error`, and the parts it took (`inputs`) and
    made (`output`) as indexes into `recorded_parts`. Stops recording.
    """

def recorded_parts() -> list[Part]:
    """The parts that the operations `take_operations` gave last took and made, which their `inputs`
    and `output` index.
    """

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from pathlib import Path
from typing import Any

class Image:
    png: bytes
    views: list[str]
    renderer: dict[str, Any]
    warnings: list[str]
    resolved_render: dict[str, Any]
    def save(self, path: str | Path) -> Path: ...
    def _repr_png_(self) -> bytes: ...

def render(
    parts: Part | list[Part] | dict[str, Part] | Run,
    *,
    views: list[str | list[float]] | None = None,
    size: tuple[int, int] = (800, 600),
    sheet: bool | None = None,
    highlight: Sequence[Face | Edge | str] = (),
    faint: Sequence[str] = (),
    hidden: Sequence[str] = (),
    opaque: Sequence[str] = (),
    frame: Sequence[str] | None = None,
    frame_box: Sequence[float] | None = None,
    show_hidden_edges: bool = False,
    section: Any = None,
    section_ghost: bool = False,
    show_features: Sequence[Hole | ThinWall] = (),
    renderer: Renderer | None = None,
    path: str | Path | None = None,
) -> Image:
    """Draw parts as a PNG.

    Leave sheet unset to tile multiple views; sheet=False accepts only one view.
    """
    ...

def default_renderer() -> Renderer: ...
def set_default_renderer(renderer: Renderer | None) -> None: ...
