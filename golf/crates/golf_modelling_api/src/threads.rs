/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Threads cut into a part's cylinders: standard threads named by their designation, and grooves
//! of the caller's own.

use std::collections::HashSet;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_threads::Form;
pub use golf_threads::Hand;
pub use golf_threads::Series as ThreadSeries;
pub use golf_threads::Side as ThreadSide;
use golf_threads::Spec;
use golf_threads::ThreadError;
use golf_threads::WHITWORTH_RADIUS;

use crate::Axis;
use crate::Chain;
use crate::CurveKind;
use crate::EntityId;
use crate::Keep;
use crate::Location;
use crate::ModelError;
use crate::ModellingEdge;
use crate::ModellingFace;
use crate::Part;
use crate::Plane;
use crate::Result;
use crate::Sketch;
use crate::SketchCurve;
use crate::SurfaceKind;
use crate::placement::ANGULAR_TOLERANCE;
use crate::sketch::JOIN;
use crate::sketch::positive;

/// How much of the height of a Whitworth form's round crest is cut flat, as a share of it. A crest
/// round reaches the crest diameter only along a line, so a cylinder there only touches it; cut
/// halfway down, the crest diameter is still within ISO 228-1's tolerance of it.
const ROUND_CREST_CUT: f64 = 0.5;

/// How far past the cylinder and the faces past its open ends, as a share of the pitch, the tools
/// reach, so that none ends on one of the part's faces. A design value, not a rounding bound.
const CLEAR: f64 = 0.5;

/// How much deeper than the groove a [`ThreadEnd::Chamfer`] chamfers, as a share of the pitch.
const CHAMFER_PAST_GROOVE: f64 = 0.1;

/// The most steps that find where a face past an end crosses a line along the axis. Each step
/// projects onto the face; for a cone or a torus about the axis, the steps close in on the
/// crossing at a fixed rate unless the face is nearly along the axis.
const CROSSING_STEPS: usize = 64;

/// A thread to cut: a standard thread a designation names, or a groove of the caller's own drawn
/// in the plane through the axis.
///
/// With no class, a standard thread has its standard's basic profile, which an external and an
/// internal thread of the same spec share. A class moves its side's profile away from the mating
/// thread by its allowance, the class's maximum-material profile.
///
/// # Examples
///
/// ```
/// use golf_modelling_api::ThreadSide;
/// use golf_modelling_api::ThreadSpec;
///
/// let m6 = ThreadSpec::named("M6")?;
/// assert_eq!(m6.pitch(), 1.);
/// assert_eq!(m6.major_diameter(ThreadSide::External), Some(6.));
/// assert_eq!(m6.designation().as_deref(), Some("M6"));
/// let lead_screw = ThreadSpec::named("Tr20x4")?.with_starts(2)?.left_handed();
/// assert_eq!(lead_screw.lead(), 8.);
/// # Ok::<(), golf_modelling_api::ModelError>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadSpec(Groove);

#[derive(Clone, Debug, PartialEq)]
enum Groove {
    Standard(Spec),
    Custom(Custom),
}

#[derive(Clone, Debug, PartialEq)]
struct Custom {
    /// The groove's closed outline, x the depth into the material and y along the axis, closed
    /// along depth 0, its middle along the axis at y = 0.
    outline: Vec<SketchCurve>,
    pitch: f64,
    starts: u32,
    hand: Hand,
    /// The half angle of the cone the thread lies on, in degrees.
    taper: f64,
}

/// A [`ThreadSpec`], or a designation such as `"M6x1"` that [`ThreadSpec::named`] reads.
pub trait IntoThreadSpec {
    /// The spec.
    ///
    /// # Errors
    ///
    /// The errors of [`ThreadSpec::named`] for a designation.
    fn into_thread_spec(self) -> Result<ThreadSpec>;
}

impl IntoThreadSpec for ThreadSpec {
    fn into_thread_spec(self) -> Result<ThreadSpec> {
        Ok(self)
    }
}

impl IntoThreadSpec for &ThreadSpec {
    fn into_thread_spec(self) -> Result<ThreadSpec> {
        Ok(self.clone())
    }
}

impl IntoThreadSpec for &str {
    fn into_thread_spec(self) -> Result<ThreadSpec> {
        ThreadSpec::named(self)
    }
}

impl IntoThreadSpec for String {
    fn into_thread_spec(self) -> Result<ThreadSpec> {
        ThreadSpec::named(&self)
    }
}

impl IntoThreadSpec for &String {
    fn into_thread_spec(self) -> Result<ThreadSpec> {
        ThreadSpec::named(self)
    }
}

impl std::str::FromStr for ThreadSpec {
    type Err = ModelError;

    fn from_str(text: &str) -> Result<Self> {
        ThreadSpec::named(text)
    }
}

fn refused(operation: &'static str) -> impl Fn(ThreadError) -> ModelError {
    move |error| ModelError::invalid(operation, error.to_string())
}

impl ThreadSpec {
    /// The standard thread a designation names: `"M6"`, `"M8x1-6g"`, `"1/4-20 UNC"`,
    /// `"#10-32 UNF-2B"`, `"G1/2"`, `"Rc1/2"`, `"1/2-14 NPT"` or `"Tr20x8P4-LH"`, as
    /// [`golf_threads::Designation::parse`] reads it.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the text is no designation,
    /// or names a size, pitch or class its standard does not list; the message names the nearest
    /// ones it does.
    pub fn named(designation: &str) -> Result<Self> {
        Spec::named(designation)
            .map(|spec| Self(Groove::Standard(spec)))
            .map_err(refused("named"))
    }

    /// An ISO metric thread of a diameter and pitch that ISO 261 lists, in millimetres.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where ISO 261 does not list the
    /// size.
    pub fn metric(diameter: f64, pitch: f64) -> Result<Self> {
        Spec::metric(diameter, pitch)
            .map(|spec| Self(Groove::Standard(spec)))
            .map_err(refused("metric"))
    }

    /// An ISO metric thread of a diameter ISO 261 lists, in millimetres, with its coarse pitch.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where ISO 261 does not list the
    /// diameter.
    pub fn metric_coarse(diameter: f64) -> Result<Self> {
        Spec::metric_coarse(diameter)
            .map(|spec| Self(Groove::Standard(spec)))
            .map_err(refused("metric_coarse"))
    }

    /// A unified thread of a diameter in inches and threads per inch that ASME B1.1 lists.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where ASME B1.1 does not list the
    /// size.
    pub fn unified(diameter_inches: f64, threads_per_inch: f64) -> Result<Self> {
        Spec::unified(diameter_inches, threads_per_inch)
            .map(|spec| Self(Groove::Standard(spec)))
            .map_err(refused("unified"))
    }

    /// An ISO metric trapezoidal thread of a diameter and pitch that ISO 2902 lists, in
    /// millimetres.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the size is not listed.
    pub fn trapezoidal(diameter: f64, pitch: f64) -> Result<Self> {
        Spec::trapezoidal(diameter, pitch)
            .map(|spec| Self(Groove::Standard(spec)))
            .map_err(refused("trapezoidal"))
    }

    /// The ISO 68-1 profile at any diameter and pitch, in millimetres, listed or not, as camera
    /// and filter threads are.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the diameter or pitch is not
    /// positive and finite, or the pitch leaves no minor diameter.
    pub fn iso_form(diameter: f64, pitch: f64) -> Result<Self> {
        Spec::iso_form(diameter, pitch)
            .map(|spec| Self(Groove::Standard(spec)))
            .map_err(refused("iso_form"))
    }

