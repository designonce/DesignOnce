/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The threads `Part.thread`, `Part.tapped_hole` and `Part.threaded_rod` record or cut.

use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// The spec with the hand and starts asked for.
fn handed(spec: api::ThreadSpec, left_handed: bool, starts: u32) -> api::Result<api::ThreadSpec> {
    let spec = spec.with_starts(starts)?;
    Ok(match left_handed {
        true => spec.left_handed(),
        false => spec,
    })
}

/// A thread: a standard thread a designation names, or a groove of one's own drawn in the
/// plane through the axis. With no class, a standard thread has its standard's basic profile,
/// which an external and an internal thread of one spec share; a class moves its side's profile
/// away from the mating thread by its allowance. Each constructor takes `left_handed` and
/// `starts`, which `left_handed` and `with_starts` also give.
#[class(wraps = api::ThreadSpec)]
impl ThreadSpec {
    /// The thread a designation names: `"M6"`, `"M8x1-6g"`, `"1/4-20 UNC-2A"`, `"G1/2"`, `"Rp1/2"`,
    /// `"Tr20x8P4-LH"`. A size or pitch its standard does not list is refused.
    fn named(
        designation: String,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        handed(api::ThreadSpec::named(&designation)?, left_handed, starts)
    }

    /// The ISO metric thread of `diameter` and `pitch`, a size ISO 261 lists.
    fn metric(
        diameter: f64,
        pitch: f64,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        handed(
            api::ThreadSpec::metric(diameter, pitch)?,
            left_handed,
            starts,
        )
    }

    /// The ISO metric coarse thread of `diameter`.
    fn metric_coarse(
        diameter: f64,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        handed(
            api::ThreadSpec::metric_coarse(diameter)?,
            left_handed,
            starts,
        )
    }

    /// The unified inch thread of `diameter_inches` and `threads_per_inch`, a size ASME B1.1 lists.
    fn unified(
        diameter_inches: f64,
        threads_per_inch: f64,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        let spec = api::ThreadSpec::unified(diameter_inches, threads_per_inch)?;
        handed(spec, left_handed, starts)
    }

    /// The ISO metric trapezoidal thread of `diameter` and `pitch`, a size ISO 2902 lists.
    fn trapezoidal(
        diameter: f64,
        pitch: f64,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        handed(
            api::ThreadSpec::trapezoidal(diameter, pitch)?,
            left_handed,
            starts,
        )
    }

    /// A thread of the ISO metric form at any `diameter` and `pitch`, with no tolerance.
    fn iso_form(
        diameter: f64,
        pitch: f64,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        handed(
            api::ThreadSpec::iso_form(diameter, pitch)?,
            left_handed,
            starts,
        )
    }

    /// A groove of one's own: the chain `groove` of `part`, x its depth into the material and y
    /// along the axis, from a point at x = 0 to another at x = 0, never above x = 0 and narrower
    /// along y than `pitch`. A line at x = 0 closes it.
    fn custom(
        part: &api::Part,
        groove: &api::Chain,
        pitch: f64,
        #[bind(default = false)] left_handed: bool,
        #[bind(default = 1)] starts: u32,
    ) -> api::Result<api::ThreadSpec> {
        let spec = api::ThreadSpec::custom(&groove.chain(part)?, pitch)?;
        handed(spec, left_handed, starts)
    }

    /// The same thread, left-handed.
    fn left_handed(&self) -> api::ThreadSpec {
        self.clone().left_handed()
    }

    /// The same thread with `starts` starts, its lead `starts` pitches. Pipe threads have one.
    fn with_starts(&self, starts: u32) -> api::Result<api::ThreadSpec> {
        self.clone().with_starts(starts)
    }

    /// The same thread with the class `name`, such as `"6g"`, `"6H"`, `"2A"` or `"A"`.
    fn with_class(&self, name: String) -> api::Result<api::ThreadSpec> {
        self.clone().with_class(&name)
    }

    /// The same thread with its profile moved away from the mating thread by `on_diameter`
    /// millimetres on the diameter, in place of its class's allowance: for printed parts.
    fn with_allowance(&self, on_diameter: f64) -> api::Result<api::ThreadSpec> {
        self.clone().with_allowance(on_diameter)
    }

    /// The same custom groove on a cone `angle` degrees from the axis, narrowing from the end the
    /// thread starts at where `angle` is positive, as `Part.cut_thread` cuts it: its outline
    /// turned by the angle, so that it closes along the cone.
    fn with_taper(&self, angle: f64) -> api::Result<api::ThreadSpec> {
        self.clone().with_taper(angle)
    }

    /// Its designation, such as `"M6x1-6g"`; none for a custom groove.
    fn designation(&self) -> Option<String> {
        self.designation()
    }

    /// The distance between neighbouring ridges, in millimetres.
    fn pitch(&self) -> f64 {
        self.pitch()
    }

    fn starts(&self) -> u32 {
        self.starts()
    }

    /// How far a turn advances it: the pitch times the starts.
    fn lead(&self) -> f64 {
        self.lead()
    }

    fn hand(&self) -> api::ThreadHand {
        self.hand()
    }

    /// The side its class or designation names: none where neither names one.
    fn side(&self) -> Option<api::ThreadSide> {
        self.side()
    }

    /// The side's major diameter in millimetres, its class's allowance taken; none for a custom
    /// groove.
    fn major_diameter(&self, side: api::ThreadSide) -> Option<f64> {
        self.major_diameter(side)
    }

    fn pitch_diameter(&self, side: api::ThreadSide) -> Option<f64> {
        self.pitch_diameter(side)
    }

