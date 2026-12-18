/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Threads on a part's cylinders: standard threads named by their designation, recorded on the
//! cylinder and cut when asked, and grooves of the caller's own, cut at once.

use std::collections::HashSet;

use golf_core::geometry::Curve;
use golf_core::geometry::Surface;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::ThreadBound;
use golf_core::part::ThreadKey;
use golf_core::part::ThreadNote;
use golf_ops::OpError;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
pub use golf_threads::ClearanceFit;
use golf_threads::Form;
pub use golf_threads::Hand;
pub use golf_threads::Series as ThreadSeries;
pub use golf_threads::Side as ThreadSide;
use golf_threads::Spec;
use golf_threads::ThreadError;
use golf_threads::WHITWORTH_RADIUS;
use golf_threads::diameter_allowance;

use crate::Axis;
use crate::Chain;
use crate::CurveKind;
use crate::EntityId;
use crate::EntityKind;
use crate::Keep;
use crate::Location;
use crate::ModelError;
use crate::ModellingEdge;
use crate::ModellingFace;
use crate::ModellingThread;
use crate::Part;
use crate::Plane;
use crate::Result;
use crate::Sketch;
use crate::SketchCurve;
use crate::SurfaceKind;
use crate::edits::tool_faces;
use crate::placement::ANGULAR_TOLERANCE;
use crate::sketch::JOIN;
use crate::sketch::positive;
use crate::topology::failed;

/// How far past the cylinder and the faces past its open ends, as a share of the pitch, the tools
/// reach, so that none ends on one of the part's faces. A design value, not a rounding bound.
const CLEAR: f64 = 0.5;

/// How far from the axis, as a share of the pitch, the groove's root stops on a pointed end. A
/// design value: golf's Booleans cannot yet trace the sections of a groove's root nearer a cone's
/// apex than a few tenths of a millimetre.
const POINT_CLEAR: f64 = 0.5;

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
    /// The standard thread `spec`.
    pub(crate) fn standard_spec(spec: Spec) -> Self {
        Self(Groove::Standard(spec))
    }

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
    /// starts at where `angle` is positive, as [`Part::cut_thread`] cuts it.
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

    /// The diameter of the clearance hole a bolt of this thread passes through, in millimetres:
    /// ISO 273's of the fit for a metric thread, or JIS B 1001's class 4 for
    /// [`ExtraCoarse`](ClearanceFit::ExtraCoarse); ASME B18.2.8's for a unified one.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) for a size the standard does not
    /// list, naming the nearest it does, for `ExtraCoarse` with a unified thread, and for threads
    /// that are neither ISO metric nor unified.
    pub fn clearance_diameter(&self, fit: ClearanceFit) -> Result<f64> {
        let operation = "clearance_diameter";
        let standard = self.standard().ok_or_else(|| {
            ModelError::invalid(operation, "a custom groove has no clearance hole")
        })?;
        standard.clearance_hole(fit).map_err(refused(operation))
    }

    /// The diameter of the drill for tapping the thread, in millimetres: ISO 2306's for a metric
    /// thread, and for a UNC or UNF thread from `#0` to 1 inch the common table's drill for about
    /// 75 % of the thread's depth.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) for other threads, the ISO form at
    /// a size of the caller's, and threads of more than one start.
    pub fn tap_drill_diameter(&self) -> Result<f64> {
        self.standard().and_then(Spec::tap_drill).ok_or_else(|| {
            ModelError::invalid(
                "tap_drill_diameter",
                format!(
                    "golf lists no tap drill for {}: it lists ISO 2306's for metric threads \
                         and drills for UNC and UNF threads to 1 inch, of one start",
                    self.name()
                ),
            )
        })
    }

    /// Every designation of a series, in size order.
    pub fn listed(series: ThreadSeries) -> Vec<String> {
        golf_threads::Designation::listed(series)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    pub(crate) fn standard(&self) -> Option<&Spec> {
        match &self.0 {
            Groove::Standard(spec) => Some(spec),
            Groove::Custom(_) => None,
        }
    }

    /// The spec as named in messages.
    pub(crate) fn name(&self) -> String {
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
    /// through the faces past the end, a chamfer or a fillet, into the air. At a pointed end of a
    /// shaft, a cone past it closing to a point on the axis, it runs on over the cone, its root on
    /// the cone from the groove's root at the end to the point, so that its depth falls to
    /// nothing there; it stops where its root is half a pitch from the axis. Elsewhere it stops
    /// square to the axis, in a plane.
    Through,
    /// The groove rises out of the face over the last pitch of the thread's length, outside a
    /// shaft or inside a hole.
    RunOut,
    /// [`Through`](Self::Through), with the open end of the cylinder chamfered at 45° to just past
    /// the groove's depth. The chamfer is cut when the thread is recorded; an end already chamfered
    /// or rounded keeps its own chamfer.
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
    /// the end is open or pointed, and [`ThreadEnd::RunOut`] where it is not. An end is open where the
    /// faces past it, such as a chamfer or a fillet, do not rise above the cylinder outside it or
    /// close in below it inside it, and end in planes square to the axis that face away from it,
    /// with those faces across every radius the groove reaches. An end of a shaft is pointed
    /// where the only face past it is a cone on its axis that goes on from it and closes to a
    /// point on the axis.
    pub ends: [Option<ThreadEnd>; 2],
    /// A point the middle of a ridge passes through. `None`: the middle of an external thread's
    /// ridge, and of an internal thread's groove, crosses the plane of the start end along the
    /// x axis of the first face's cylinder.
    pub through: Option<Point3>,
}

/// What [`Part::thread`] takes for the cylinder to thread: its faces, or a [`Hole`](crate::Hole), whose
/// narrowest cylinder step it threads.
pub trait ThreadFaces {
    /// The faces of the cylinder in `part`.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) for a hole with no cylinder step,
    /// and [`NotFound`](crate::ErrorKind::NotFound) for faces `part` does not have.
    fn thread_faces(self, part: &Part, operation: &'static str) -> Result<Vec<ModellingFace>>;
}

impl ThreadFaces for &[ModellingFace] {
    fn thread_faces(self, _: &Part, _: &'static str) -> Result<Vec<ModellingFace>> {
        Ok(self.to_vec())
    }
}

impl ThreadFaces for &crate::ShapeList<ModellingFace> {
    fn thread_faces(self, _: &Part, _: &'static str) -> Result<Vec<ModellingFace>> {
        Ok(self.to_vec())
    }
}

impl ThreadFaces for &Vec<ModellingFace> {
    fn thread_faces(self, _: &Part, _: &'static str) -> Result<Vec<ModellingFace>> {
        Ok(self.clone())
    }
}

impl<const N: usize> ThreadFaces for &[ModellingFace; N] {
    fn thread_faces(self, _: &Part, _: &'static str) -> Result<Vec<ModellingFace>> {
        Ok(self.to_vec())
    }
}

impl ThreadFaces for &crate::Hole {
    fn thread_faces(self, _: &Part, operation: &'static str) -> Result<Vec<ModellingFace>> {
        self.thread_step(operation)
    }
}

impl crate::Hole {
    /// The faces of its narrowest cylinder steps, which a tapped hole's thread is on, in key
    /// order.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the hole has no cylinder
    /// step.
    pub fn thread_step(&self, operation: &'static str) -> Result<Vec<ModellingFace>> {
        let narrowest = |section: &&crate::HoleSection| {
            section.kind == crate::HoleSectionKind::Cylinder
                && section
                    .diameter
                    .is_some_and(|d| (d - self.diameter).abs() <= 2. * JOIN)
        };
        let mut faces = self
            .sections
            .iter()
            .filter(narrowest)
            .flat_map(|section| section.faces.iter().copied())
            .collect::<Vec<_>>();
        if faces.is_empty() {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "the hole of diameter {} has no cylinder step to thread",
                    mm(self.diameter)
                ),
            )
            .selections(self.faces.iter().copied().map(Into::into)));
        }
        faces.sort_by_key(ModellingFace::debug_record_key);
        faces.dedup();
        Ok(faces)
    }
}

impl Part {
    /// Records the thread `spec` on the cylinder the faces make, or on a hole's narrowest
    /// cylinder step, over all of it: outside a shaft or inside a hole, as the faces' material is,
    /// and returns its group. The faces stay plain cylinders; [`model_threads`](Self::model_threads) cuts
    /// the groove.
    ///
    /// The faces' diameter must be the thread's: for an external thread from the smallest major
    /// diameter its class (or grade 6, `2A`, class B) allows up to the basic major diameter, for
    /// an internal one from the basic minor diameter up to the largest its class allows, either
    /// within the faces' tolerance and the rounding of the diameter as a file printed it (half
    /// its last digit, a hundredth of a millimetre or finer). Within the thread the model cuts the
    /// material back to the class's profile.
    ///
    /// A taper thread (`R`, `Rc`, NPT) goes on a cone of its standard's taper, 1 in 16 on the
    /// diameter. Its gauge plane, where the cone's diameter is the thread's crest diameter (the
    /// major outside, the minor inside), must be where its standard puts it, within a pitch: the
    /// gauge length from the small end of an external thread, at the wide end of an internal one.
    /// The groove's flanks are the standard's profile square to the axis, moved out from the axis
    /// as the cone widens; its crest and root follow the cone. The record's
    /// [`axis`](ModellingThread::axis) points to the cone's wide end.
    ///
    /// # Errors
    ///
    /// The errors of [`thread_with`](Self::thread_with).
    pub fn thread(
        &mut self,
        faces: impl ThreadFaces,
        spec: impl IntoThreadSpec,
    ) -> Result<ThreadEdit> {
        self.thread_with(faces, spec, &ThreadOptions::default())
    }