    /// A groove of the caller's own, `pitch` millimetres apart. The chain is drawn with x the
    /// depth into the material from the cylinder's face and y the distance along the axis. It
    /// starts and ends at depth 0 and stays below the face between; golf closes it along the face.
    /// The same chain cuts an outside or an inside thread.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the pitch is not positive and
    /// finite, the chain does not start and end at depth 0, goes above the face, reaches no depth,
    /// or is as wide along the axis as the pitch or wider.
    pub fn custom(groove: &Chain, pitch: f64) -> Result<Self> {
        let operation = "custom";
        positive(operation, &[pitch])?;
        let curves = groove.curves()?;
        let [start, end] = groove
            .ends()
            .ok_or_else(|| ModelError::invalid(operation, "the groove has no curves"))?;
        if start.x.abs() > JOIN || end.x.abs() > JOIN {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "the groove must start and end at depth 0, on the face; it starts at depth {} \
                     and ends at depth {}",
                    mm(start.x),
                    mm(end.x)
                ),
            ));
        }
        let (shallowest, deepest) = extent(&curves, Vector2::X);
        if shallowest < -JOIN {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "the groove goes {} above the face; it must stay at depth 0 or below",
                    mm(-shallowest)
                ),
            ));
        }
        if deepest <= JOIN {
            return Err(ModelError::invalid(operation, "the groove has no depth"));
        }
        let (low, high) = extent(&curves, Vector2::Y);
        if high - low >= pitch {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "the groove is {} wide along the axis and the pitch is {}: the turns would \
                     overlap",
                    mm(high - low),
                    mm(pitch)
                ),
            ));
        }
        let closing = SketchCurve::Line {
            start: end,
            end: start,
        };
        let outline = Sketch::from_curves(&[curves, vec![closing]].concat())?
            .translated(0., -(low + high) / 2.)?
            .curves()?;
        Ok(Self(Groove::Custom(Custom {
            outline,
            pitch,
            starts: 1,
            hand: Hand::Right,
            taper: 0.,
        })))
    }

    /// The same thread, left-handed.
    pub fn left_handed(self) -> Self {
        match self.0 {
            Groove::Standard(spec) => Self(Groove::Standard(spec.left_handed())),
            Groove::Custom(custom) => Self(Groove::Custom(Custom {
                hand: Hand::Left,
                ..custom
            })),
        }
    }

    /// The same thread with a number of starts: its lead is that many pitches.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `starts` is 0, or the thread
    /// is a pipe thread, which has one start.
    pub fn with_starts(self, starts: u32) -> Result<Self> {
        match self.0 {
            Groove::Standard(spec) => spec
                .with_starts(starts)
                .map(|spec| Self(Groove::Standard(spec)))
                .map_err(refused("with_starts")),
            Groove::Custom(custom) if starts > 0 => {
                Ok(Self(Groove::Custom(Custom { starts, ..custom })))
            }
            Groove::Custom(_) => Err(ModelError::invalid(
                "with_starts",
                "a thread has 1 start or more, not 0",
            )),
        }
    }

    /// The same thread with a class of its series, such as `6g`, `6H`, `2A` or `A`.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the class is not one of the
    /// series' classes, its standard gives no tolerance for it at this size, or the thread is a
    /// custom groove.
    pub fn with_class(self, class: &str) -> Result<Self> {
        match self.0 {
            Groove::Standard(spec) => spec
                .with_class(class)
                .map(|spec| Self(Groove::Standard(spec)))
                .map_err(refused("with_class")),
            Groove::Custom(_) => Err(ModelError::invalid(
                "with_class",
                "a custom groove has no classes",
            )),
        }
    }

    /// The same thread with its profile moved away from the mating thread by `on_diameter`
    /// millimetres on the diameter, in place of the class's allowance: for printed parts.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `on_diameter` is negative or
    /// not finite, or the thread is a custom groove, whose depth is the caller's.
    pub fn with_allowance(self, on_diameter: f64) -> Result<Self> {
        match self.0 {
            Groove::Standard(spec) => spec
                .with_allowance(on_diameter)
                .map(|spec| Self(Groove::Standard(spec)))
                .map_err(refused("with_allowance")),
            Groove::Custom(_) => Err(ModelError::invalid(
                "with_allowance",
                "a custom groove's depth is drawn; it takes no allowance",
            )),
        }
    }

    /// A custom groove on a cone `angle` degrees from the axis, narrowing from the end the thread
    /// starts at where `angle` is positive.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the angle is not finite and
    /// under 45 degrees either way, or the thread is a standard one, whose taper is its standard's.
    pub fn with_taper(self, angle: f64) -> Result<Self> {
        match self.0 {
            Groove::Custom(custom) if angle.is_finite() && angle.abs() < 45. => {
                Ok(Self(Groove::Custom(Custom {
                    taper: angle,
                    ..custom
                })))
            }
            Groove::Custom(_) => Err(ModelError::invalid(
                "with_taper",
                format!("the taper must be finite and under 45 degrees either way, not {angle}"),
            )),
            Groove::Standard(_) => Err(ModelError::invalid(
                "with_taper",
                "a standard thread's taper is its standard's",
            )),
        }
    }

    /// The designation of a standard thread, with its class, starts and hand, as `"M6x1"` or
    /// `"1/4-20 UNC-2A"`; `None` for a custom groove and [`iso_form`](Self::iso_form).
    pub fn designation(&self) -> Option<String> {
        match &self.0 {
            Groove::Standard(spec) => spec.designation().map(|d| d.to_string()),
            Groove::Custom(_) => None,
        }
    }

    /// The distance between neighbouring ridges along the axis, in millimetres.
    pub fn pitch(&self) -> f64 {
        match &self.0 {
            Groove::Standard(spec) => spec.pitch(),
            Groove::Custom(custom) => custom.pitch,
        }
    }

    /// The number of ridges that wind side by side.
    pub fn starts(&self) -> u32 {
        match &self.0 {
            Groove::Standard(spec) => spec.starts(),
            Groove::Custom(custom) => custom.starts,
        }
    }

    /// The distance the thread advances in one turn, in millimetres: the pitch times the starts.
    pub fn lead(&self) -> f64 {
        self.pitch() * f64::from(self.starts())
    }

    /// Which way the thread turns as it advances.
    pub fn hand(&self) -> Hand {
        match &self.0 {
            Groove::Standard(spec) => spec.hand(),
            Groove::Custom(custom) => custom.hand,
        }
    }

    /// The side the spec names, by its class (`6g` is external) or its letters (`Rc` is
    /// internal); `None` where it names neither.
    pub fn side(&self) -> Option<ThreadSide> {
        match &self.0 {
            Groove::Standard(spec) => spec.side(),
            Groove::Custom(_) => None,
        }
    }

    /// The major diameter of one side's thread, in millimetres, with its allowance; `None` for a
    /// custom groove, whose depth is measured from the face it is cut into. A taper thread's is at
    /// its gauge plane.
    pub fn major_diameter(&self, side: ThreadSide) -> Option<f64> {
        self.standard().map(|spec| spec.diameters(side).major)
    }

    /// The pitch diameter of one side's thread, in millimetres, as
    /// [`major_diameter`](Self::major_diameter).
    pub fn pitch_diameter(&self, side: ThreadSide) -> Option<f64> {
        self.standard().map(|spec| spec.diameters(side).pitch)
    }

    /// The minor diameter of one side's thread, in millimetres, as
    /// [`major_diameter`](Self::major_diameter).
    pub fn minor_diameter(&self, side: ThreadSide) -> Option<f64> {
        self.standard().map(|spec| spec.diameters(side).minor)
    }

    /// Every designation of a series, in size order.
    pub fn listed(series: ThreadSeries) -> Vec<String> {
        golf_threads::Designation::listed(series)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    fn standard(&self) -> Option<&Spec> {
        match &self.0 {
            Groove::Standard(spec) => Some(spec),
            Groove::Custom(_) => None,
        }
    }

    /// The spec as named in messages.
    fn name(&self) -> String {
        match &self.0 {
            Groove::Standard(spec) => spec.designation().map_or_else(
                || {
                    let d = spec.basic_diameters(ThreadSide::External);
                    format!("the ISO form {}x{}", mm(d.major), mm(spec.pitch()))
                },
                |d| d.to_string(),
            ),
            Groove::Custom(_) => "the custom groove".to_owned(),
        }
    }

    fn is_taper(&self) -> bool {
        match &self.0 {
            Groove::Standard(spec) => spec.taper().is_some(),
            Groove::Custom(custom) => custom.taper != 0.,
        }
    }
}