    fn minor_diameter(&self, side: api::ThreadSide) -> Option<f64> {
        self.minor_diameter(side)
    }

    /// The diameter of the clearance hole for a bolt of this thread, in millimetres: ISO 273's
    /// for an ISO metric thread (JIS B 1001's class 4 for `ExtraCoarse`), ASME B18.2.8's for a
    /// unified one. Other threads raise `InvalidArgumentError`, as do `ExtraCoarse` for a unified
    /// thread and a size the standard does not list, naming the nearest sizes it lists.
    fn clearance_diameter(
        &self,
        #[bind(default = api::ClearanceFit::Medium)] fit: api::ClearanceFit,
    ) -> api::Result<f64> {
        self.clearance_diameter(fit)
    }

    /// The diameter of the drill for tapping the thread, in millimetres: ISO 2306's for an ISO
    /// metric thread, and the common drill for a UNC or UNF thread to 1 inch. Other threads, and
    /// threads of more than one start, raise `InvalidArgumentError`.
    fn tap_drill_diameter(&self) -> api::Result<f64> {
        self.tap_drill_diameter()
    }

    /// The designations of the series' sizes.
    fn listed(series: api::ThreadSeries) -> Vec<String> {
        api::ThreadSpec::listed(series)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "ThreadSpec({})",
            self.designation()
                .unwrap_or_else(|| "a custom groove".to_owned())
        )
    }
}

/// How a thread ends: `Through` at full depth to the end, on through a chamfer or a fillet into
/// the air at an open end, on over a pointed end's cone with its depth falling to nothing at the
/// point, and square elsewhere; `RunOut` rising out of the face over its last
/// pitch; `Chamfer` as `Through`, with the open end chamfered when the thread is recorded, or
/// keeping its own chamfer.
#[enumeration(wraps = api::ThreadEnd)]
pub enum ThreadEnd {
    Through,
    RunOut,
    Chamfer,
}

/// The side of a thread: `External` outside a shaft, `Internal` inside a hole.
#[enumeration(wraps = api::ThreadSide)]
pub enum ThreadSide {
    External,
    Internal,
}

/// Which way a thread turns: `Right` advances when turned clockwise.
#[enumeration(wraps = api::ThreadHand)]
pub enum ThreadHand {
    Right,
    Left,
}

/// A family of standard threads, whose sizes `ThreadSpec.listed` gives.
#[enumeration(wraps = api::ThreadSeries)]
pub enum ThreadSeries {
    Metric,
    Unified,
    ParallelPipe,
    TaperPipe,
    Npt,
    Trapezoidal,
}

/// A thread a part records on a plain cylinder, or a taper thread on a plain cone, and does not
/// model, as `Part.thread`,
/// `Part.tapped_hole` and `Part.threaded_rod` make it. The part's mass, meshes and images leave
/// out its groove; `Part.model_threads` cuts it. An edit keeps the thread while it keeps some of
/// its faces on its cylinder. Two threads are equal when they are the same entity of the same
/// part.
#[class(wraps = api::CosmeticThread, list, identity_copy, eq, hash)]
impl CosmeticThread {
    /// Its id, such as `Thread(2v1)`.
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change
    /// `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// an edit removed it or `model_threads` cut it.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::CosmeticThread>> {
        self.resolve(part)
    }

    /// The thread it records, with its class.
    fn spec(&self, part: &api::Part) -> api::Result<api::ThreadSpec> {
        self.spec(part)
    }

    /// Outside a shaft or inside a hole.
    fn side(&self, part: &api::Part) -> api::Result<api::ThreadSide> {
        self.side(part)
    }

    /// The faces of its cylinder.
    fn faces(&self, part: &api::Part) -> api::Result<Vec<api::Face>> {
        self.faces(part)
    }

    /// Its axis, through the point it was placed from and pointing the way it runs.
    fn axis(&self, part: &api::Part) -> api::Result<api::Axis> {
        self.axis(part)
    }

    /// From where to where along its axis it runs, in millimetres: as it was placed, cut short
    /// where its cylinder now ends sooner.
    fn band(&self, part: &api::Part) -> api::Result<(f64, f64)> {
        self.band(part).map(|[from, to]| (from, to))
    }

    /// How far along its axis it runs, in millimetres.
    fn length(&self, part: &api::Part) -> api::Result<f64> {
        self.length(part)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }
}

/// How closely a clearance hole fits its bolt. The thread gives the standard: ISO 273's fine,
/// medium and coarse holes for a metric bolt, ASME B18.2.8's close, normal and loose holes for a
/// unified bolt. `ExtraCoarse` is JIS B 1001's class 4, mainly for cast-in holes, for metric bolts
/// from M4 to M39 (not M7); unified bolts have none. JIS B 1001's classes 1 to 3 are ISO 273's.
#[enumeration(wraps = api::ClearanceFit)]
pub enum ClearanceFit {
    Fine,
    Medium,
    Coarse,
    ExtraCoarse,
}

/// How an exported file gives a part's cosmetic threads: `Cosmetic` keeps the cylinders plain,
/// and a STEP file notes each thread on its faces, which golf reads back as a thread, with circles
/// at its ends at the other diameter for other programs; `Modelled` cuts each groove, as
/// `Part.with_threads_modelled` does.
#[enumeration(wraps = api::ThreadOutput)]
pub enum ThreadOutput {
    Cosmetic,
    Modelled,
}

/// What a found thread is: `Modelled` in the part's faces, or `Cosmetic`, a thread the part
/// records on a plain cylinder.
#[enumeration(wraps = api::ThreadKind)]
pub enum ThreadKind {
    Modelled,
    Cosmetic,
}