    /// [`thread`](Self::thread) from an end of the cylinder for a length, with chosen ends. The
    /// length includes a run-out: the thread never leaves it. A [`ThreadEnd::Chamfer`] end is
    /// chamfered in the same edit, so the part has the chamfer before the thread is modelled.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the spec is a custom groove,
    ///   which [`cut_thread`](Self::cut_thread) cuts; the faces are not one cylinder (the error
    ///   names a face that is not a cylinder), their diameter is outside the thread's limits, or
    ///   their side is not the spec's (`Rc` or `6H` outside a shaft, `R` or `6g` in a hole); where
    ///   `start` is not an edge round an end of the cylinder, `length` is not positive or is
    ///   longer than the cylinder or too short for the ends; and where a chamfered end is not an
    ///   open end. For a taper thread, where the faces are not one cone of its taper or its gauge
    ///   plane is more than a pitch from where its standard puts it; for a parallel thread, where
    ///   they make a cone. The part is then unchanged.
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) and [`NotFound`](crate::ErrorKind::NotFound)
    ///   for faces or edges that are not this part's.
    /// - [`Failed`](crate::ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn thread_with(
        &mut self,
        faces: impl ThreadFaces,
        spec: impl IntoThreadSpec,
        options: &ThreadOptions,
    ) -> Result<ThreadEdit> {
        let operation = "thread";
        let spec = spec.into_thread_spec().map_err(|e| e.during(operation))?;
        if spec.standard().is_none() {
            return Err(ModelError::invalid(
                operation,
                "a custom groove has no designation to record: cut it with cut_thread",
            ));
        }
        let faces = self.thread_selection(operation, faces)?;
        let inputs = faces
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect::<Vec<_>>();
        let placed = self.place_thread(operation, &faces, spec, Placement::Options(options))?;
        self.record_placed(operation, &inputs, &[], vec![placed])
    }

    /// Cuts the custom groove `spec` into the cylinder the faces make, as
    /// [`thread_with`](Self::thread_with) places a thread: from an end of the cylinder for a
    /// length, with chosen ends. A standard thread is recorded with [`thread`](Self::thread) and
    /// cut with [`model_threads`](Self::model_threads).
    ///
    /// A groove [`with_taper`](ThreadSpec::with_taper) goes on a cone of its angle that narrows
    /// from the end the thread starts at, or widens for a negative angle. Its outline is turned by
    /// the angle, so that it closes along the cone and its depth is square to the cone's face.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the spec is a standard
    ///   thread, where the groove reaches the axis or cuts through a wall, so that the part would
    ///   have more solids, where a groove with a taper is not on a cone of its angle that narrows
    ///   or widens as it says, or a groove without one is not on a cylinder, and the placement
    ///   errors of [`thread_with`](Self::thread_with). The part is then unchanged.
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) and [`NotFound`](crate::ErrorKind::NotFound)
    ///   for faces or edges that are not this part's.
    /// - [`Failed`](crate::ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn cut_thread(
        &mut self,
        faces: impl ThreadFaces,
        spec: impl IntoThreadSpec,
        options: &ThreadOptions,
    ) -> Result<ThreadEdit> {
        let operation = "cut_thread";
        let spec = spec.into_thread_spec().map_err(|e| e.during(operation))?;
        if spec.standard().is_some() {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "{} is a standard thread: record it with thread, then cut it with \
                     model_threads",
                    spec.name()
                ),
            ));
        }
        let faces = self.thread_selection(operation, faces)?;
        let inputs = faces
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect::<Vec<_>>();
        let placed = self.place_thread(operation, &faces, spec, Placement::Options(options))?;
        let cuts = self.cut_plan(operation, &placed)?;
        self.cut_threads(operation, &inputs, &[(None, cuts)], &[])
    }

    /// Cuts a hole of the thread's minor diameter at each location, along the location's -z,
    /// `depth` deep or through the part where `None`, as [`hole`](Self::hole) does, and records
    /// its thread from the location for `thread_depth`, or for all of the hole where `None`, as
    /// [`thread`](Self::thread) does. `entry` is how the thread ends at the location, as
    /// [`ThreadOptions::ends`] says; [`ThreadEnd::Chamfer`] chamfers each hole's mouth. Returns
    /// one group per location in input order. With [`HoleOptions`](crate::HoleOptions), the
    /// drill point extends beyond the cylinder and adds no thread length.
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
    /// - [`Unsupported`](crate::ErrorKind::Unsupported) for taper threads: cut a conical hole and
    ///   record the thread with [`thread`](Self::thread).
    pub fn tapped_hole(
        &mut self,
        locations: &[Location],
        spec: impl IntoThreadSpec,
        depth: impl Into<crate::HoleOptions>,
        thread_depth: Option<f64>,
        entry: Option<ThreadEnd>,
    ) -> Result<ThreadEdit> {
        let operation = "tapped_hole";
        let options = depth.into();
        let spec = spec.into_thread_spec().map_err(|e| e.during(operation))?;
        if spec.is_taper() {
            return Err(ModelError::unsupported(
                operation,
                "a tapped hole of a taper thread: cut a conical hole and record the thread on it \
                 with thread",
            ));
        }
        if let Some(t) = thread_depth {
            positive(operation, &[t])?;
            if options.depth.is_some_and(|d| t > d + JOIN) {
                return Err(ModelError::invalid(
                    operation,
                    "the thread cannot be deeper than the hole",
                ));
            }
        }
        let radius = blank_radius(operation, &spec, ThreadSide::Internal)?;
        let holes = self.hole_tools(operation, locations, radius, options)?;
        // The threads are placed in a copy drilled as this part will be, then the holes are cut
        // and the threads recorded on the same faces in one edit.
        let mut drilled = self.fork().map_err(|e| e.during(operation))?;
        drilled
            .edit_session(operation, &[], |op| cut_tools(op, &holes))
            .map_err(ModelError::provisional)?;
        let placed = locations
            .iter()
            .zip(&holes)
            .map(|(location, tool)| {
                let faces = drilled.bore_faces(&tool_faces(&drilled, [tool]), radius)?;
                drilled.place_thread(
                    operation,
                    &faces,
                    spec.clone(),
                    Placement::Located {
                        location: *location,
                        down: true,
                        depth: thread_depth,
                        ends: [entry, None],
                    },
                )
            })
            .collect::<Result<Vec<_>>>()
            .map_err(ModelError::provisional)?;
        self.record_placed(operation, &[], &holes, placed)
    }

    /// A rod of the thread's major diameter with its thread recorded over all its length: about
    /// the z axis, its middle at the origin, as [`cylinder`](Self::cylinder) places it. `ends` is
    /// how the thread ends at both ends, as [`ThreadOptions::ends`] says;
    /// [`ThreadEnd::Chamfer`] chamfers both ends. [`threads`](Self::threads) gives the thread.
    ///
    /// On the location's xy plane, the middle of the thread's ridge lies along the location's +x.
    ///
    /// A taper thread's rod is a cone of its taper, its small end at the bottom, at the thread's
    /// major diameter (a round crest cut as for a cylinder) at the gauge plane, the gauge length
    /// up from the bottom.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the spec is a custom groove
    /// or names an internal thread, the length is not positive, or the ends leave no room for the
    /// thread.
    pub fn threaded_rod(
        spec: impl IntoThreadSpec,
        length: f64,
        at: Option<&Location>,
        ends: Option<ThreadEnd>,
    ) -> Result<Part> {
        let operation = "threaded_rod";
        let spec = spec.into_thread_spec().map_err(|e| e.during(operation))?;
        positive(operation, &[length])?;
        let radius = blank_radius(operation, &spec, ThreadSide::External)?;
        let location = at.copied().unwrap_or(Location::IDENTITY);
        let taper = spec.standard().and_then(Spec::taper);
        let mut rod = match taper {
            None => Part::cylinder(radius, length, Some(&location)),
            // A cone from the small end at the bottom, at its crest at the gauge plane.
            Some(taper) => {
                let slope = golf_threads::Taper::RATE / 2.;
                Part::cone(
                    radius - slope * taper.gauge_length,
                    radius + slope * (length - taper.gauge_length),
                    length,
                    Some(&location),
                )
            }
        }
        .map_err(|e| e.during(operation))?;
        let kind = match taper {
            None => SurfaceKind::Cylinder,
            Some(_) => SurfaceKind::Cone,
        };
        let faces = rod.faces().filter_by(&rod, &crate::Filter::Surface(kind))?;
        let placed = rod.place_thread(
            operation,
            &faces,
            spec,
            Placement::Located {
                location,
                down: false,
                depth: None,
                ends: [ends, ends],
            },
        )?;
        let inputs = faces
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect::<Vec<_>>();
        rod.record_placed(operation, &inputs, &[], vec![placed])?;
        Ok(rod)
    }

    /// The part's threads, in key order.
    pub fn threads(&self) -> Vec<ModellingThread> {
        let at = self.part().key();
        let ids = self
            .part()
            .tracked::<ThreadNote>()
            .collect::<std::collections::HashMap<_, _>>();
        self.part()
            .threads()
            .filter_map(|(key, _)| Some(ModellingThread::restored(at, key, *ids.get(&key)?)))
            .collect()
    }

    /// Cuts the grooves of `threads`, or of every thread of the part where `threads` is empty, and
    /// removes their records, in one edit. Each groove is cut as [`thread_with`](Self::thread_with)
    /// asked on the cylinder as it is now: past an end that a later chamfer or fillet left open,
    /// and open or square at an end between pieces of the cylinder, or short of where the thread
    /// was to end, as the faces there leave it.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where a groove cuts through a
    ///   wall, so that the part would have more solids, or a chamfered end is no longer open; the
    ///   error names the thread, and the part is unchanged.
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) and [`NotFound`](crate::ErrorKind::NotFound)
    ///   for threads that are not this part's.
    /// - [`Failed`](crate::ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn model_threads(&mut self, threads: &[ModellingThread]) -> Result<ThreadEdit> {
        let operation = "model_threads";
        let all;
        let selected = if threads.is_empty() {
            all = self.threads();
            &all[..]
        } else {
            threads
        };
        let (keys, order) = self.thread_inputs(operation, selected)?;
        if keys.is_empty() {
            return Ok(ThreadEdit::default());
        }
        let cuts = keys
            .iter()
            .map(|&key| {
                let id = EntityId::of(EntityKind::Thread, key);
                let note = self.part().thread(key).map_err(|e| failed(operation, e))?;
                Placed::of(note)
                    .and_then(|placed| self.cut_plan(operation, &placed))
                    .map(|cuts| (Some(id), cuts))
                    .map_err(|e| e.input_records(self, [id]))
            })
            .collect::<Result<Vec<_>>>()?;
        let inputs = cuts.iter().filter_map(|(id, _)| *id).collect::<Vec<_>>();
        self.cut_threads(operation, &inputs, &cuts, &keys)
            .map(|edit| edit.in_order(&order))
    }

    // Cut each live annotation once, even if several inputs now identify it.
    fn thread_inputs(
        &self,
        operation: &'static str,
        threads: &[ModellingThread],
    ) -> Result<(Vec<ThreadKey>, Vec<usize>)> {
        let mut keys = Vec::new();
        let mut positions = std::collections::HashMap::new();
        let mut order = Vec::with_capacity(threads.len());
        let mut failure = None;
        for thread in threads {
            match thread.key_at(self, operation) {
                Ok(key) => order.push(*positions.entry(key).or_insert_with(|| {
                    keys.push(key);
                    keys.len() - 1
                })),
                Err(error) => error.selection(*thread).collect_selection(&mut failure),
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok((keys, order))
    }

    /// A copy of the part with every thread's groove cut, as [`model_threads`](Self::model_threads)
    /// cuts them; a copy of the part itself where it has no threads. The part keeps the copy, so
    /// asking again cuts nothing.
    ///
    /// # Errors
    ///
    /// The errors of [`fork`](Self::fork) and [`model_threads`](Self::model_threads).
    pub fn with_threads_modelled(&self) -> Result<Part> {
        if self.part().threads().next().is_none() {
            return self.fork();
        }
        if let Some((key, modelled)) = self.reads.threads_modelled.get()
            && *key == self.part().key()
        {
            return modelled.fork();
        }
        let mut modelled = self.fork()?;
        modelled.model_threads(&[])?;
        let copy = modelled.fork()?;
        let _ = self
            .reads
            .threads_modelled
            .set((self.part().key(), Box::new(modelled)));
        Ok(copy)
    }

    fn record_placed(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        holes: &[Part],
        placed: Vec<Placed>,
    ) -> Result<ThreadEdit> {
        let mut chamfers = Vec::new();
        let notes = placed
            .into_iter()
            .map(|mut p| {
                chamfers.push(std::mem::take(&mut p.chamfers));
                p.note(operation)
            })
            .collect::<Result<Vec<_>>>()?;
        let count = notes.len();
        let mut recorded = Vec::new();
        let changes = self.edit_tracked(operation, inputs, |op| {
            op.expect_new_threads(count);
            cut_tools(op, holes)?;
            recorded = record_notes(op, notes)?;
            chamfers.iter().try_for_each(|group| cut_tools(op, group))
        })?;
        // Finishing keeps a new annotation's key. Reused slots can put the new stable IDs
        // in a different order from the locations, so use the batch's insertion order.
        let at = self.part().key();
        let ids = self
            .part()
            .tracked::<ThreadNote>()
            .collect::<std::collections::HashMap<_, _>>();
        let groups = recorded
            .into_iter()
            .zip(&chamfers)
            .enumerate()
            .map(|(i, (key, tools))| {
                Ok(ThreadGroup {
                    thread: Some(ModellingThread::restored(
                        at,
                        key,
                        *ids.get(&key).ok_or_else(|| {
                            ModelError::new(
                                crate::ErrorKind::Failed,
                                operation,
                                "thread identity missing after finishing",
                            )
                        })?,
                    )),
                    drill_faces: tool_faces(self, holes.get(i)).into_vec(),
                    chamfer_faces: tool_faces(self, tools).into_vec(),
                    ..ThreadGroup::default()
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(ThreadEdit { changes, groups })
    }

    fn thread_selection(
        &self,
        operation: &'static str,
        input: impl ThreadFaces,
    ) -> Result<Vec<ModellingFace>> {
        let supplied = input.thread_faces(self, operation)?;
        let (keys, _) = self.face_keys(operation, &supplied)?;
        keys.into_iter()
            .map(|key| ModellingFace::new(self.part(), key))
            .collect()
    }

    /// The thread placed on the faces: every check that does not depend on what the part's later
    /// edits leave round the cylinder.
    fn place_thread(
        &self,
        operation: &'static str,
        faces: &[ModellingFace],
        spec: ThreadSpec,
        placement: Placement<'_>,
    ) -> Result<Placed> {
        let inputs = faces
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect::<Vec<_>>();
        let with_inputs = |e: ModelError| e.input_records(self, inputs.iter().copied());
        let bore = self.bore(operation, faces)?;
        if let Some(named) = spec.side().filter(|&named| named != bore.side) {
            return Err(with_inputs(ModelError::invalid(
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
            )));
        }
        check_shape(operation, &spec, &bore).map_err(with_inputs)?;
        if let Some(standard) = spec.standard()
            && bore.slope == 0.
        {
            check_diameter(
                operation,
                &spec,
                standard,
                bore.side,
                bore.radius,
                bore.tolerance,
            )
            .map_err(with_inputs)?;
        }
        let running = self.frame(operation, &bore, &placement)?;
        // How much the cone grows along the way the thread runs.
        let grows = bore.slope * running.plane.z_dir().dot(bore.axis.direction()).signum();
        if let Groove::Custom(custom) = &spec.0
            && custom.taper != 0.
            && (grows < 0.) != (custom.taper > 0.)
        {
            return Err(with_inputs(ModelError::invalid(
                operation,
                format!(
                    "a taper of {} degrees narrows from the end the thread starts at, and these \
                     faces {} from it: use a taper of {}",
                    custom.taper,
                    match grows < 0. {
                        true => "narrow",
                        false => "widen",
                    },
                    -custom.taper
                ),
            )));
        }
        let along = |p: Point3| running.plane.to_local(p).z;
        // The cylinder's ends in the running frame, the start end first.
        let mut ends_at = [running.start, 1 - running.start]
            .map(|end| along(bore.axis.origin() + bore.axis.direction() * bore.extent[end]));
        let Asked {
            mut band,
            ends: mut requested,
            through,
        } = asked(operation, ends_at, &placement).map_err(with_inputs)?;
        // The bore's end at each end of the band.
        let mut bore_ends = [running.start, 1 - running.start];
        // A standard taper thread's frame points to its cone's wide end.
        let flip = spec.standard().is_some() && grows < 0.;
        let plane = match flip {
            true => {
                ends_at = [-ends_at[1], -ends_at[0]];
                band = [-band[1], -band[0]];
                requested.reverse();
                bore_ends.reverse();
                Plane::new(
                    running.plane.origin(),
                    running.plane.x_dir(),
                    -running.plane.z_dir(),
                )
                .map_err(|e| e.during(operation))?
            }
            false => running.plane,
        };
        let cone = FrameCone {
            radius: bore.radius_near(plane.origin()),
            slope: match flip {
                true => -grows,
                false => grows,
            },
            gauge: gauge_plane(&spec, bore.side, band),
        };
        check_gauge(operation, &spec, bore.side, cone, bore.tolerance).map_err(with_inputs)?;
        let profile = Profile::new(operation, &spec, bore.side, cone).map_err(with_inputs)?;
        let at_end = [
            (band[0] - ends_at[0]).abs() <= JOIN,
            (band[1] - ends_at[1]).abs() <= JOIN,
        ];
        // The ends as a cut now would make them: a chamfer is refused at an end that is not open,
        // and run-outs need room for a full groove between them.
        let mut ends = [EndCut::Open; 2];
        let mut past = [0.; 2];
        for i in [0, 1] {
            let (opening, point) = match at_end[i] {
                true => (
                    self.opening(&bore, bore_ends[i], profile.reach(ends_at[i]))?,
                    self.point(&bore, bore_ends[i])?,
                ),
                false => (None, None),
            };
            (ends[i], past[i]) = end_cut(
                operation,
                EndRule::Own(requested[i]),
                opening.as_ref(),
                point,
            )
            .map_err(with_inputs)?;
        }
        let groove = match through {
            None => profile.phase,
            Some(point) => {
                let local = plane.to_local(point);
                let turned = real::atan2(local.y, local.x) / core::f64::consts::TAU;
                // The ridge's middle at the point, so the groove's half a pitch on.
                local.z - profile.hand * profile.lead() * turned + profile.pitch / 2.
            }
        };
        let plan = Plan {
            profile: &profile,
            band,
            ends,
            past,
            phase: groove,
        };
        plan.sweep(operation).map_err(with_inputs)?;
        let at = plane.location().map_err(|e| e.during(operation))?;
        let chamfers = plan
            .chamfers()
            .and_then(|tools| {
                tools
                    .into_iter()
                    .map(|mut tool| tool.move_by(&at).map(|()| tool))
                    .collect::<Result<Vec<_>>>()
            })
            .map_err(|e| e.during(operation))?;
        let bound = |i: usize| match at_end[i] {
            true => ThreadBound::End(band[i]),
            false => ThreadBound::At(band[i]),
        };
        Ok(Placed {
            faces: faces
                .iter()
                .map(|face| face.key_at(self, operation))
                .collect::<Result<_>>()?,
            radius: cone.radius,
            slope: cone.slope,
            side: bore.side,
            frame: plane,
            band: [bound(0), bound(1)],
            ends: requested,
            groove,
            spec,
            chamfers,
        })
    }

    /// The grooves that cut the placed thread from the part as it is now: one for each piece of
    /// its cylinder that its band covers.
    fn cut_plan(&self, operation: &'static str, placed: &Placed) -> Result<Vec<ThreadCut>> {
        let faces = placed
            .faces
            .iter()
            .map(|&key| ModellingFace::new(self.part(), key))
            .collect::<Result<Vec<_>>>()?;
        let plane = placed.frame;
        let along = |p: Point3| plane.to_local(p).z;
        let band = placed.band.map(ThreadBound::at);
        let mut pieces = self
            .cylinder_pieces(&faces)?
            .into_iter()
            .map(|piece| {
                let bore = self.bore(operation, &piece)?;
                let start = match bore.axis.direction().dot(plane.z_dir()) > 0. {
                    true => 0,
                    false => 1,
                };
                // The piece's ends along the frame's z, the lower first.
                let span = [start, 1 - start].map(|end| {
                    along(bore.axis.origin() + bore.axis.direction() * bore.extent[end])
                });
                Ok((bore, start, span))
            })
            .collect::<Result<Vec<_>>>()?;
        pieces.retain(|(_, _, [low, high])| high.min(band[1]) - low.max(band[0]) > JOIN);
        pieces.sort_by(|a, b| a.2[0].total_cmp(&b.2[0]));
        let at = plane.location().map_err(|e| e.during(operation))?;
        let last = pieces.len().saturating_sub(1);
        pieces
            .iter()
            .enumerate()
            .map(|(k, (bore, start, span))| {
                // A taper thread's groove follows the cone as it is now; a parallel one is cut
                // to the cylinder it was placed on.
                let cone = match placed.slope {
                    0. => FrameCone {
                        radius: placed.radius,
                        slope: 0.,
                        gauge: 0.,
                    },
                    _ => FrameCone {
                        radius: bore.radius_near(plane.origin()),
                        slope: bore.slope * plane.z_dir().dot(bore.axis.direction()).signum(),
                        gauge: gauge_plane(
                            &placed.spec,
                            placed.side,
                            placed.band.map(ThreadBound::at),
                        ),
                    },
                };
                let profile = Profile::new(operation, &placed.spec, placed.side, cone)?;
                let mut ends = [EndCut::Open; 2];
                let mut past = [0.; 2];
                for i in [0, 1] {
                    let reaches = match i {
                        0 => span[0] <= band[0] + JOIN,
                        _ => span[1] >= band[1] - JOIN,
                    };
                    let outermost = [k == 0, k == last][i];
                    let (rule, at_end) = match (reaches, outermost, placed.band[i]) {
                        (true, _, _) => (
                            EndRule::Own(placed.ends[i]),
                            (span[i] - band[i]).abs() <= JOIN,
                        ),
                        // An end that follows the cylinder's end follows it in.
                        (false, true, ThreadBound::End(_)) => (EndRule::Own(placed.ends[i]), true),
                        (false, _, _) => (EndRule::Interrupted, true),
                    };
                    let bore_end = [*start, 1 - *start][i];
                    let (opening, point) = match at_end {
                        true => (
                            self.opening(bore, bore_end, profile.reach(span[i]))?,
                            self.point(bore, bore_end)?,
                        ),
                        false => (None, None),
                    };
                    (ends[i], past[i]) = end_cut(operation, rule, opening.as_ref(), point)?;
                }
                let plan = Plan {
                    profile: &profile,
                    band: [span[0].max(band[0]), span[1].min(band[1])],
                    ends,
                    past,
                    phase: placed.groove,
                };
                let (mut tools, chamfers) =
                    plan.tools(operation).map_err(|e| e.during(operation))?;
                tools
                    .iter_mut()
                    .try_for_each(|tool| tool.move_by(&at))
                    .map_err(|e| e.during(operation))?;
                Ok(ThreadCut {
                    selected: faces
                        .iter()
                        .copied()
                        .filter(|f| bore.faces.contains(&f.debug_record_key()))
                        .collect(),
                    frame: plane,
                    slope: profile.slope,
                    at: profile.at,
                    // A near-nominal shaft or bore keeps its measured radius unless turned.
                    crest: profile.turn.unwrap_or(profile.face),
                    peak: placed
                        .spec
                        .standard()
                        .map(|s| crest(s, bore.side).peak)
                        .unwrap_or(profile.close),
                    root: profile.close - profile.sense * profile.depth,
                    side: bore.side,
                    tools,
                    chamfers,
                    depth: profile.depth + profile.turned,
                })
            })
            .collect()
    }

    /// Removes the records `removed` and cuts each thread's grooves from
    /// the part, in one edit. A groove that cuts the part into more solids is refused, naming its
    /// thread where it has one, and the part is left as it was.
    fn cut_threads(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        threads: &[(Option<EntityId>, Vec<ThreadCut>)],
        removed: &[ThreadKey],
    ) -> Result<ThreadEdit> {
        let mut split = None;
        let result = self.edit_tracked(operation, inputs, |op| {
            // The records go first: the cuts would otherwise carry them onto what is left of
            // their cylinders.
            if !removed.is_empty() {
                let mut batch = op.batch()?;
                removed
                    .iter()
                    .try_for_each(|&key| batch.remove_thread(key))?;
                batch.materialize()?;
            }
            let solids = op.part()?.bodies().count();
            for (id, cuts) in threads {
                for cut in cuts {
                    cut_tools(op, &cut.tools)?;
                    let after = op.part()?.bodies().count();
                    if after > solids {
                        split = Some((*id, cut.depth, solids, after));
                        return Err(golf_ops::OpError::Unsupported(
                            "a thread that cuts a part in two",
                        ));
                    }
                }
            }
            Ok(())
        });
        match split {
            Some((id, depth, solids, after)) => {
                let groove =
                    id.map_or_else(|| "the groove".to_owned(), |id| format!("{id}'s groove"));
                Err(ModelError::invalid(
                    operation,
                    format!(
                        "{groove} is {} deep and cuts through a wall: the part would have \
                         {after} solids, not {solids}",
                        mm(depth)
                    ),
                )
                .input_records(self, id.map_or_else(|| inputs.to_vec(), |id| vec![id])))
            }
            None => {
                let changes = result?;
                let groups = threads
                    .iter()
                    .map(|(_, cuts)| {
                        let mut group = ThreadGroup::default();
                        for cut in cuts {
                            cut.add_faces(self, &mut group);
                        }
                        group
                    })
                    .collect();
                Ok(ThreadEdit { changes, groups })
            }
        }
    }

    /// The faces in groups that neighbour each other through their edges, in the order of their
    /// first faces.
    pub(crate) fn cylinder_pieces(
        &self,
        faces: &[ModellingFace],
    ) -> Result<Vec<Vec<ModellingFace>>> {
        let edges = faces
            .iter()
            .map(|face| {
                face.edges(self).map(|edges| {
                    edges
                        .iter()
                        .map(ModellingEdge::debug_record_key)
                        .collect::<HashSet<_>>()
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut reached = vec![false; faces.len()];
        let mut pieces = Vec::new();
        for first in 0..faces.len() {
            if reached[first] {
                continue;
            }
            reached[first] = true;
            let mut piece = vec![first];
            let mut stack = vec![first];
            while let Some(i) = stack.pop() {
                for j in 0..faces.len() {
                    if !reached[j] && !edges[i].is_disjoint(&edges[j]) {
                        reached[j] = true;
                        piece.push(j);
                        stack.push(j);
                    }
                }
            }
            piece.sort_unstable();
            pieces.push(piece.into_iter().map(|i| faces[i]).collect());
        }
        Ok(pieces)
    }

    /// The cylinder the faces make.
    pub(crate) fn bore(&self, operation: &'static str, faces: &[ModellingFace]) -> Result<Bore> {
        let ids = faces
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect::<HashSet<_>>();
        let not_one = |why: &str| {
            ModelError::invalid(
                operation,
                format!("the faces to thread must make one cylinder or cone: {why}"),
            )
            .selections(faces.iter().copied().map(crate::EntityHandle::Face))
        };
        let [first, rest @ ..] = faces else {
            return Err(ModelError::invalid(operation, "no faces to thread"));
        };
        let view = first.view(self, operation)?;
        let Some(round) = self.round_surface(operation, first)? else {
            return Err(not_cylinder(operation, self, first)?);
        };
        let (origin, direction) = (round.axis.origin(), round.axis.direction());
        let x_dir = round.x_dir;
        let axis = round.axis;
        let (radius, slope) = (round.radius, round.slope);
        for face in rest {
            let Some(other) = self.round_surface(operation, face)? else {
                return Err(not_cylinder(operation, self, face)?);
            };
            let along = other.axis.direction().dot(direction).signum();
            if (other.radius_near(origin) - radius).abs() > JOIN
                || (other.slope * along - slope).abs() > ANGULAR_TOLERANCE
                || !first.is_coaxial(self, face, None)?
            {
                return Err(not_one(
                    "the faces are not of one radius and taper about one axis",
                ));
            }
        }
        if self.cylinder_pieces(faces)?.len() > 1 {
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
                beyond: self.beyond(faces, &ids, &axis, radius + slope * at, at)?,
                outward,
            })
        };
        let ends = [end(extent[0], -direction)?, end(extent[1], direction)?];
        let tolerance = faces.iter().try_fold(0_f64, |most, face| -> Result<f64> {
            let key = face.key_at(self, operation)?;
            let kernel = self.part().face(key).map_err(|e| failed(operation, e))?;
            Ok(most.max(kernel.tolerance()))
        })?;
        Ok(Bore {
            tolerance,
            axis,
            radius,
            slope,
            side,
            extent,
            x_dir: (x_dir - direction * x_dir.dot(direction)).normalize(),
            ends,
            faces: ids,
        })
    }

    /// The face's surface where it is a cylinder or a cone, in the part's frame; `None` for other
    /// surfaces.
    fn round_surface(
        &self,
        operation: &'static str,
        face: &ModellingFace,
    ) -> Result<Option<RoundSurface>> {
        let surface = face
            .view(self, operation)?
            .surface()
            .map_err(|e| ModelError::new(crate::ErrorKind::Failed, operation, e.to_string()))?;
        let (radius, slope) = match &**surface.geometry {
            Surface::Cylinder(cylinder) => (cylinder.radius(), 0.),
            Surface::Cone(cone) => (cone.radius(), cone.slope()),
            _ => return Ok(None),
        };
        let placement = surface.isometry;
        let axis = Axis::new(
            placement.translation(),
            placement.transform_vector(Vector3::Z),
        )
        .map_err(ModelError::geometry)?;
        let x_dir = placement.transform_vector(Vector3::X);
        let x_dir = (x_dir - axis.direction() * x_dir.dot(axis.direction())).normalize();
        Ok(Some(RoundSurface {
            axis,
            radius,
            slope,
            x_dir,
        }))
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
        // `radius` is the faces' radius at `at`.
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
                        .filter(|f| !ids.contains(&f.debug_record_key()))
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
        let radius = bore.radius_at(bore.extent[end]);
        let mut queue = bore_end.beyond.clone();
        let mut seen = HashSet::new();
        let (mut ends, mut past) = (Vec::new(), Vec::new());
        let mut beyond: f64 = 0.;
        while let Some(face) = queue.pop() {
            if bore.faces.contains(&face.debug_record_key())
                || !seen.insert(face.debug_record_key())
            {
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
                // So would the thread's cone going on.
                SurfaceKind::Cone if bore.slope != 0. => {
                    if let Some(cone) = self.round_surface("thread", &face)? {
                        let along = cone.axis.direction().dot(direction).signum();
                        if (cone.slope * along - bore.slope).abs() <= ANGULAR_TOLERANCE
                            && (cone.radius_near(centre) - radius).abs() <= JOIN
                        {
                            return Ok(None);
                        }
                    }
                }
                _ => {}
            }
            for edge in face.edges(self)?.iter() {
                for t in [0., 0.25, 0.5, 0.75, 1.] {
                    let p = edge.point_at(self, t)?;
                    let r = radius_of(p);
                    let rises = match bore.side {
                        ThreadSide::External => r > radius + JOIN,
                        ThreadSide::Internal => r < radius - JOIN,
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

    /// How far past the end `end` of a shaft's cylinder its point is, when the only face past
    /// that end is a cone on the same axis, which goes on from the cylinder's radius and closes
    /// to a point on the axis.
    fn point(&self, bore: &Bore, end: usize) -> Result<Option<f64>> {
        if bore.side != ThreadSide::External || bore.slope != 0. {
            return Ok(None);
        }
        let bore_end = &bore.ends[end];
        let keys: HashSet<_> = bore_end
            .beyond
            .iter()
            .map(ModellingFace::debug_record_key)
            .collect();
        let face = match (bore_end.beyond.first(), keys.len()) {
            (Some(face), 1) => face,
            _ => return Ok(None),
        };
        if face.kind(self)? != SurfaceKind::Cone {
            return Ok(None);
        }
        let Some(cone) = self.round_surface("thread", face)? else {
            return Ok(None);
        };
        let (origin, direction) = (bore.axis.origin(), bore.axis.direction());
        let outward = bore.ends[end].outward;
        let centre = origin + direction * bore.extent[end];
        let off = cone.axis.origin() - origin;
        let coaxial = cone.axis.direction().dot(direction).abs() >= 1. - ANGULAR_TOLERANCE
            && (off - direction * off.dot(direction)).length() <= JOIN;
        // How much the cone's radius falls for each millimetre outward.
        let fall = -cone.slope * cone.axis.direction().dot(outward).signum();
        if !coaxial
            || fall <= ANGULAR_TOLERANCE
            || (cone.radius_near(centre) - bore.radius).abs() > JOIN
        {
            return Ok(None);
        }
        // The face reaches the apex.
        let apex = bore.radius / fall;
        let tip = centre + outward * apex;
        Ok(((face.closest_point(self, tip)? - tip).length() <= JOIN).then_some(apex))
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
                        let key = edge.key_at(self, operation)?;
                        let edge = ModellingEdge::new(self.part(), key)?;
                        let wrong = || {
                            ModelError::invalid(
                                operation,
                                "the start edge must be a circle round an end of the cylinder",
                            )
                            .selection(edge)
                        };
                        if edge.kind(self)? != CurveKind::Circle {
                            return Err(wrong());
                        }
                        let [p, _] = edge.ends(self)?;
                        let t = (p - origin).dot(direction);
                        let off = p - origin - direction * t;
                        if edge
                            .radius(self)?
                            .is_none_or(|r| (r - bore.radius_at(t)).abs() > JOIN)
                            || (off.length() - bore.radius_at(t)).abs() > JOIN
                        {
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

/// The error for a face to thread that is neither a cylinder nor a cone, naming it and its kind.
fn not_cylinder(operation: &'static str, part: &Part, face: &ModellingFace) -> Result<ModelError> {
    let kind = format!("{:?}", face.kind(part)?).to_lowercase();
    Ok(ModelError::invalid(
        operation,
        format!(
            "the faces to thread must make one cylinder, or one cone for a taper thread: {} is a \
             {kind}",
            face.debug_record_key()
        ),
    )
    .selection(*face))
}

/// How far past an open end of a hole [`Part::bore_clearance`]'s tool reaches, as a share of the
/// clearance radius. A design value: it keeps the tool's end off the part's face there.
const CLEARANCE_PAST_OPEN_END: f64 = 0.5;

/// The size of a clearance hole for [`Part::bore_clearance`]: a fit for each thread's size, or a
/// diameter in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClearanceSize {
    /// The standard's hole of the fit for each thread's size, as
    /// [`ThreadSpec::clearance_diameter`] gives it.
    Fit(ClearanceFit),
    /// A diameter in millimetres, for threads of one size.
    Diameter(f64),
}

impl From<ClearanceFit> for ClearanceSize {
    fn from(fit: ClearanceFit) -> Self {
        Self::Fit(fit)
    }
}

impl From<f64> for ClearanceSize {
    fn from(diameter: f64) -> Self {
        Self::Diameter(diameter)
    }
}

impl Part {
    /// Opens each of the internal `threads` to a clearance hole, as for the parts a bolt passes
    /// through, in one edit: every hole's cylinder on the thread's axis that is narrower than the
    /// clearance hole is bored to it over its length, and through the open ends of the hole. The
    /// threads' records go, and the edit's changes field
    /// [`dropped_threads`](crate::Changes::dropped_threads) lists them.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) for an external thread; for a
    ///   diameter that is not larger than a thread's major diameter (the error names both), or
    ///   given for threads of different sizes (one call each); and for a fit
    ///   [`ThreadSpec::clearance_diameter`] refuses.
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) and [`NotFound`](crate::ErrorKind::NotFound)
    ///   for threads that are not this part's.
    /// - [`Failed`](crate::ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn bore_clearance(
        &mut self,
        threads: &[ModellingThread],
        size: impl Into<ClearanceSize>,
    ) -> Result<ThreadEdit> {
        let operation = "bore_clearance";
        let size = size.into();
        let (keys, order) = self.thread_inputs(operation, threads)?;
        let notes = keys
            .iter()
            .map(|&key| {
                Ok((
                    EntityId::of(EntityKind::Thread, key),
                    self.part()
                        .thread(key)
                        .map_err(|e| failed(operation, e))?
                        .clone(),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let nominal = |note: &ThreadNote| note.spec.basic_diameters(ThreadSide::External).major;
        let name = |note: &ThreadNote| ThreadSpec(Groove::Standard(note.spec)).name();
        if let Some((id, _)) = notes
            .iter()
            .find(|(_, note)| note.side == ThreadSide::External)
        {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "{id} is an external thread; bore_clearance opens internal threads, the \
                     holes a bolt passes through"
                ),
            )
            .input_records(self, [*id]));
        }
        if let ClearanceSize::Diameter(diameter) = size {
            positive(operation, &[diameter])?;
            if let [(_, first), rest @ ..] = notes.as_slice()
                && let Some((_, other)) = rest.iter().find(|(_, note)| {
                    (nominal(note) - nominal(first)).abs()
                        > rounding::of(nominal(note).max(nominal(first)))
                })
            {
                return Err(ModelError::invalid(
                    operation,
                    format!(
                        "the threads are {} and {}: give a diameter for one size at a time",
                        name(first),
                        name(other)
                    ),
                )
                .input_records(self, notes.iter().map(|(id, _)| *id)));
            }
        }
        let mut tools = Vec::new();
        for (id, note) in &notes {
            let spec = ThreadSpec(Groove::Standard(note.spec));
            let diameter = match size {
                ClearanceSize::Fit(fit) => spec
                    .clearance_diameter(fit)
                    .map_err(|e| e.during(operation).input_records(self, [*id]))?,
                ClearanceSize::Diameter(diameter) => diameter,
            };
            if diameter <= nominal(note) {
                return Err(ModelError::invalid(
                    operation,
                    format!(
                        "a clearance hole of diameter {} is not larger than {}'s major diameter, \
                         {}",
                        mm(diameter),
                        name(note),
                        mm(nominal(note))
                    ),
                )
                .input_records(self, [*id]));
            }
            let frame = Plane::from_location(&Location::from_pose(*note.frame.raw())?);
            tools.push(self.clearance_tools(operation, &frame, diameter / 2.)?);
        }
        let inputs = notes.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        if inputs.is_empty() {
            return Ok(ThreadEdit::default());
        }
        let changes = self.edit_tracked(operation, &inputs, |op| {
            tools.iter().try_for_each(|group| cut_tools(op, group))
        })?;
        let groups = tools
            .iter()
            .map(|group| ThreadGroup {
                clearance_faces: tool_faces(self, group).into_vec(),
                ..ThreadGroup::default()
            })
            .collect();
        Ok(ThreadEdit { changes, groups }.in_order(&order))
    }

    /// The cylinders that bore every hole about the frame's z axis narrower than `radius` to it:
    /// one over each run of such holes along the axis, reaching past their open ends.
    fn clearance_tools(
        &self,
        operation: &'static str,
        frame: &Plane,
        radius: f64,
    ) -> Result<Vec<Part>> {
        let (origin, direction) = (frame.origin(), frame.z_dir());
        let narrower = |face: &ModellingFace| -> Result<bool> {
            if face.kind(self)? != SurfaceKind::Cylinder
                || face.radius(self)?.is_none_or(|r| r >= radius - JOIN)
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
            .filter_map(|face| narrower(&face).map(|yes| yes.then_some(face)).transpose())
            .collect::<Result<Vec<_>>>()?;
        let along = |p: Point3| (p - origin).dot(direction);
        let open = |end: &BoreEnd| -> Result<bool> {
            if end.beyond.is_empty() {
                return Ok(false);
            }
            end.beyond.iter().try_fold(true, |all, face| {
                Ok(all
                    && face.kind(self)? == SurfaceKind::Plane
                    && face.normal(self)?.dot(end.outward) >= 1. - ANGULAR_TOLERANCE)
            })
        };
        // Each hole's run along the axis, lower end first, with whether each end is open.
        let mut runs = Vec::new();
        for piece in self.cylinder_pieces(&faces)? {
            let bore = self.bore(operation, &piece)?;
            if bore.side != ThreadSide::Internal {
                continue;
            }
            let at = bore
                .extent
                .map(|t| along(bore.axis.origin() + bore.axis.direction() * t));
            let opens = [open(&bore.ends[0])?, open(&bore.ends[1])?];
            runs.push(match at[0] <= at[1] {
                true => ([at[0], at[1]], opens),
                false => ([at[1], at[0]], [opens[1], opens[0]]),
            });
        }
        runs.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        let mut merged: Vec<([f64; 2], [bool; 2])> = Vec::new();
        for (span, opens) in runs {
            match merged.last_mut() {
                Some((last, last_opens)) if span[0] <= last[1] + JOIN => {
                    if span[1] > last[1] {
                        last[1] = span[1];
                        last_opens[1] = opens[1];
                    }
                }
                _ => merged.push((span, opens)),
            }
        }
        let past = CLEARANCE_PAST_OPEN_END * radius;
        let at = frame.location().map_err(|e| e.during(operation))?;
        merged
            .into_iter()
            .map(|([low, high], [open_low, open_high])| {
                let low = low - if open_low { past } else { 0. };
                let high = high + if open_high { past } else { 0. };
                let middle = Location::translation(0., 0., (low + high) / 2.)?;
                Part::cylinder(radius, high - low, Some(&(at * middle)?))
            })
            .collect::<Result<Vec<_>>>()
            .map_err(|e| e.during(operation))
    }
}

/// The radius `threaded_rod` and `tapped_hole` make their cylinder: the thread's crest, a round
/// crest cut as [`Spec::blank_diameter`] says. A taper thread's is at its gauge plane.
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
    let peak = match side {
        ThreadSide::External => d.major / 2.,
        ThreadSide::Internal => d.minor / 2.,
    };
    Crest {
        peak,
        flat: spec.blank_diameter(side) / 2.,
    }
}

fn half_angle(form: Form) -> f64 {
    (form.flank_angle() / 2.).to_radians()
}

/// The results of one threading operation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadEdit {
    /// All changes, including drilling and finishing.
    pub changes: crate::Changes,
    /// One group per input, in caller order, including repeated inputs.
    pub groups: Vec<ThreadGroup>,
}

impl ThreadEdit {
    fn in_order(mut self, order: &[usize]) -> Self {
        if self.groups.len() != order.len() {
            self.groups = order.iter().map(|&i| self.groups[i].clone()).collect();
        }
        self
    }
}

/// Handles for one cylinder, drilling location or selected thread. Unused roles are empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadGroup {
    /// The new annotation when recording a thread or tapping a hole.
    pub thread: Option<ModellingThread>,
    /// Faces left by the drill, including a blind floor.
    pub drill_faces: Vec<ModellingFace>,
    /// Surviving faces of the finishing chamfers.
    pub chamfer_faces: Vec<ModellingFace>,
    /// Faces of the opened clearance bore.
    pub clearance_faces: Vec<ModellingFace>,
    /// The sides of the physical groove.
    pub flanks: Vec<ModellingFace>,
    /// Faces at the larger diameter.
    pub major_faces: Vec<ModellingFace>,
    /// Faces at the smaller diameter.
    pub minor_faces: Vec<ModellingFace>,
    /// Faces where the groove rises out of the material.
    pub run_out: Vec<ModellingFace>,
}

/// A thread planned on a part, to cut from it.
struct ThreadCut {
    selected: Vec<ModellingFace>,
    /// The thread's frame, in the part's frame.
    frame: Plane,
    /// How much the radii below grow for each millimetre along the frame's z.
    slope: f64,
    /// Where along the frame's z the radii below are.
    at: f64,
    crest: f64,
    /// A round crest's peak lies beyond the flat cut across it.
    peak: f64,
    root: f64,
    side: ThreadSide,
    /// The solids to cut, in order, in the part's frame.
    tools: Vec<Part>,
    chamfers: std::ops::Range<usize>,
    /// How far below the cylinder's face the groove reaches.
    depth: f64,
}

impl ThreadCut {
    fn add_faces(&self, part: &Part, result: &mut ThreadGroup) {
        let tools = self
            .tools
            .iter()
            .map(|tool| tool.part().key())
            .collect::<HashSet<_>>();
        let faces = crate::edits::source_faces(part, |key, entity| {
            matches!(entity, Entity::Face(_))
                && (tools.contains(&key)
                    || self.selected.iter().any(|face| {
                        face.read_at() == key && Entity::Face(face.selected_key()) == entity
                    }))
        });
        result
            .chamfer_faces
            .extend(tool_faces(part, &self.tools[self.chamfers.clone()]));
        let (crest, root) = match self.side {
            ThreadSide::External => (&mut result.major_faces, &mut result.minor_faces),
            ThreadSide::Internal => (&mut result.minor_faces, &mut result.major_faces),
        };
        // A point given in a face's surface's frame, as its distance from the thread's axis and
        // where it is along the thread's frame's z.
        let in_frame = |face: ModellingFace, local: Point3| -> Option<(f64, f64)> {
            let key = face.selected_key();
            let record = part.part().face_record(key).ok()?;
            let body = part.part().body_placement(Entity::Face(key)).ok()?.rigid();
            let q = self
                .frame
                .to_local(body * (record.surface_local().isometry * local));
            Some((real::hypot(q.x, q.y), q.z))
        };
        // The radius `r`, given at `at`, at `z`.
        let grown = |r: f64, z: f64| r + self.slope * (z - self.at);
        for &face in faces.iter() {
            let Ok(record) = part.part().face_record(face.selected_key()) else {
                continue;
            };
            match record.surface_local().geometry.as_ref() {
                Surface::Cone(c) if self.slope != 0. => {
                    let Some((r, z)) = in_frame(face, Point3::new(c.radius(), 0., 0.)) else {
                        continue;
                    };
                    let crest_at = grown(self.crest, z);
                    let root_at = grown(self.root, z);
                    if (r - crest_at).abs() <= rounding::of(crest_at) {
                        crest.push(face);
                    } else if (r - root_at).abs() <= rounding::of(root_at) {
                        root.push(face);
                    }
                }
                Surface::Cylinder(c)
                    if (c.radius() - self.crest).abs() <= rounding::of(self.crest) =>
                {
                    crest.push(face)
                }
                Surface::Cylinder(c)
                    if (c.radius() - self.root).abs() <= rounding::of(self.root) =>
                {
                    root.push(face)
                }
                // Only the run-out sweeps move out from the axis faster or slower than the cone.
                Surface::Helicoid(h)
                    if ((h.drift() / h.rise()).abs() - self.slope.abs()).abs()
                        > ANGULAR_TOLERANCE =>
                {
                    result.run_out.push(face)
                }
                Surface::Helicoid(h) => {
                    // The rounded crest and root of a Whitworth profile follow circular arcs.
                    let profile = h.profile();
                    if let Curve::Circle(circle) = profile.curve() {
                        // The arc's centre, in the plane of distance from the axis and height
                        // along it, at the angle 0.
                        let centre = profile.isometry() * Point2::ZERO;
                        let (centre, z) = match self.slope {
                            0. => (centre.x, self.at),
                            _ => match in_frame(face, Point3::new(centre.x, 0., centre.y)) {
                                Some(at) => at,
                                None => continue,
                            },
                        };
                        let reaches = |radius: f64| {
                            let radius = grown(radius, z);
                            ((centre - radius).abs() - circle.radius()).abs()
                                <= rounding::of(centre.abs().max(radius))
                        };
                        if reaches(self.root) {
                            root.push(face);
                            continue;
                        }
                        if reaches(self.peak) {
                            crest.push(face);
                            continue;
                        }
                    }
                    result.flanks.push(face);
                }
                _ => {}
            }
        }
    }
}

/// How a thread is placed on its cylinder.
enum Placement<'a> {
    /// From an end of the cylinder, as `thread_with`'s options say.
    Options(&'a ThreadOptions),
    /// From a location's xy plane along its z, or its -z where `down`, for `depth` or to the end
    /// of the cylinder, ending as `ends` asks; the location's +x is the reference.
    Located {
        location: Location,
        down: bool,
        depth: Option<f64>,
        ends: [Option<ThreadEnd>; 2],
    },
}

/// A thread placed on a part's cylinder: what cutting it needs, other than the faces round the
/// cylinder when it is cut.
struct Placed {
    spec: ThreadSpec,
    /// The cylinder's faces.
    faces: Vec<FaceKey>,
    side: ThreadSide,
    /// The radius of the cylinder, or of the cone in the frame's xy plane.
    radius: f64,
    /// How much the cone's radius grows for each millimetre along the frame's z: 0 for a
    /// cylinder.
    slope: f64,
    /// In the part's frame: its origin on the axis, z along the axis the way the thread runs (for
    /// a standard taper thread, towards the cone's wide end), x where the reference ridge or
    /// groove crosses the xy plane.
    frame: Plane,
    /// Along the frame's z, the start first.
    band: [ThreadBound; 2],
    ends: [Option<ThreadEnd>; 2],
    /// Where the middle of the first start's groove crosses the frame's +x side, along its z.
    groove: f64,
    /// The solids that chamfer its [`ThreadEnd::Chamfer`] ends, in the part's frame, to cut when
    /// it is recorded.
    chamfers: Vec<Part>,
}

impl Placed {
    /// The record of the placed thread.
    fn note(self, operation: &'static str) -> Result<ThreadNote> {
        let Groove::Standard(spec) = self.spec.0 else {
            return Err(ModelError::invalid(
                operation,
                "a custom groove has no designation to record",
            ));
        };
        Ok(ThreadNote {
            faces: self.faces,
            phase: self.groove - groove_after_ridge(self.side, spec.pitch()),
            spec,
            side: self.side,
            frame: self.frame.location()?.pose(),
            radius: self.radius,
            band: self.band,
            ends: self.ends.map(|end| end.map(ThreadEnd::kernel)),
        })
    }

    /// The thread a record holds.
    fn of(note: &ThreadNote) -> Result<Self> {
        Ok(Self {
            spec: ThreadSpec(Groove::Standard(note.spec)),
            faces: note.faces.clone(),
            side: note.side,
            radius: note.radius,
            slope: note.slope(),
            frame: Plane::from_location(&Location::from_pose(*note.frame.raw())?),
            band: note.band,
            ends: note.ends.map(|end| end.map(ThreadEnd::of)),
            groove: note.phase + groove_after_ridge(note.side, note.spec.pitch()),
            chamfers: Vec::new(),
        })
    }
}

/// How far along the axis the middle of the groove a record's phase names is from the middle of
/// the ridge `threaded_rod` puts on its +x: half a pitch on an external thread, whose phase names
/// its ridge, and none on an internal one, whose phase names its groove.
fn groove_after_ridge(side: ThreadSide, pitch: f64) -> f64 {
    match side {
        ThreadSide::External => pitch / 2.,
        ThreadSide::Internal => 0.,
    }
}

impl ThreadEnd {
    fn kernel(self) -> golf_core::part::ThreadEnd {
        match self {
            ThreadEnd::Through => golf_core::part::ThreadEnd::Through,
            ThreadEnd::RunOut => golf_core::part::ThreadEnd::RunOut,
            ThreadEnd::Chamfer => golf_core::part::ThreadEnd::Chamfer,
        }
    }

    fn of(end: golf_core::part::ThreadEnd) -> Self {
        match end {
            golf_core::part::ThreadEnd::Through => ThreadEnd::Through,
            golf_core::part::ThreadEnd::RunOut => ThreadEnd::RunOut,
            golf_core::part::ThreadEnd::Chamfer => ThreadEnd::Chamfer,
        }
    }
}

/// What decides how one end of a piece of a thread is cut.
#[derive(Clone, Copy)]
enum EndRule {
    /// The thread's own end, cut as asked, or where nothing was asked, open where the end is open
    /// and run out where it is not.
    Own(Option<ThreadEnd>),
    /// An end between pieces of the thread's cylinder, or short of where the thread was placed to
    /// end: open where the end is open, square where it is not.
    Interrupted,
}

/// How an end is cut by `rule`, given what is past it, and how far past the end its faces reach:
/// those of an open end, or the point of a pointed one.
fn end_cut(
    operation: &'static str,
    rule: EndRule,
    opening: Option<&Opening>,
    point: Option<f64>,
) -> Result<(EndCut, f64)> {
    if let (EndRule::Own(None | Some(ThreadEnd::Through)), Some(point)) = (rule, point) {
        return Ok((EndCut::Point, point));
    }
    let past = opening.map_or(0., |o| o.beyond);
    // An end already chamfered or rounded keeps its own.
    let shaped = past > JOIN;
    let cut = match (rule, opening.is_some()) {
        (EndRule::Interrupted, true) => EndCut::Open,
        (EndRule::Interrupted, false) => EndCut::Square,
        (EndRule::Own(None | Some(ThreadEnd::Through)), true) => EndCut::Open,
        (EndRule::Own(Some(ThreadEnd::Chamfer)), true) if shaped => EndCut::Open,
        (EndRule::Own(Some(ThreadEnd::Chamfer)), true) => EndCut::Chamfer,
        (EndRule::Own(Some(ThreadEnd::Through)), false) => EndCut::Square,
        (EndRule::Own(Some(ThreadEnd::RunOut)), _) | (EndRule::Own(None), false) => EndCut::RunOut,
        (EndRule::Own(Some(ThreadEnd::Chamfer)), false) => {
            return Err(ModelError::invalid(
                operation,
                "a chamfered end must be an open end of the cylinder",
            ));
        }
    };
    Ok((cut, past))
}

/// What a placement asks of a thread.
struct Asked {
    /// Along the frame's z, the start first.
    band: [f64; 2],
    ends: [Option<ThreadEnd>; 2],
    /// A point the middle of a ridge passes through.
    through: Option<Point3>,
}

/// What `placement` asks, with the cylinder's ends at `ends_at` along the frame's z, the start
/// end first.
fn asked(operation: &'static str, ends_at: [f64; 2], placement: &Placement<'_>) -> Result<Asked> {
    match placement {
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
            Ok(Asked {
                band: [0., length.min(whole)],
                ends: options.ends,
                through: options.through,
            })
        }
        Placement::Located {
            depth, down, ends, ..
        } => {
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
            Ok(Asked {
                band: [low, high],
                ends: *ends,
                through: None,
            })
        }
    }
}

fn cut_tools(operation: &mut golf_core::part::Operation, tools: &[Part]) -> Result<(), OpError> {
    tools.iter().try_for_each(|tool| {
        golf_ops::apply_booleans(operation, &[tool.part()], golf_ops::BooleanOp::Cut)
    })
}

/// Adds the threads to the operation's part on their faces, and gives their keys in order.
fn record_notes(
    operation: &mut golf_core::part::Operation,
    notes: Vec<ThreadNote>,
) -> Result<Vec<ThreadKey>, OpError> {
    let mut batch = operation.batch()?;
    for note in notes {
        let faces = note
            .faces
            .iter()
            .map(|&face| batch.face(face))
            .collect::<Result<Vec<_>, _>>()?;
        batch.add_thread(note, &faces, Vec::new())?;
    }
    Ok(batch.materialize()?.threads().to_vec())
}

/// A cylinder or cone of a part, in the part's frame.
pub(crate) struct Bore {
    /// Its axis, with a unit direction.
    pub(crate) axis: Axis,
    /// Its radius at the axis's origin.
    pub(crate) radius: f64,
    /// How much its radius grows for each millimetre along the axis: 0 for a cylinder.
    pub(crate) slope: f64,
    pub(crate) side: ThreadSide,
    /// The faces' least and greatest distances along the axis from its origin.
    pub(crate) extent: [f64; 2],
    /// The first face's cylinder's x axis, square to the axis.
    x_dir: Vector3,
    /// The ends at `extent[0]` and `extent[1]`.
    pub(crate) ends: [BoreEnd; 2],
    /// The faces that make it.
    faces: HashSet<EntityId>,
    /// The largest tolerance of its faces.
    pub(crate) tolerance: f64,
}

impl Bore {
    /// Its radius `t` millimetres along its axis from the axis's origin.
    pub(crate) fn radius_at(&self, t: f64) -> f64 {
        self.radius + self.slope * t
    }

    /// Its radius at the point of its axis nearest `p`.
    fn radius_near(&self, p: Point3) -> f64 {
        self.radius_at((p - self.axis.origin()).dot(self.axis.direction()))
    }
}

/// A face's cylinder or cone, in the part's frame.
struct RoundSurface {
    /// Its axis, with a unit direction.
    axis: Axis,
    /// Its radius at the axis's origin.
    radius: f64,
    /// How much its radius grows for each millimetre along the axis.
    slope: f64,
    /// Its x axis, square to the axis.
    x_dir: Vector3,
}

impl RoundSurface {
    /// Its radius at the point of its axis nearest `p`.
    fn radius_near(&self, p: Point3) -> f64 {
        self.radius + self.slope * (p - self.axis.origin()).dot(self.axis.direction())
    }
}

pub(crate) struct BoreEnd {
    /// The other faces of the cylinder's circle edges at the end.
    pub(crate) beyond: Vec<ModellingFace>,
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
/// groove closes, v along the axis from the groove's middle. On a cone the groove closes along the
/// cone, and a standard thread's root follows it too; each groove along the thread is the same
/// profile moved out from the axis as the cone widens.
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
    /// The face's radius at `at`.
    face: f64,
    /// How much the face's radius grows for each millimetre along the frame's z: 0 on a
    /// cylinder.
    slope: f64,
    /// Where along the frame's z `close` and `face` are radii of the face: a taper thread's gauge
    /// plane, or the frame's origin.
    at: f64,
}

/// A cylinder or cone in a thread's frame: its radius in the frame's xy plane, and how much that
/// grows for each millimetre along the frame's z.
#[derive(Clone, Copy)]
struct FrameCone {
    radius: f64,
    slope: f64,
    /// Where along the frame's z the thread has its standard's diameters: a taper thread's gauge
    /// plane, 0 for others.
    gauge: f64,
}

impl Profile {
    fn new(
        operation: &'static str,
        spec: &ThreadSpec,
        side: ThreadSide,
        cone: FrameCone,
    ) -> Result<Self> {
        let (slope, at) = (cone.slope, cone.gauge);
        let face = cone.radius + slope * at;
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
            slope,
            at,
        };
        // The face's line in the profile: u = -k v.
        let k = sense * slope;
        match &spec.0 {
            Groove::Custom(custom) => {
                // Turned so that it closes along the cone.
                let outline = match k {
                    0. => custom.outline.clone(),
                    _ => Sketch::from_curves(&custom.outline)?
                        .rotated(real::atan(k).to_degrees())?
                        .curves()?,
                };
                let (_, depth) = extent(&outline, Vector2::X);
                let (low, high) = extent(&outline, Vector2::Y);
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
                Ok(base(outline, face, None, depth, (high - low) / 2.))
            }
            Groove::Standard(standard) => {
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
                let flank = real::tan(alpha);
                match standard.form() {
                    Form::Iso | Form::Npt | Form::Trapezoidal => {
                        // Where each flank, v = ∓(a - u·flank), meets the line u = c - k·v.
                        let a = pitch / 4. + at_pitch * flank;
                        let left = |c: f64| {
                            let u = (c + k * a) / (1. + k * flank);
                            Point2::new(u, u * flank - a)
                        };
                        let right = |c: f64| {
                            let u = (c - k * a) / (1. - k * flank);
                            Point2::new(u, a - u * flank)
                        };
                        let (top_left, top_right) = (left(0.), right(0.));
                        let curves =
                            polygon_curves(&[left(depth), top_left, top_right, right(depth)]);
                        let half = top_right.y.max(-top_left.y);
                        Ok(base(curves, close, turn, depth, half))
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
                        // Where the crest's arc on the side `v` crosses the face's line.
                        let closing = |v: f64| {
                            let m = k * v;
                            real::atan(m)
                                + real::acos(
                                    (peak + rho + m * pitch / 2.) / (rho * real::hypot(1., m)),
                                )
                        };
                        let tangent = core::f64::consts::FRAC_PI_2 - alpha;
                        let between = |v: f64| (closing(v) + tangent) / 2.;
                        let root_tangent =
                            |v: f64| Point2::new(depth - rho + rho * sin, v * rho * cos);
                        let arc =
                            |a: Point2, b: Point2, c: Point2| SketchCurve::arc_through(a, b, c);
                        let curves = vec![
                            SketchCurve::Line {
                                start: on_crest(closing(1.), 1.),
                                end: on_crest(closing(-1.), -1.),
                            },
                            arc(
                                on_crest(closing(-1.), -1.),
                                on_crest(between(-1.), -1.),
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
                                on_crest(between(1.), 1.),
                                on_crest(closing(1.), 1.),
                            )?,
                        ];
                        let half = on_crest(closing(1.), 1.)
                            .y
                            .max(-on_crest(closing(-1.), -1.).y);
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
            Point3::new(self.close_at(centre) + self.sense * out, 0., centre),
            Vector3::X * -self.sense,
            Vector3::Y * self.sense,
        )?;
        all.placed_on(&plane)
    }

    fn lead(&self) -> f64 {
        self.pitch * f64::from(self.starts)
    }

    /// The radii the groove reaches at `z` along the frame, from the face to its root, which an
    /// open end's faces cross.
    fn reach(&self, z: f64) -> [f64; 2] {
        let grown = self.slope * (z - self.at);
        [
            self.face + grown,
            self.close_at(z) - self.sense * self.depth,
        ]
    }

    /// The radius the groove closes along at `z` along the frame.
    fn close_at(&self, z: f64) -> f64 {
        self.close + self.slope * (z - self.at)
    }

    /// The angle, in degrees, of [`Sketch::sweep_helical_tapered`] that moves the sketch out from
    /// the axis by `out` for each millimetre along it, the cone's growth included.
    fn drift(&self, out: f64) -> f64 {
        -real::atan(self.slope + out).to_degrees()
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
    /// The groove runs on over a cone past the end to its point, its root falling to the point.
    Point,
}

/// A thread resolved to its frame: everything in the frame's coordinates.
struct Plan<'a> {
    profile: &'a Profile,
    /// The thread from and to, along the frame's z.
    band: [f64; 2],
    ends: [EndCut; 2],
    /// How far past each open end the faces before its plane reach, along the axis, and past
    /// each pointed end its point.
    past: [f64; 2],
    /// Where the middle of the first start's groove is at the frame's +x, along its z.
    phase: f64,
}

impl Plan<'_> {
    /// The chamfers of its [`EndCut::Chamfer`] ends, 45° from the face to just past the groove's
    /// root, in the frame's coordinates.
    fn chamfers(&self) -> Result<Vec<Part>> {
        let p = self.profile;
        let clear = CLEAR * p.pitch;
        let size = p.depth + CHAMFER_PAST_GROOVE * p.pitch;
        let s = p.sense;
        let [a, b] = self.band;
        [(a, -1.), (b, 1.)]
            .into_iter()
            .zip(self.ends)
            .filter(|&(_, end)| end == EndCut::Chamfer)
            .map(|((at, out), _)| {
                let r = p.close_at(at);
                revolved(&[
                    Point2::new(r - s * (size + clear), at + out * clear),
                    Point2::new(r + s * clear, at + out * clear),
                    Point2::new(r + s * clear, at - out * (size + clear)),
                ])
            })
            .collect()
    }

    /// Where the main sweep starts and ends along the frame's z: at the middle of the first
    /// start's groove at the frame's +x. A run-out takes a pitch at its end; the thread never
    /// leaves its band.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the band leaves no room for a
    /// full groove between its run-outs.
    fn sweep(&self, operation: &'static str) -> Result<[f64; 2]> {
        let p = self.profile;
        let pitch = p.pitch;
        let [a, b] = self.band;
        let clear = CLEAR * pitch;
        let aligned_below = |z: f64| self.phase + pitch * ((z - self.phase) / pitch).floor();
        let aligned_above = |z: f64| self.phase + pitch * ((z - self.phase) / pitch).ceil();
        let highest = f64::from(p.starts - 1) * pitch;
        if p.starts > 1 && self.ends.contains(&EndCut::Point) {
            return Err(ModelError::invalid(
                operation,
                "a thread that runs onto a point has one start",
            ));
        }
        // Past an open or square end, every start's first and last grooves lie wholly beyond the
        // faces there, so that the sweep's ends are in the air. At a pointed end the sweep stops
        // at the end, where the sweep onto the point goes on.
        let first = match self.ends[0] {
            EndCut::Open | EndCut::Chamfer | EndCut::Square => {
                aligned_below(a - self.past[0] - clear - highest - p.half_width)
            }
            EndCut::RunOut => aligned_above(a + pitch + p.half_width),
            EndCut::Point => a,
        };
        let last = match self.ends[1] {
            EndCut::Open | EndCut::Chamfer | EndCut::Square => {
                b + self.past[1] + clear + p.half_width
            }
            EndCut::RunOut => b - pitch - highest - p.half_width,
            EndCut::Point => b,
        };
        let height = last - first;
        if height <= JOIN {
            let runs_out = self.ends.iter().filter(|&&e| e == EndCut::RunOut).count();
            return Err(ModelError::invalid(
                operation,
                format!(
                    "the thread's length, {}, leaves no room for a full groove between its \
                     {runs_out} run-out(s): it needs more than {}",
                    mm(b - a),
                    mm(b - a - height)
                ),
            ));
        }
        Ok([first, last])
    }

    /// The tools to cut, in order, in the frame's coordinates.
    fn tools(&self, operation: &'static str) -> Result<(Vec<Part>, std::ops::Range<usize>)> {
        let p = self.profile;
        let (pitch, lead) = (p.pitch, p.lead());
        let [a, b] = self.band;
        let mut tools = Vec::new();
        // The face turned or bored to the crest over the thread's length, and past open ends.
        let clear = CLEAR * pitch;
        let reach = |i: usize| match self.ends[i] {
            EndCut::Open | EndCut::Chamfer => clear + self.past[i],
            EndCut::Square | EndCut::RunOut | EndCut::Point => 0.,
        };
        if let Some(radius) = p.turn {
            let (z0, z1) = (a - reach(0), b + reach(1));
            let grown = |r: f64, z: f64| r + p.slope * (z - p.at);
            let outline = match p.sense > 0. {
                true => [
                    Point2::new(grown(radius, z0), z0),
                    Point2::new(grown(p.face + clear, z0), z0),
                    Point2::new(grown(p.face + clear, z1), z1),
                    Point2::new(grown(radius, z1), z1),
                ],
                false => [
                    Point2::new(0., z0),
                    Point2::new(grown(radius, z0), z0),
                    Point2::new(grown(radius, z1), z1),
                    Point2::new(0., z1),
                ],
            };
            tools.push(revolved(&outline)?);
        }
        let start = tools.len();
        tools.extend(self.chamfers()?);
        let chamfers = start..tools.len();
        let [first, last] = self.sweep(operation)?;
        let height = last - first;
        // How far round a sweep starting at `z` turns its sketch, made with the middle of its
        // groove at the frame's +x, so that the groove's middle crosses the +x at `self.phase`.
        let spin = |z: f64| -> Result<Location> {
            let turn = (p.hand * 360. * (z - self.phase) / lead).rem_euclid(360.);
            Location::about(&Axis::Z, turn)
        };
        let mut main = p.sketch(first, 0.)?.sweep_helical_tapered(
            &Axis::Z,
            p.hand * lead,
            height,
            p.drift(0.),
        )?;
        main.move_by(&spin(first)?)?;
        // Onto a point the groove's root runs on a cone from its root at the end to the point:
        // the radius it falls by for each millimetre along the axis, and where it stops.
        let onto_point = |i: usize| {
            let at = self.band[i];
            let root = p.close_at(at) - p.depth;
            (root / self.past[i], POINT_CLEAR * pitch, root)
        };
        if self.ends[0] == EndCut::Point {
            // From the first groove whose root is clear of the point, out to the start end,
            // where the main sweep goes on.
            let (fall, stop, root) = onto_point(0);
            let lowest = a - self.past[0] + stop / fall;
            let start = self.phase + pitch * ((lowest - self.phase) / pitch).ceil();
            if start < a - JOIN && root > stop {
                let mut tip = p
                    .sketch(start, -fall * (a - start))?
                    .sweep_helical_tapered(&Axis::Z, p.hand * lead, a - start, p.drift(fall))?;
                tip.move_by(&spin(start)?)?;
                tools.push(tip);
            }
        }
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
        let rise = p.sense * lift / pitch;
        if self.ends[0] == EndCut::RunOut {
            let mut entry = p.sketch(first - pitch, lift)?.sweep_helical_tapered(
                &Axis::Z,
                p.hand * lead,
                pitch,
                p.drift(-rise),
            )?;
            entry.move_by(&spin(first - pitch)?)?;
            tools.push(entry);
        }
        if self.ends[1] == EndCut::RunOut {
            let mut exit = p.sketch(last, 0.)?.sweep_helical_tapered(
                &Axis::Z,
                p.hand * lead,
                pitch,
                p.drift(rise),
            )?;
            exit.move_by(&spin(last)?)?;
            tools.push(exit);
        }
        if self.ends[1] == EndCut::Point {
            let (fall, stop, root) = onto_point(1);
            if root > stop {
                let mut tip = p.sketch(b, 0.)?.sweep_helical_tapered(
                    &Axis::Z,
                    p.hand * lead,
                    (root - stop) / fall,
                    p.drift(-fall),
                )?;
                tip.move_by(&spin(b)?)?;
                tools.push(tip);
            }
        }
        Ok((tools, chamfers))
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

/// Checks that a cylinder of `radius` whose faces have `tolerance` takes the standard thread on
/// `side`.
fn check_diameter(
    operation: &'static str,
    spec: &ThreadSpec,
    standard: &Spec,
    side: ThreadSide,
    radius: f64,
    tolerance: f64,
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
    let allowance = diameter_allowance(diameter, tolerance);
    if diameter < low - allowance || diameter > high + allowance {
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

/// Checks that the bore is a cylinder for a parallel thread, and a cone of the thread's taper for a
/// taper thread: within the faces' tolerance and the rounding of a printed diameter over their
/// length.
fn check_shape(operation: &'static str, spec: &ThreadSpec, bore: &Bore) -> Result<()> {
    let wanted = match &spec.0 {
        Groove::Standard(standard) => standard
            .taper()
            .map_or(0., |_| golf_threads::Taper::RATE / 2.),
        Groove::Custom(custom) => real::tan(custom.taper.abs().to_radians()),
    };
    let length = bore.extent[1] - bore.extent[0];
    let diameter = 2.
        * bore
            .radius_at(bore.extent[1])
            .max(bore.radius_at(bore.extent[0]));
    let allowance = diameter_allowance(diameter, bore.tolerance) / 2.;
    if (bore.slope.abs() - wanted).abs() * length <= allowance {
        return Ok(());
    }
    let angle = |slope: f64| mm(real::atan(slope).to_degrees());
    let needs = match wanted {
        0. => "a parallel thread: it needs a cylinder".to_owned(),
        _ => format!(
            "a taper thread: it needs a cone {} degrees from its axis",
            angle(wanted)
        ),
    };
    let found = match bore.slope {
        0. => "these faces make a cylinder".to_owned(),
        slope => format!(
            "these faces make a cone {} degrees from its axis",
            angle(slope.abs())
        ),
    };
    Err(ModelError::invalid(
        operation,
        format!("{} is {needs}; {found}", spec.name()),
    ))
}

/// Where along the frame's z a standard taper thread on a band whose frame points to its wide end
/// has its gauge plane: the gauge length from an external thread's small end, at an internal
/// thread's wide, open end. 0 for other threads.
fn gauge_plane(spec: &ThreadSpec, side: ThreadSide, band: [f64; 2]) -> f64 {
    match (spec.standard().and_then(Spec::taper), side) {
        (None, _) => 0.,
        (Some(taper), ThreadSide::External) => band[0] + taper.gauge_length,
        (Some(_), ThreadSide::Internal) => band[1],
    }
}

/// Checks that a standard taper thread's cone takes it at its gauge plane: from the diameter of
/// its crest cut flat to its crest's, the major outside and the minor inside, or within a turn's
/// growth of the cone, and the faces' tolerance and the rounding of a printed diameter.
fn check_gauge(
    operation: &'static str,
    spec: &ThreadSpec,
    side: ThreadSide,
    cone: FrameCone,
    tolerance: f64,
) -> Result<()> {
    let Some(standard) = spec.standard() else {
        return Ok(());
    };
    let Some(taper) = standard.taper() else {
        return Ok(());
    };
    let crest = crest(standard, side);
    let [low, high] = match crest.flat <= crest.peak {
        true => [crest.flat, crest.peak],
        false => [crest.peak, crest.flat],
    };
    let radius = cone.radius + cone.slope * cone.gauge;
    let turn = cone.slope.abs() * spec.lead();
    let allowance = turn + diameter_allowance(2. * radius, tolerance) / 2.;
    if radius >= low - allowance && radius <= high + allowance {
        return Ok(());
    }
    let range = match high - low <= JOIN {
        true => mm(2. * low),
        false => format!("{} to {}", mm(2. * low), mm(2. * high)),
    };
    let at = match side {
        ThreadSide::External => format!("{} from its small end", mm(taper.gauge_length)),
        ThreadSide::Internal => "at its wide end".to_owned(),
    };
    Err(ModelError::invalid(
        operation,
        format!(
            "{} needs a cone of diameter {range} at its gauge plane, {at}, within a turn of the \
             taper ({} on the diameter); these faces' is {} there",
            spec.name(),
            mm(2. * turn),
            mm(2. * radius)
        ),
    ))
}

/// A length for a message: to a ten-thousandth of a millimetre, with no trailing zeros.
pub(crate) fn mm(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" => "0".to_owned(),
        _ => text.to_owned(),
    }
}

impl ModellingThread {
    pub(crate) fn note<'a>(
        &self,
        part: &'a Part,
        operation: &'static str,
    ) -> Result<&'a ThreadNote> {
        let key = self.key_at(part, operation)?;
        part.part().thread(key).map_err(|e| failed(operation, e))
    }

    /// The thread's spec.
    pub fn spec(&self, part: &Part) -> Result<ThreadSpec> {
        Ok(ThreadSpec(Groove::Standard(self.note(part, "spec")?.spec)))
    }

    /// Outside a shaft or inside a hole.
    pub fn side(&self, part: &Part) -> Result<ThreadSide> {
        Ok(self.note(part, "side")?.side)
    }

    /// The faces of its cylinder, in key order.
    pub fn faces(&self, part: &Part) -> Result<Vec<ModellingFace>> {
        let mut keys = self.note(part, "faces")?.faces.clone();
        keys.sort();
        keys.into_iter()
            .map(|key| ModellingFace::new(part.part(), key))
            .collect()
    }

    /// Its axis, through the point it was placed from and pointing the way it runs.
    pub fn axis(&self, part: &Part) -> Result<Axis> {
        let note = self.note(part, "axis")?;
        let frame = Plane::from_location(&Location::from_pose(*note.frame.raw())?);
        Axis::new(frame.origin(), frame.z_dir()).map_err(ModelError::geometry)
    }

    /// From where to where along its [`axis`](Self::axis) the thread runs, in millimetres: as it
    /// was placed, cut short where its cylinder now ends sooner. A cylinder made longer, as by a
    /// fuse with a rod of its radius end to end, leaves the thread as long as it was.
    pub fn band(&self, part: &Part) -> Result<[f64; 2]> {
        let key = self.key_at(part, "band")?;
        part.part()
            .thread_extent(key)
            .map_err(|e| failed("band", e).selection(*self))
    }

    /// How far along its axis the thread runs, in millimetres.
    pub fn length(&self, part: &Part) -> Result<f64> {
        let [from, to] = self.band(part)?;
        Ok(to - from)
    }
}