/// How a thread ends, at the end it starts from and at its far end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadEnd {
    /// The groove runs at full depth to the end. At an open end of the cylinder it runs on
    /// through the faces past the end, a chamfer or a fillet, into the air; elsewhere it stops
    /// square to the axis, in a plane.
    Through,
    /// The groove rises out of the face over the last pitch of the thread's length, outside a
    /// shaft or inside a hole.
    RunOut,
    /// [`Through`](Self::Through), after the open end of the cylinder is chamfered at 45° to just
    /// past the groove's depth. An end already chamfered or rounded keeps its own chamfer.
    Chamfer,
}

/// Where a thread starts, how far it goes and how it ends, for [`Part::thread_with`].
#[derive(Clone, Debug, Default)]
pub struct ThreadOptions {
    /// An edge at an end of the cylinder, round its axis, that the thread starts from. `None`: the
    /// end lowest along the faces' axis.
    pub start: Option<ModellingEdge>,
    /// How far the thread goes from its start, in millimetres, its ends included. `None`: to the
    /// other end of the cylinder.
    pub length: Option<f64>,
    /// How the thread ends at its start and at its far end. `None`: [`ThreadEnd::Through`] where
    /// the end is open, and [`ThreadEnd::RunOut`] where it is not. An end is open where the
    /// faces past it, such as a chamfer or a fillet, do not rise above the cylinder outside it or
    /// close in below it inside it, and end in planes square to the axis that face away from it,
    /// with those faces across every radius the groove reaches.
    pub ends: [Option<ThreadEnd>; 2],
    /// A point the middle of a ridge passes through. `None`: the middle of an external thread's
    /// ridge, and of an internal thread's groove, crosses the plane of the start end along the
    /// x axis of the first face's cylinder.
    pub through: Option<Point3>,
}

impl Part {
    /// Cuts the thread `spec` into the cylinder the faces make, over all of it: outside a shaft or
    /// inside a hole, as the faces' material is.
    ///
    /// The faces' diameter must be the thread's: for an external thread from the smallest major
    /// diameter its class (or grade 6, `2A`, class B) allows up to the basic major diameter, for
    /// an internal one from the basic minor diameter up to the largest its class allows. Within
    /// the thread the material is cut back to the class's profile.
    ///
    /// # Errors
    ///
    /// The errors of [`thread_with`](Self::thread_with).
    pub fn thread(&mut self, faces: &[ModellingFace], spec: impl IntoThreadSpec) -> Result<()> {
        let spec = spec.into_thread_spec().map_err(|e| e.during("thread"))?;
        self.cut_thread(
            "thread",
            faces,
            &spec,
            Placement::Options(&ThreadOptions::default()),
        )
    }

