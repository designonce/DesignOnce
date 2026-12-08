# Using golf_simulation

This guide is for developers working on golf in its repository. It covers the parts of
`golf_simulation` the [README](README.md) leaves out, and the Cinema JS and Buck tools around it.

## Assembly procedures

Add the parts at their starting locations. Supply the ordered insertion moves and required
clearances:

```rust
use golf::modelling_api::{Location, Part};
use golf_simulation::physics::{Body, Insertion, Simulation};

let mut assembly = Simulation::default();
assembly.add_part("fixture", &fixture, Body::Fixed, Location::IDENTITY)?;
assembly.add_part("pin", &pin, Body::Fixed, Location::translation(0., 0., 50.)?)?;
let report = assembly.check_assembly(&[
    Insertion {
        part: "pin".into(),
        displacement_mm: [0., 0., -40.],
        clearance_mm: 0.2,
    },
])?;
report.check_clear()?;
```

A blocked procedure reports the step, moving part, obstacle, and fraction of the move before
contact. Completed moves affect subsequent steps. The check leaves the simulation unchanged.

## Joints and motion

Create a fixed base and a dynamic arm. Define a hinge with a golf axis and angular limits. Command
its target angle with a torque limit, then check the motion:

```rust
robot.add_joint("shoulder", "base", "arm", Joint::Revolute {
    axis: Axis::Z,
    limits_degrees: [-90., 90.],
})?;
robot.drive_joint("shoulder", 60., Motor::new(10.))?;
let motion = robot.run_for(2.)?;
motion.check_joint_position("shoulder", 60., 0.1)?;
motion.check_no_collisions()?;
```

Prismatic joints use the same workflow with linear limits and targets in millimetres. Motor effort
limits use N m for hinges and N for sliders. `Motor` also exposes response frequency and damping
ratio. Joint axes use world coordinates at creation. The initial relative placement defines the zero
position. Hinge limits stay inside -180 to 180 degrees.

Run the complete robot-arm example:

```sh
buck2 run oss//golf_simulation:example-robot_arm
```

The example builds a 330 mm SCARA robot with a vertical carriage, two rounded links, a rotary wrist,
and two gripper fingers. The arm takes a box from a stand, lifts it, moves it, and releases it onto
the floor. Contact with the fingers holds the box during transfer. Gravity and contact with the
floor determine its motion after release.

Each phase reports collisions and missed joint targets on stderr. These diagnostics do not stop the
simulation or prevent JSON export. The viewer lists collision events and can seek to their recorded
times. The wrist motor stops at its travel limit when the requested orientation exceeds that limit.

Moving parts use conservative convex hulls. Masses and motor limits are illustrative. The Python
example builds the same mechanism and follows the same sequence.

## CinemaJS playback

Export a motion recording with `simulation.motion_recording(&report)?`. For assembly playback, use
`simulation.assembly_recording(&report, seconds_per_step)?`. Both return JSON with source CAD
geometry, poses, and collision or obstruction markers.

Run the browser demo:

```sh
buck2 run oss//cinema_js:serve
```

Open `http://127.0.0.1:8080/simulation.html`. The page loads a real robot-arm simulation. Use Play,
Pause, the time slider, or the speed selector. Open another recording with the file picker.

The inspector shows joint positions, targets, limits, connections, motor settings, motor forces, and
motor torques. Select a joint to highlight its connected parts and plot its history. Select a part
to inspect its mass and pose, hide it, or isolate it. Step through frames or select an event to seek
to its time.

Motor loads are signed along the positive joint axis and sampled from the final solver substep. They
do not represent peak loads across the frame. Constraint reaction loads are not exported. Initial
loads are absent before the first step. Motor targets and load samples remain at the preceding
recorded frame during interpolated playback.

To use a recording in your own page:

