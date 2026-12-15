/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The threads `Part.thread`, `Part.tapped_hole` and `Part.threaded_rod` cut.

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

/// A thread to cut: a standard thread a designation names, or a groove of one's own drawn in the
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
    /// thread starts at where `angle` is positive. Taper threads are not cut yet.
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
/// the air at an open end and square elsewhere; `RunOut` rising out of the face over its last
/// pitch; `Chamfer` as `Through` after the open end is chamfered, or keeping its own chamfer.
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