    /// [`thread`](Self::thread) from an end of the cylinder for a length, with chosen ends. The
    /// length includes a run-out: the thread never leaves it.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the faces are not one
    ///   cylinder, their diameter is outside the thread's limits, or their side is not the spec's
    ///   (`Rc` or `6H` outside a shaft, `R` or `6g` in a hole); where `start` is not an edge round
    ///   an end of the cylinder, `length` is not positive or is longer than the cylinder or too
    ///   short for the ends; where a chamfered end is not an open end; and where the groove cuts
    ///   through a wall, so that the part would have more solids. The part is then unchanged.
    /// - [`Unsupported`](crate::ErrorKind::Unsupported) for taper threads (`R`, `Rc`, NPT, custom
    ///   grooves with a taper).
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) and [`NotFound`](crate::ErrorKind::NotFound)
    ///   for faces or edges that are not this part's.
    /// - [`Failed`](crate::ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn thread_with(
        &mut self,
        faces: &[ModellingFace],
        spec: impl IntoThreadSpec,
        options: &ThreadOptions,
    ) -> Result<()> {
        let spec = spec
            .into_thread_spec()
            .map_err(|e| e.during("thread_with"))?;
        self.cut_thread("thread_with", faces, &spec, Placement::Options(options))
    }

    /// Cuts a hole of the thread's minor diameter at each location, along the location's -z,
    /// `depth` deep or through the part where `None`, as [`hole`](Self::hole) does, and threads
    /// it from the location for `thread_depth`, or for all of the hole where `None`.
    ///
    /// On the location's xy plane, the middle of the thread's groove lies along the location's +x,
    /// where [`threaded_rod`](Self::threaded_rod) puts the middle of its ridge: a rod and a hole of
    /// one spec made at one location fit together.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the spec is a custom groove
    ///   or names an external thread, `thread_depth` is deeper than `depth`, or the errors of
    ///   [`hole`](Self::hole) and [`thread_with`](Self::thread_with). The part is then unchanged.
    /// - [`Unsupported`](crate::ErrorKind::Unsupported) for taper threads.
    pub fn tapped_hole(
        &mut self,
        locations: &[Location],
        spec: impl IntoThreadSpec,
        depth: Option<f64>,
        thread_depth: Option<f64>,
    ) -> Result<()> {
        let operation = "tapped_hole";
        let spec = spec.into_thread_spec().map_err(|e| e.during(operation))?;
        if let Some(t) = thread_depth {
            positive(operation, &[t])?;
            if depth.is_some_and(|d| t > d + JOIN) {
                return Err(ModelError::invalid(
                    operation,
                    "the thread cannot be deeper than the hole",
                ));
            }
        }
        let radius = blank_radius(operation, &spec, ThreadSide::Internal)?;
        let holes = self.hole_tools(operation, locations, radius, depth)?;
        // The threads are planned in a drilled copy, then cut with the holes in one edit.
        let mut drilled = self.fork().map_err(|e| e.during(operation))?;
        drilled.cut_all(&holes).map_err(|e| e.during(operation))?;
        let threads = locations
            .iter()
            .map(|location| {
                let faces = drilled.faces_about(operation, location, radius)?;
                drilled.plan_thread(
                    operation,
                    &faces,
                    &spec,
                    Placement::Located {
                        location: *location,
                        down: true,
                        depth: thread_depth,
                    },
                )
            })
            .collect::<Result<Vec<_>>>()?;
        self.cut_threads(operation, &[], &holes, &threads)
    }

    /// A rod of the thread's major diameter, threaded over all its length: about the z axis, its
    /// middle at the origin, as [`cylinder`](Self::cylinder) places it.
    ///
    /// On the location's xy plane, the middle of the thread's ridge lies along the location's +x.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the spec is a custom groove
    ///   or names an internal thread, or the length is not positive, or too short for the ends.
    /// - [`Unsupported`](crate::ErrorKind::Unsupported) for taper threads.
    pub fn threaded_rod(
        spec: impl IntoThreadSpec,
        length: f64,
        at: Option<&Location>,
    ) -> Result<Part> {
        let operation = "threaded_rod";
        let spec = spec.into_thread_spec().map_err(|e| e.during(operation))?;
        positive(operation, &[length])?;
        let radius = blank_radius(operation, &spec, ThreadSide::External)?;
        let location = at.copied().unwrap_or(Location::IDENTITY);
        let mut rod =
            Part::cylinder(radius, length, Some(&location)).map_err(|e| e.during(operation))?;
        let faces = rod.faces_about(operation, &location, radius)?;
        rod.cut_thread(
            operation,
            &faces,
            &spec,
            Placement::Located {
                location,
                down: false,
                depth: None,
            },
        )?;
        Ok(rod)
    }

    /// The part's cylinder faces of `radius` about the location's z axis.
    fn faces_about(
        &self,
        operation: &'static str,
        location: &Location,
        radius: f64,
    ) -> Result<Vec<ModellingFace>> {
        let (origin, direction) = (location.position(), location.vector(Vector3::Z));
        let about = |face: &ModellingFace| -> Result<bool> {
            if face.kind(self)? != SurfaceKind::Cylinder
                || face.radius(self)?.is_none_or(|r| (r - radius).abs() > JOIN)
            {
                return Ok(false);
            }
            Ok(face.axis(self)?.is_some_and(|axis| {
                let off = axis.origin() - origin;
                axis.direction().cross(direction).length() <= ANGULAR_TOLERANCE
                    && (off - direction * off.dot(direction)).length() <= JOIN
            }))
        };
        let faces = self
            .faces()
            .into_iter()
            .filter_map(|face| about(&face).map(|yes| yes.then_some(face)).transpose())
            .collect::<Result<Vec<_>>>()?;
        match faces.is_empty() {
            true => Err(ModelError::invalid(
                operation,
                "the location's hole or rod leaves no cylinder face to thread",
            )),
            false => Ok(faces),
        }
    }

    fn cut_thread(
        &mut self,
        operation: &'static str,
        faces: &[ModellingFace],
        spec: &ThreadSpec,
        placement: Placement<'_>,
    ) -> Result<()> {
        let thread = self.plan_thread(operation, faces, spec, placement)?;
        let inputs = faces.iter().map(ModellingFace::id).collect::<Vec<_>>();
        self.cut_threads(operation, &inputs, &[], &[thread])
    }

    fn plan_thread(
        &self,
        operation: &'static str,
        faces: &[ModellingFace],
        spec: &ThreadSpec,
        placement: Placement<'_>,
    ) -> Result<ThreadCut> {
        let inputs = faces.iter().map(ModellingFace::id).collect::<Vec<_>>();
        if spec.is_taper() {
            return Err(ModelError::unsupported(
                operation,
                "a taper thread (R, Rc, NPT or a tapered custom groove)",
            )
            .with_entities(inputs));
        }
        let bore = self.bore(operation, faces)?;
        if let Some(named) = spec.side().filter(|&named| named != bore.side) {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "{} is {} and these faces are {}",
                    spec.name(),
                    match named {
                        ThreadSide::External => "an external thread",
                        ThreadSide::Internal => "an internal thread",
                    },
                    match bore.side {
                        ThreadSide::External => "a shaft's",
                        ThreadSide::Internal => "a hole's",
                    }
                ),
            )
            .with_entities(inputs));
        }
        let profile = Profile::new(operation, spec, bore.side, bore.radius)
            .map_err(|e| e.with_entities(inputs.clone()))?;
        let frame = self.frame(operation, &bore, &placement)?;
        let plan = Plan::new(operation, self, &bore, &profile, &frame, &placement)
            .map_err(|e| e.with_entities(inputs.clone()))?;
        let tools = plan
            .tools()
            .and_then(|tools| {
                let at = frame.plane.location()?;
                tools
                    .into_iter()
                    .map(|mut tool| tool.move_by(&at).map(|()| tool))
                    .collect::<Result<Vec<_>>>()
            })
            .map_err(|e| e.during(operation))?;
        Ok(ThreadCut {
            tools,
            depth: profile.depth + profile.turned,
        })
    }

    /// Cuts `first` from the part, then each thread, in one edit. A thread that cuts the part into
    /// more solids is refused, and the part is left as it was.
    fn cut_threads(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        first: &[Part],
        threads: &[ThreadCut],
    ) -> Result<()> {
        let cut = |op: &mut golf_core::part::Operation, tools: &[Part]| {
            tools.iter().try_for_each(|tool| {
                golf_ops::apply_booleans(op, &[tool.part()], golf_ops::BooleanOp::Cut)
            })
        };
        let mut split = None;
        let result = self.edit_session(operation, inputs, |op| {
            cut(op, first)?;
            let solids = op.part()?.bodies().count();
            threads.iter().try_for_each(|thread| {
                cut(op, &thread.tools)?;
                let after = op.part()?.bodies().count();
                if after > solids {
                    split = Some((thread, solids, after));
                    return Err(golf_ops::OpError::Unsupported(
                        "a thread that cuts a part in two",
                    ));
                }
                Ok(())
            })
        });
        match split {
            Some((thread, solids, after)) => Err(ModelError::invalid(
                operation,
                format!(
                    "the groove is {} deep and cuts through a wall: the part would have {after} \
                     solids, not {solids}",
                    mm(thread.depth)
                ),
            )
            .with_entities(inputs.iter().copied())),
            None => result,
        }
    }

    /// The cylinder the faces make.
    fn bore(&self, operation: &'static str, faces: &[ModellingFace]) -> Result<Bore> {
        let ids = faces.iter().map(ModellingFace::id).collect::<HashSet<_>>();
        let not_one = |why: &str| {
            ModelError::invalid(
                operation,
                format!("the faces to thread must make one cylinder: {why}"),
            )
            .with_entities(ids.iter().copied())
        };
        let [first, rest @ ..] = faces else {
            return Err(ModelError::invalid(operation, "no faces to thread"));
        };
        let view = first.view(self, operation)?;
        let surface = view
            .surface()
            .map_err(|e| ModelError::new(crate::ErrorKind::Failed, operation, e.to_string()))?;
        let golf_core::geometry::Surface::Cylinder(cylinder) = &**surface.geometry else {
            return Err(not_one("a face is not a cylinder"));
        };
        let radius = cylinder.radius();
        let placement = surface.isometry;
        let origin: Point3 = placement.translation();
        let direction = placement.transform_vector(Vector3::Z);
        let x_dir = placement.transform_vector(Vector3::X);
        let axis = Axis::new(origin, direction).map_err(ModelError::geometry)?;
        for face in rest {
            if face.kind(self)? != SurfaceKind::Cylinder
                || face.radius(self)?.is_none_or(|r| (r - radius).abs() > JOIN)
                || !first.is_coaxial(self, face, None)?
            {
                return Err(not_one("the faces are not of one radius about one axis"));
            }
        }
        // The faces must neighbour each other: one piece of the cylinder.
        let edges = faces
            .iter()
            .map(|face| {
                face.edges(self)
                    .map(|edges| edges.iter().map(ModellingEdge::id).collect::<HashSet<_>>())
            })
            .collect::<Result<Vec<_>>>()?;
        let mut reached = vec![false; faces.len()];
        let mut stack = vec![0];
        reached[0] = true;
        while let Some(i) = stack.pop() {
            for j in 0..faces.len() {
                if !reached[j] && !edges[i].is_disjoint(&edges[j]) {
                    reached[j] = true;
                    stack.push(j);
                }
            }
        }
        if reached.contains(&false) {
            return Err(not_one("the faces do not neighbour each other"));
        }
        let (_, inside) = view
            .point_inside()
            .map_err(|e| ModelError::new(crate::ErrorKind::Failed, operation, e.to_string()))?
            .ok_or_else(|| not_one("a face has no point inside it"))?;
        let inside = inside.raw();
        let normal = first.normal_at(self, inside)?;
        let off = inside - origin;
        let radial = off - direction * off.dot(direction);
        let side = match normal.dot(radial) > 0. {
            true => ThreadSide::External,
            false => ThreadSide::Internal,
        };
        let extent = faces.iter().try_fold(
            [f64::INFINITY, f64::NEG_INFINITY],
            |[lo, hi], face| -> Result<_> {
                let (a, b) = face.extent_along(self, &axis)?;
                Ok([lo.min(a), hi.max(b)])
            },
        )?;
        let end = |at: f64, outward: Vector3| -> Result<BoreEnd> {
            Ok(BoreEnd {
                beyond: self.beyond(faces, &ids, &axis, radius, at)?,
                outward,
            })
        };
        let ends = [end(extent[0], -direction)?, end(extent[1], direction)?];
        Ok(Bore {
            axis,
            radius,
            side,
            extent,
            x_dir: (x_dir - direction * x_dir.dot(direction)).normalize(),
            ends,
            faces: ids,
        })
    }

    /// The other faces of the faces' circle edges at `at` along the axis.
    fn beyond(
        &self,
        faces: &[ModellingFace],
        ids: &HashSet<EntityId>,
        axis: &Axis,
        radius: f64,
        at: f64,
    ) -> Result<Vec<ModellingFace>> {
        let mut beyond = Vec::new();
        for face in faces {
            for edge in face.edges(self)?.iter() {
                if edge.kind(self)? != CurveKind::Circle
                    || edge.radius(self)?.is_none_or(|r| (r - radius).abs() > JOIN)
                {
                    continue;
                }
                let [p, _] = edge.ends(self)?;
                if ((p - axis.origin()).dot(axis.direction()) - at).abs() > JOIN {
                    continue;
                }
                beyond.extend(
                    edge.faces(self)?
                        .iter()
                        .filter(|f| !ids.contains(&f.id()))
                        .copied(),
                );
            }
        }
        Ok(beyond)
    }

    /// What is past an end of the cylinder, where the end is open: where the faces past it, a
    /// chamfer, a fillet or others, do not rise above the cylinder (outside) or close in below it
    /// (inside), and end in planes square to the axis that face away from it, and where those
    /// faces cross each radius the groove reaches, from its face to its root. The groove then runs
    /// on through those faces into the air, and they cut it, as on a turned part. `None` where the
    /// end is not open.
    fn opening(&self, bore: &Bore, end: usize, reach: [f64; 2]) -> Result<Option<Opening>> {
        let bore_end = &bore.ends[end];
        if bore_end.beyond.is_empty() {
            return Ok(None);
        }
        let (origin, direction) = (bore.axis.origin(), bore.axis.direction());
        let outward = bore_end.outward;
        let centre = origin + direction * bore.extent[end];
        let radius_of = |p: Point3| {
            let off = p - origin;
            (off - direction * off.dot(direction)).length()
        };
        let along = |p: Point3| (p - centre).dot(outward);
        let mut queue = bore_end.beyond.clone();
        let mut seen = HashSet::new();
        let (mut ends, mut past) = (Vec::new(), Vec::new());
        let mut beyond: f64 = 0.;
        while let Some(face) = queue.pop() {
            if bore.faces.contains(&face.id()) || !seen.insert(face.id()) {
                continue;
            }
            match face.kind(self)? {
                SurfaceKind::Plane => {
                    if face.normal(self)?.dot(outward) < 1. - ANGULAR_TOLERANCE {
                        return Ok(None);
                    }
                    ends.push(face);
                    continue;
                }
                // The cylinder going on, or another past the end, would take the groove too.
                SurfaceKind::Cylinder => return Ok(None),
                _ => {}
            }
            for edge in face.edges(self)?.iter() {
                for t in [0., 0.25, 0.5, 0.75, 1.] {
                    let p = edge.point_at(self, t)?;
                    let r = radius_of(p);
                    let rises = match bore.side {
                        ThreadSide::External => r > bore.radius + JOIN,
                        ThreadSide::Internal => r < bore.radius - JOIN,
                    };
                    if rises || along(p) < -JOIN {
                        return Ok(None);
                    }
                    beyond = beyond.max(along(p));
                }
                queue.extend(edge.faces(self)?.iter().copied());
            }
            past.push(face);
        }
        if ends.is_empty() {
            return Ok(None);
        }
        // Each radius the groove reaches, on the line along the axis through the cylinder's x
        // axis, must cross a face past the end: no material is left there for the groove to cut.
        let crosses = |r: f64| -> Result<bool> {
            let start = centre + bore.x_dir * r;
            // A step this short has stopped closing in on the line, on a face's edge short of it.
            let stalled = rounding::stop(JOIN, rounding::size_of([start]));
            let off_line = |p: Point3| {
                let off = p - start;
                (off - outward * off.dot(outward)).length()
            };
            for face in past.iter().chain(&ends) {
                let mut q = start;
                for _ in 0..CROSSING_STEPS {
                    let p = face.closest_point(self, q)?;
                    if off_line(p) <= JOIN {
                        return Ok(true);
                    }
                    let next = start + outward * along(p);
                    if (next - q).length() <= stalled {
                        break;
                    }
                    q = next;
                }
            }
            Ok(false)
        };
        let [low, high] = match reach[0] <= reach[1] {
            true => reach,
            false => [reach[1], reach[0]],
        };
        for r in [low, (low + high) / 2., high] {
            if !crosses(r)? {
                return Ok(None);
            }
        }
        Ok(Some(Opening { beyond }))
    }

    /// The thread's frame: its origin on the axis, z along the axis the way the thread runs, x
    /// where the reference ridge or groove crosses the frame's xy plane.
    fn frame(
        &self,
        operation: &'static str,
        bore: &Bore,
        placement: &Placement<'_>,
    ) -> Result<Frame> {
        let (origin, direction) = (bore.axis.origin(), bore.axis.direction());
        match placement {
            Placement::Options(options) => {
                let start = match &options.start {
                    None => 0,
                    Some(edge) => {
                        let wrong = || {
                            ModelError::invalid(
                                operation,
                                "the start edge must be a circle round an end of the cylinder",
                            )
                            .with_entities([edge.id()])
                        };
                        if edge.kind(self)? != CurveKind::Circle
                            || edge
                                .radius(self)?
                                .is_none_or(|r| (r - bore.radius).abs() > JOIN)
                        {
                            return Err(wrong());
                        }
                        let [p, _] = edge.ends(self)?;
                        let t = (p - origin).dot(direction);
                        let off = p - origin - direction * t;
                        if ((off.length() - bore.radius).abs()) > JOIN {
                            return Err(wrong());
                        }
                        match (
                            (t - bore.extent[0]).abs() <= JOIN,
                            (t - bore.extent[1]).abs() <= JOIN,
                        ) {
                            (true, _) => 0,
                            (false, true) => 1,
                            (false, false) => return Err(wrong()),
                        }
                    }
                };
                let z = match start {
                    0 => direction,
                    _ => -direction,
                };
                let plane = Plane::new(origin + direction * bore.extent[start], bore.x_dir, z)
                    .map_err(|e| e.during(operation))?;
                Ok(Frame { plane, start })
            }
            Placement::Located { location, down, .. } => {
                let z = location.vector(Vector3::Z) * if *down { -1. } else { 1. };
                let plane = Plane::new(location.position(), location.vector(Vector3::X), z)
                    .map_err(|e| e.during(operation))?;
                let start = match z.dot(direction) > 0. {
                    true => 0,
                    false => 1,
                };
                Ok(Frame { plane, start })
            }
        }
    }
}