```js
import { createViewer, loadSimulation, createSimulationInspector } from './cinema.js';

const viewer = createViewer(document.querySelector('#viewer'), { preloadKernel: false });
const recording = await (await fetch('./motion.json')).json();
const playback = await loadSimulation(viewer, recording);
const inspector = createSimulationInspector(document.querySelector('#inspector'), playback, { viewer });
viewer.camera.fit();
playback.play();
// playback.pause(); playback.seek(0.5);
// inspector.dispose(); await playback.dispose(); viewer.dispose();
```

`playback.models` maps part names to CinemaJS models for styling. `playback.frame` contains the
current poses and preceding recorded joint readings. `playback.events` lists collision or
obstruction times and part names. `playback.onChange(callback)` returns a function that removes the
listener. `dispose()` stops playback and removes its models. Dispose playback before disposing its
viewer.

Playback interpolates translations and quaternion rotations between recorded frames. Interpolated
poses do not add collision checks. Assembly durations describe presentation timing, not physical
motion. Motion recordings retain simulation time, including a nonzero start time after an earlier
run.

The version 1 format stores each part as a base64 golf transfer file in its original CAD
coordinates. Frames contain `time_seconds`, named `position_mm` and `rotation_xyzw` values, and
joint readings. Events contain `time_seconds`, affected `parts`, and a message. Geometry is stored
once per part. Optional metadata includes body masses, joint connections and limits, and simulation
settings. Joint samples include motor commands, anchor locations, axes, and measured loads. The
inspector accepts older recordings and marks missing values as “Not recorded”.

## Python

The existing `golf_py` extension includes the simulation classes and generated type stubs. No
separate package or Rapier knowledge is required.

```python
from golf_py import Axis, Location, Part, Simulation, SimulationBody, SimulationJoint, SimulationMotor

robot = Simulation()
robot.add_part("base", Part.cuboid(5, 5, 5), SimulationBody.fixed())
robot.add_part("arm", Part.cuboid(80, 5, 5), SimulationBody.dynamic(0.2), Location.translation(50, 0, 0))
robot.add_joint("shoulder", "base", "arm", SimulationJoint.revolute(Axis.Z, -90, 90))
robot.drive_joint("shoulder", 60, SimulationMotor(10))
motion = robot.run_for(2)
motion.check_joint_position("shoulder", 60, 0.1)
motion.check_no_collisions()

from pathlib import Path
Path("motion.json").write_text(robot.motion_recording(motion))
```

Run the bundled Python example:

```sh
buck2 run oss//golf_simulation:example-robot_arm_python > motion.json
```

Open `motion.json` in the browser demo. The Rust example exports the same format. For assembly
tests, pass a list of `SimulationInsertion(name, displacement_mm, clearance_mm)` to
`check_assembly`. `AssemblyReport.check_clear()` raises an error if an insertion is blocked.

Use `SimulationSettings` for gravity, timestep, mesh tolerance, and contact tolerance.
`SimulationJoint.prismatic` uses millimetres. `SimulationMotor` accepts effort, response frequency,
and damping ratio. `add_part` accepts `collision_shape="automatic"`, `"convex_decomposition"`, or
`"convex_hull"`. Report methods expose frames, poses, joint readings, collisions, and assembly
obstructions. Errors use the existing `InvalidArgumentError`, `NotFoundError`, `UnsupportedError`,
and `FailedError` classes.

## System recordings

A run of a system model (`golf_simulation::system`, `golf_py.system`) exports as one JSON file that
a page reads to play the run back: `Run::export(ExportSpec)` in Rust,
`Run.export(path=None, parts=(), bodies=(), views=None, precision=None, compact=True)` in Python.
The file has `format` (`"golf-system-recording"`), `version` (2), the model's `metadata` (with
`groups`), the `recording`, the `monitors` and the `energy` at export, the `parts`, the `bodies` and
the `views`.