/// The radius `threaded_rod` and `tapped_hole` make their cylinder: the thread's crest, a round
/// crest cut as [`ROUND_CREST_CUT`] says.
fn blank_radius(operation: &'static str, spec: &ThreadSpec, side: ThreadSide) -> Result<f64> {
    let Some(standard) = spec.standard() else {
        return Err(ModelError::invalid(
            operation,
            "a custom groove has no diameter to make a cylinder of: make the cylinder and cut the \
             groove into it with thread",
        ));
    };
    if spec.side().is_some_and(|named| named != side) {
        return Err(ModelError::invalid(
            operation,
            format!(
                "{} is {}",
                spec.name(),
                match side {
                    ThreadSide::External => "an internal thread; a rod's thread is external",
                    ThreadSide::Internal => "an external thread; a hole's thread is internal",
                }
            ),
        ));
    }
    if spec.is_taper() {
        return Err(ModelError::unsupported(
            operation,
            "a taper thread (R, Rc, NPT or a tapered custom groove)",
        ));
    }
    Ok(crest(standard, side).flat)
}

/// Where a thread's crest is, out from the axis.
struct Crest {
    /// The radius of the maximum-material crest: the major radius outside, the minor inside.
    peak: f64,
    /// Where the crest is flat: `peak`, or for a round crest, where it is cut.
    flat: f64,
}

fn crest(spec: &Spec, side: ThreadSide) -> Crest {
    let d = spec.diameters(side);
    let (peak, s) = match side {
        ThreadSide::External => (d.major / 2., 1.),
        ThreadSide::Internal => (d.minor / 2., -1.),
    };
    let flat = match spec.form() {
        Form::Whitworth => {
            let (sin, _) = real::sin_cos(half_angle(spec.form()));
            peak - s * ROUND_CREST_CUT * WHITWORTH_RADIUS * spec.pitch() * (1. - sin)
        }
        Form::Iso | Form::Npt | Form::Trapezoidal => peak,
    };
    Crest { peak, flat }
}

fn half_angle(form: Form) -> f64 {
    (form.flank_angle() / 2.).to_radians()
}

/// A thread planned on a part, to cut from it.
struct ThreadCut {
    /// The solids to cut, in order, in the part's frame.
    tools: Vec<Part>,
    /// How far below the cylinder's face the groove reaches.
    depth: f64,
}

/// How a thread is placed on its cylinder.
enum Placement<'a> {
    /// From an end of the cylinder, as `thread_with`'s options say.
    Options(&'a ThreadOptions),
    /// From a location's xy plane along its z, or its -z where `down`, for `depth` or to the end
    /// of the cylinder; the location's +x is the reference.
    Located {
        location: Location,
        down: bool,
        depth: Option<f64>,
    },
}

/// A cylinder of a part, in the part's frame.
struct Bore {
    /// Its axis, with a unit direction.
    axis: Axis,
    radius: f64,
    side: ThreadSide,
    /// The faces' least and greatest distances along the axis from its origin.
    extent: [f64; 2],
    /// The first face's cylinder's x axis, square to the axis.
    x_dir: Vector3,
    /// The ends at `extent[0]` and `extent[1]`.
    ends: [BoreEnd; 2],
    /// The faces that make it.
    faces: HashSet<EntityId>,
}

struct BoreEnd {
    /// The other faces of the cylinder's circle edges at the end.
    beyond: Vec<ModellingFace>,
    /// The axis's direction out of the cylinder at this end.
    outward: Vector3,
}

/// What is past an open end of a cylinder.
struct Opening {
    /// How far past the end along the axis the faces before the end's plane reach: a chamfer's
    /// or a fillet's length, or 0 where the plane is at the end.
    beyond: f64,
}

/// The thread's frame, in the part's frame.
struct Frame {
    /// The xy plane the reference is on, its normal along the axis the way the thread runs.
    plane: Plane,
    /// The end of the cylinder, 0 low or 1 high along the bore's axis, the thread runs from.
    start: usize,
}

/// A groove's profile in the plane through the axis: u the depth into the material from where the
/// groove closes, v along the axis from the groove's middle.
struct Profile {
    /// One groove's closed outline.
    curves: Vec<SketchCurve>,
    /// The radius the groove closes along: the face, or the crest it is turned to.
    close: f64,
    /// +1 for an external thread, whose depth runs towards the axis; -1 for an internal one.
    sense: f64,
    /// The radius the face is turned or bored to first, where it is beyond the crest.
    turn: Option<f64>,
    /// How far the face moves to `close`.
    turned: f64,
    /// How deep the groove goes below `close`.
    depth: f64,
    /// Half the groove's width along the axis where it closes.
    half_width: f64,
    pitch: f64,
    starts: u32,
    /// +1 right-handed, -1 left-handed.
    hand: f64,
    /// Where the middle of the groove is at the reference, along the axis, from the reference.
    phase: f64,
    /// The face's radius.
    face: f64,
}