The recording has the record `interval` (the timestep if no record spec is set), the run's
`timestep`, and `end_time`, the run's time at export, all in s. The final interval's span ends at
`end_time`. Each series is a list of `segments` of consecutive intervals:
`{start, min, max, last, min_step, max_step}`, with value k of each list for interval `start + k`. A
new segment starts only after an interval with no sample. The minimum's time is
`(start + k)·interval + min_step[k]·timestep`, to the nearest step; likewise for the maximum. `last`
is the value at the interval's last sample. Series are for display: record a variable at full rate
for its exact values and times. `precision` rounds the recorded values to that many significant
figures, and the full-rate times and `end_time` to the run's time resolution.
`System.record(..., full_rate=..., windows=[(t0, t1), ...])` records the full-rate variables only
inside the windows; `full_rate_times` lists the times of those samples and `full_rate_windows` the
windows (empty when full rate covers the run). A variable named twice in `record` is recorded once.

Version 2 compresses numeric columns without discarding samples or changing values. Each column
contains a plain array or an object with a `blocks` array. Each block contains at most 1024 values:

- A numeric array stores values directly.
- `{count, value}` repeats one value.
- `{exponent, first, deltas}` stores decimal coefficients. Add each delta to the previous
  coefficient, then parse the coefficient followed by `e` and the exponent as a decimal number.

The exponent is between −324 and 308. Each coefficient has absolute value at most `2^52 - 1`. The
encoder checks exact floating-point reconstruction before using decimal blocks. It keeps raw arrays
when the block representation needs more JSON bytes. Gzip can further compress either format.
Compression follows any requested `precision` rounding and adds no further loss. Events, extrema,
monitor results and sample times retain their recorded meaning. `run.recording()` still returns
plain arrays.

For an older viewer, pass `compact=False` to write version 1. Current Cinema JS reads both versions.
To convert an existing JSON recording, run:

```sh
buck2 run oss//golf_simulation/crates/golf_simulation_system:example-compact_recording < old.json > compact.json
```

Playback uses elapsed wall time. At speed 1, a ten-second recording takes ten seconds, independent
of its sample count. A delayed refresh displays the current state and skips intermediate states.
Plots retain all recorded samples and interval extrema, regardless of playback refresh rate. The
loader currently fetches and decodes the complete file; block encoding does not provide network
streaming.

A part carries its transfer file as base64 text in `transfer`, or a URL relative to the file in
`transfer_url`; exactly one of the two. A body moves a part by recorded variables. Each motion
translates along or rotates about an axis in the parent body's frame by (value − `offset`) ·
`scale`, in mm or rad. In Python, `Motion.translate` takes a variable in m (scale 1000) and
`Motion.rotate` one in rad (scale 1); other units are an error.

`views` holds hints for the page. `scopes` (`Scope`) plot `variables`, or `series` (`ScopeSeries`
with a label, a `"solid"` or `"dashed"` style and a CSS colour such as `light-dark(#000, #fff)` or
`var(--x)`), with `limits` (`Limit`) as horizontal lines in the scope's unit. `measures` show
monitors with limits. `traces` (`Trace`) draw the path of a point fixed in a body's part.
`exaggeration` (`Exaggeration`) names body motions that the page can scale, up to a factor, to make
small movements visible. At factor k a motion shows `about` + (value − `about`) · k, then applies
its own offset and scale. `about` (0 by default) is in each motion's variable unit, for example a
spring's rest position; the offset only places the part.

Export checks that each part has one source, that each body names a part, that each parent is an
earlier body, that each motion and scope reads a recorded variable, that each colour is text without
`;`, `{` or `}`, that each measure reads a monitor, and that each trace and exaggeration names a
body and its motions.

A monitor without a unit reports in the unit of the variable it reads when its expression is that
variable, its negation or its absolute value; otherwise in SI units.

```sh
python3 examples/system/arm_slider.py arm_slider.json
```

writes the file of a turntable arm with a slider on it;
`cinema_js/tests/fixtures/system_recording_v1.json` preserves its version 1 output.