impl Profile {
    fn new(
        operation: &'static str,
        spec: &ThreadSpec,
        side: ThreadSide,
        face: f64,
    ) -> Result<Self> {
        let sense = match side {
            ThreadSide::External => 1.,
            ThreadSide::Internal => -1.,
        };
        let pitch = spec.pitch();
        let hand = match spec.hand() {
            Hand::Right => 1.,
            Hand::Left => -1.,
        };
        // The middle of an external thread's ridge is at the reference: its groove's half a pitch
        // on. An internal thread's groove mates with that ridge.
        let phase = match side {
            ThreadSide::External => pitch / 2.,
            ThreadSide::Internal => 0.,
        };
        let base = |curves, close: f64, turn, depth, half_width| Profile {
            curves,
            close,
            sense,
            turn,
            turned: (face - close).abs(),
            depth,
            half_width,
            pitch,
            starts: spec.starts(),
            hand,
            phase,
            face,
        };
        match &spec.0 {
            Groove::Custom(custom) => {
                let (_, depth) = extent(&custom.outline, Vector2::X);
                let (low, high) = extent(&custom.outline, Vector2::Y);
                if side == ThreadSide::External && depth >= face - JOIN {
                    return Err(ModelError::invalid(
                        operation,
                        format!(
                            "the groove is {} deep and reaches the axis of a cylinder of radius {}",
                            mm(depth),
                            mm(face)
                        ),
                    ));
                }
                Ok(base(
                    custom.outline.clone(),
                    face,
                    None,
                    depth,
                    (high - low) / 2.,
                ))
            }
            Groove::Standard(standard) => {
                check_diameter(operation, spec, standard, side, face)?;
                let crest = crest(standard, side);
                let close = match side {
                    ThreadSide::External => face.min(crest.flat),
                    ThreadSide::Internal => face.max(crest.flat),
                };
                let turn = ((face - close) * sense > JOIN).then_some(close);
                let d = standard.diameters(side);
                let root = match side {
                    ThreadSide::External => d.minor / 2.,
                    ThreadSide::Internal => d.major / 2.,
                };
                let depth = sense * (close - root);
                let at_pitch = sense * (close - d.pitch / 2.);
                let alpha = half_angle(standard.form());
                let slope = real::tan(alpha);
                let half_width = |u: f64| pitch / 4. + (at_pitch - u) * slope;
                match standard.form() {
                    Form::Iso | Form::Npt | Form::Trapezoidal => {
                        let (w0, w1) = (half_width(0.), half_width(depth));
                        let curves = polygon_curves(&[
                            Point2::new(depth, -w1),
                            Point2::new(0., -w0),
                            Point2::new(0., w0),
                            Point2::new(depth, w1),
                        ]);
                        Ok(base(curves, close, turn, depth, w0))
                    }
                    Form::Whitworth => {
                        let rho = WHITWORTH_RADIUS * pitch;
                        let (sin, cos) = real::sin_cos(alpha);
                        // The crest's peak, at or above where the groove closes.
                        let peak = sense * (close - crest.peak);
                        let on_crest = |phi: f64, v: f64| {
                            let (s, c) = real::sin_cos(phi);
                            Point2::new(peak + rho * (1. - c), v * (pitch / 2. - rho * s))
                        };
                        let closing = real::acos(1. + peak / rho);
                        let tangent = core::f64::consts::FRAC_PI_2 - alpha;
                        let between = (closing + tangent) / 2.;
                        let root_tangent =
                            |v: f64| Point2::new(depth - rho + rho * sin, v * rho * cos);
                        let arc =
                            |a: Point2, b: Point2, c: Point2| SketchCurve::arc_through(a, b, c);
                        let curves = vec![
                            SketchCurve::Line {
                                start: on_crest(closing, 1.),
                                end: on_crest(closing, -1.),
                            },
                            arc(
                                on_crest(closing, -1.),
                                on_crest(between, -1.),
                                on_crest(tangent, -1.),
                            )?,
                            SketchCurve::Line {
                                start: on_crest(tangent, -1.),
                                end: root_tangent(-1.),
                            },
                            arc(root_tangent(-1.), Point2::new(depth, 0.), root_tangent(1.))?,
                            SketchCurve::Line {
                                start: root_tangent(1.),
                                end: on_crest(tangent, 1.),
                            },
                            arc(
                                on_crest(tangent, 1.),
                                on_crest(between, 1.),
                                on_crest(closing, 1.),
                            )?,
                        ];
                        let half = on_crest(closing, 1.).y;
                        Ok(base(curves, close, turn, depth, half))
                    }
                }
            }
        }
    }

    /// The sketch of every start's groove, on the plane through the frame's z axis and its +x, the
    /// middle of the first at `centre` along the axis, moved `out` of the material.
    fn sketch(&self, centre: f64, out: f64) -> Result<Sketch> {
        let first = Sketch::from_curves(&self.curves)?;
        let others = (1..self.starts)
            .map(|start| first.translated(0., f64::from(start) * self.pitch))
            .collect::<Result<Vec<_>>>()?;
        let all = first.fuse_all(&others)?;
        let plane = Plane::new(
            Point3::new(self.close + self.sense * out, 0., centre),
            Vector3::X * -self.sense,
            Vector3::Y * self.sense,
        )?;
        all.placed_on(&plane)
    }

    fn lead(&self) -> f64 {
        self.pitch * f64::from(self.starts)
    }
}

/// How one end of a thread is cut.
#[derive(Clone, Copy, Debug, PartialEq)]
enum EndCut {
    /// The groove runs into the air past an open end.
    Open,
    /// The groove stops square to the axis.
    Square,
    /// The groove rises to the face over a pitch.
    RunOut,
    /// The end is chamfered, then open.
    Chamfer,
}

/// A thread resolved to its frame: everything in the frame's coordinates.
struct Plan<'a> {
    profile: &'a Profile,
    /// The thread from and to, along the frame's z.
    band: [f64; 2],
    ends: [EndCut; 2],
    /// How far past each open end the faces before its plane reach, along the axis.
    past: [f64; 2],
    /// Where the middle of the first start's groove is at the frame's +x, along its z.
    phase: f64,
}

impl<'a> Plan<'a> {
    fn new(
        operation: &'static str,
        part: &Part,
        bore: &Bore,
        profile: &'a Profile,
        frame: &Frame,
        placement: &Placement<'_>,
    ) -> Result<Self> {
        let along = |p: Point3| frame.plane.to_local(p).z;
        // The cylinder's ends in the frame, the start end first.
        let ends_at = [frame.start, 1 - frame.start]
            .map(|end| along(bore.axis.origin() + bore.axis.direction() * bore.extent[end]));
        let (band, requested, through) = match placement {
            Placement::Options(options) => {
                let whole = ends_at[1] - ends_at[0];
                let length = options.length.unwrap_or(whole);
                if !(length.is_finite() && length > 0.) {
                    return Err(ModelError::invalid(
                        operation,
                        format!("the thread's length must be positive and finite, not {length}"),
                    ));
                }
                if length > whole + JOIN {
                    return Err(ModelError::invalid(
                        operation,
                        format!(
                            "the thread is {} long and the cylinder only {}",
                            mm(length),
                            mm(whole)
                        ),
                    ));
                }
                ([0., length.min(whole)], options.ends, options.through)
            }
            Placement::Located { depth, down, .. } => {
                // A tapped hole is threaded from its location, a rod all along.
                let low = match down {
                    true => ends_at[0].max(0.),
                    false => ends_at[0],
                };
                let high = depth.map_or(ends_at[1], |d| d.min(ends_at[1]));
                if high - low <= JOIN {
                    return Err(ModelError::invalid(
                        operation,
                        "the location is past the end of the cylinder it threads",
                    ));
                }
                ([low, high], [None, None], None)
            }
        };
        let at_end = [
            (band[0] - ends_at[0]).abs() <= JOIN,
            (band[1] - ends_at[1]).abs() <= JOIN,
        ];
        // The radii the groove reaches, which an open end's face must cover.
        let reach = [profile.face, profile.close - profile.sense * profile.depth];
        let mut past = [0.; 2];
        let mut ends = [EndCut::Open; 2];
        for i in [0, 1] {
            let end = [frame.start, 1 - frame.start][i];
            let opening = match at_end[i] {
                true => part.opening(bore, end, reach)?,
                false => None,
            };
            past[i] = opening.as_ref().map_or(0., |o| o.beyond);
            // An end already chamfered or rounded keeps its own.
            let shaped = past[i] > JOIN;
            ends[i] = match (requested[i], opening.is_some()) {
                (None | Some(ThreadEnd::Through), true) => EndCut::Open,
                (Some(ThreadEnd::Chamfer), true) if shaped => EndCut::Open,
                (Some(ThreadEnd::Chamfer), true) => EndCut::Chamfer,
                (Some(ThreadEnd::Through), false) => EndCut::Square,
                (Some(ThreadEnd::RunOut), _) | (None, false) => EndCut::RunOut,
                (Some(ThreadEnd::Chamfer), false) => {
                    return Err(ModelError::invalid(
                        operation,
                        "a chamfered end must be an open end of the cylinder",
                    ));
                }
            };
        }
        let phase = match through {
            None => profile.phase,
            Some(point) => {
                let local = frame.plane.to_local(point);
                let turned = real::atan2(local.y, local.x) / core::f64::consts::TAU;
                // The ridge's middle at the point, so the groove's half a pitch on.
                local.z - profile.hand * profile.lead() * turned + profile.pitch / 2.
            }
        };
        Ok(Plan {
            profile,
            band,
            ends,
            past,
            phase,
        })
    }

    /// The tools to cut, in order, in the frame's coordinates.
    fn tools(&self) -> Result<Vec<Part>> {
        let p = self.profile;
        let (pitch, lead) = (p.pitch, p.lead());
        let [a, b] = self.band;
        let mut tools = Vec::new();
        // The face turned or bored to the crest over the thread's length, and past open ends.
        let clear = CLEAR * pitch;
        let reach = |i: usize| match self.ends[i] {
            EndCut::Open | EndCut::Chamfer => clear + self.past[i],
            EndCut::Square | EndCut::RunOut => 0.,
        };
        if let Some(radius) = p.turn {
            let (z0, z1) = (a - reach(0), b + reach(1));
            let outline = match p.sense > 0. {
                true => [
                    Point2::new(radius, z0),
                    Point2::new(p.face + clear, z0),
                    Point2::new(p.face + clear, z1),
                    Point2::new(radius, z1),
                ],
                false => [
                    Point2::new(0., z0),
                    Point2::new(radius, z0),
                    Point2::new(radius, z1),
                    Point2::new(0., z1),
                ],
            };
            tools.push(revolved(&outline)?);
        }
        // Chamfers of open ends, 45° from the face to just past the groove's root.
        for (i, (at, out)) in [(a, -1.), (b, 1.)].into_iter().enumerate() {
            if self.ends[i] != EndCut::Chamfer {
                continue;
            }
            let size = p.depth + CHAMFER_PAST_GROOVE * pitch;
            let (r, s) = (p.close, p.sense);
            tools.push(revolved(&[
                Point2::new(r - s * (size + clear), at + out * clear),
                Point2::new(r + s * clear, at + out * clear),
                Point2::new(r + s * clear, at - out * (size + clear)),
            ])?);
        }
        // Where the middle of the first start's groove is at the frame's +x, at the main sweep's
        // start and end. A run-out takes a pitch at its end; the thread never leaves its band.
        let aligned_below = |z: f64| self.phase + pitch * ((z - self.phase) / pitch).floor();
        let aligned_above = |z: f64| self.phase + pitch * ((z - self.phase) / pitch).ceil();
        let highest = f64::from(p.starts - 1) * pitch;
        // Past an open or square end, every start's first and last grooves lie wholly beyond the
        // faces there, so that the sweep's ends are in the air.
        let first = match self.ends[0] {
            EndCut::Open | EndCut::Chamfer | EndCut::Square => {
                aligned_below(a - self.past[0] - clear - highest - p.half_width)
            }
            EndCut::RunOut => aligned_above(a + pitch + p.half_width),
        };
        let last = match self.ends[1] {
            EndCut::Open | EndCut::Chamfer | EndCut::Square => {
                b + self.past[1] + clear + p.half_width
            }
            EndCut::RunOut => b - pitch - highest - p.half_width,
        };
        let height = last - first;
        if height <= JOIN {
            let runs_out = self.ends.iter().filter(|&&e| e == EndCut::RunOut).count();
            return Err(ModelError::invalid(
                "thread",
                format!(
                    "the thread's length, {}, leaves no room for a full groove between its \
                     {runs_out} run-out(s): it needs more than {}",
                    mm(b - a),
                    mm(b - a - height)
                ),
            ));
        }
        let turns = |advance: f64| p.hand * 360. * advance / lead;
        let mut main = p
            .sketch(first, 0.)?
            .sweep_helical(&Axis::Z, p.hand * lead, height)?;
        if self.ends[0] == EndCut::Square {
            main.split(
                &Plane::new(Point3::new(0., 0., a), Vector3::X, Vector3::Z)?,
                Keep::Above,
            )?;
        }
        if self.ends[1] == EndCut::Square {
            main.split(
                &Plane::new(Point3::new(0., 0., b), Vector3::X, Vector3::Z)?,
                Keep::Below,
            )?;
        }
        tools.push(main);
        // A run-out at the start comes out of the face to full depth over the pitch before the
        // main sweep; one at the end rises back out of the face over the pitch after it.
        let lift = p.depth;
        let rise = real::atan(lift / pitch).to_degrees() * p.sense;
        if self.ends[0] == EndCut::RunOut {
            let mut entry = p.sketch(first - pitch, lift)?.sweep_helical_tapered(
                &Axis::Z,
                p.hand * lead,
                pitch,
                rise,
            )?;
            entry.move_by(&Location::about(&Axis::Z, -turns(pitch))?)?;
            tools.push(entry);
        }
        if self.ends[1] == EndCut::RunOut {
            let mut exit =
                p.sketch(last, 0.)?
                    .sweep_helical_tapered(&Axis::Z, p.hand * lead, pitch, -rise)?;
            exit.move_by(&Location::about(&Axis::Z, turns(height))?)?;
            tools.push(exit);
        }
        Ok(tools)
    }
}

/// The closed outline's sides as curves.
fn polygon_curves(corners: &[Point2]) -> Vec<SketchCurve> {
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&start, &end)| SketchCurve::Line { start, end })
        .collect()
}

/// The solid the outline, drawn out from the z axis and along it, sweeps all the way round it.
fn revolved(outline: &[Point2]) -> Result<Part> {
    Sketch::polygon(outline)?
        .placed_on(&Plane::XZ)?
        .revolve(&Axis::Z, 360.)
}

/// The least and greatest of `p · direction` over the curves' points.
fn extent(curves: &[SketchCurve], direction: Vector2) -> (f64, f64) {
    curves
        .iter()
        .map(|c| c.extent(direction))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| {
            (lo.min(a), hi.max(b))
        })
}

/// Checks that a cylinder of `radius` takes the standard thread on `side`.
fn check_diameter(
    operation: &'static str,
    spec: &ThreadSpec,
    standard: &Spec,
    side: ThreadSide,
    radius: f64,
) -> Result<()> {
    let basic = standard.basic_diameters(side);
    let made = standard.diameters(side);
    let limits = standard.limits(side);
    // A round crest is cut flat below its peak: the cylinder may be at the cut.
    let flat = 2. * crest(standard, side).flat;
    let (low, high) = match side {
        ThreadSide::External => (
            limits
                .and_then(|l| l.major.min)
                .unwrap_or(made.major)
                .min(made.major)
                .min(flat),
            basic.major.max(made.major),
        ),
        ThreadSide::Internal => (
            basic.minor.min(made.minor),
            limits
                .and_then(|l| l.minor.max)
                .unwrap_or(made.minor)
                .max(made.minor)
                .max(flat),
        ),
    };
    let diameter = 2. * radius;
    if diameter < low - 2. * JOIN || diameter > high + 2. * JOIN {
        let range = match (high - low).abs() <= 2. * JOIN {
            true => mm(low),
            false => format!("{} to {}", mm(low), mm(high)),
        };
        return Err(ModelError::invalid(
            operation,
            format!(
                "{} {} needs a cylinder of diameter {range}; these faces' is {}",
                spec.name(),
                match side {
                    ThreadSide::External => "outside",
                    ThreadSide::Internal => "inside",
                },
                mm(diameter)
            ),
        ));
    }
    Ok(())
}

/// A length for a message: to a ten-thousandth of a millimetre, with no trailing zeros.
fn mm(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" => "0".to_owned(),
        _ => text.to_owned(),
    }
}
