/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::Bounds;
use crate::ClearanceFit;
use crate::Designation;
use crate::Diameters;
use crate::Form;
use crate::Hand;
use crate::Limits;
use crate::Side;
use crate::Taper;
use crate::ThreadError;
use crate::designation::Class;
use crate::designation::Size;
use crate::designation::metric_index;
use crate::holes;
use crate::metric;
use crate::metric::MetricClass;
use crate::number;
use crate::pipe;
use crate::trapezoidal;
use crate::unified;
use crate::unified::UnifiedClass;

/// How much of the height of a Whitworth form's round crest [`Spec::blank_diameter`] cuts flat, as
/// a share of it. A crest round reaches the crest diameter only along a line, so a cylinder there
/// only touches it; cut halfway down, the crest diameter is still within ISO 228-1's tolerance of
/// it.
const ROUND_CREST_CUT: f64 = 0.5;

/// A thread to make: a listed thread a [`Designation`] names, or the ISO metric form at a size of
/// the caller's, with the hand, number of starts, class and allowance it is made with.
///
/// With no class, the profile is the standard's basic profile, which an external and an internal
/// thread of the same spec share. A class moves its side's profile away from the mating thread by
/// its allowance, which [`with_allowance`](Self::with_allowance) can replace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    thread: Thread,
    /// The allowance on the diameter, in millimetres, in place of the class's.
    allowance: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Thread {
    Listed(Designation),
    IsoForm {
        diameter: f64,
        pitch: f64,
        starts: u32,
        hand: Hand,
        class: Option<MetricClass>,
    },
}

impl From<Designation> for Spec {
    fn from(designation: Designation) -> Self {
        Spec {
            thread: Thread::Listed(designation),
            allowance: None,
        }
    }
}

impl Spec {
    /// The thread a designation names, as [`Designation::parse`] reads it.
    ///
    /// # Errors
    ///
    /// The errors of [`Designation::parse`].
    pub fn named(designation: &str) -> Result<Self, ThreadError> {
        Designation::parse(designation).map(Spec::from)
    }

    /// An ISO metric thread of a diameter and pitch that ISO 261 lists, in millimetres.
    ///
    /// # Errors
    ///
    /// [`ThreadError::NotListed`] if ISO 261 does not list the size, with the pitches it lists
    /// for the diameter.
    pub fn metric(diameter: f64, pitch: f64) -> Result<Self, ThreadError> {
        let text = format!("M{}x{}", number::format(diameter), number::format(pitch));
        metric_index(&text, diameter, Some(pitch))
            .map(|index| Designation::of(Size::Metric(index)).into())
    }

    /// An ISO metric thread of a diameter ISO 261 lists, in millimetres, with its coarse pitch.
    ///
    /// # Errors
    ///
    /// [`ThreadError::NotListed`] if ISO 261 does not list the diameter, with the nearest
    /// diameters it lists.
    pub fn metric_coarse(diameter: f64) -> Result<Self, ThreadError> {
        let text = format!("M{}", number::format(diameter));
        metric_index(&text, diameter, None).map(|index| Designation::of(Size::Metric(index)).into())
    }

    /// A unified thread of a diameter in inches and a number of threads per inch that ASME B1.1
    /// lists, in the series that lists it.
    ///
    /// # Errors
    ///
    /// [`ThreadError::NotListed`] if ASME B1.1 does not list the size.
    pub fn unified(diameter_inches: f64, threads_per_inch: f64) -> Result<Self, ThreadError> {
        unified::SIZES
            .iter()
            .position(|row| row.diameter == diameter_inches && row.tpi == threads_per_inch)
            .map(|index| Designation::of(Size::Unified(index)).into())
            .ok_or_else(|| {
                let listed = unified::SIZES
                    .iter()
                    .filter(|row| row.diameter == diameter_inches)
                    .map(|row| format!("{}-{} {}", row.size, number::format(row.tpi), row.series))
                    .collect::<Vec<_>>();
                ThreadError::NotListed {
                    thread: format!(
                        "{} inch with {} threads per inch",
                        number::format(diameter_inches),
                        number::format(threads_per_inch)
                    ),
                    standard: "ASME B1.1",
                    listed: if listed.is_empty() {
                        "no size has that diameter".to_owned()
                    } else {
                        format!("the diameter is listed as {}", listed.join(", "))
                    },
                }
            })
    }

    /// An ISO metric trapezoidal thread of a diameter and pitch that ISO 2902 lists, in
    /// millimetres.
    ///
    /// # Errors
    ///
    /// [`ThreadError::NotListed`] if the size is not listed.
    pub fn trapezoidal(diameter: f64, pitch: f64) -> Result<Self, ThreadError> {
        Spec::named(&format!(
            "Tr{}x{}",
            number::format(diameter),
            number::format(pitch)
        ))
    }

    /// The ISO 68-1 profile at any diameter and pitch, in millimetres, listed or not.
    ///
    /// # Errors
    ///
    /// [`ThreadError::Value`] if the diameter or pitch is not positive and finite, or the pitch
    /// leaves no minor diameter.
    pub fn iso_form(diameter: f64, pitch: f64) -> Result<Self, ThreadError> {
        positive("the diameter", diameter)?;
        positive("the pitch", pitch)?;
        if metric::basic(diameter, pitch).minor <= 0. {
            return Err(ThreadError::Value {
                what: "the pitch",
                requirement: "small enough to leave a minor diameter, below 0.92 times the \
                              diameter",
                value: pitch,
            });
        }
        Ok(Spec {
            thread: Thread::IsoForm {
                diameter,
                pitch,
                starts: 1,
                hand: Hand::Right,
                class: None,
            },
            allowance: None,
        })
    }

    /// The same thread, left-handed.
    pub fn left_handed(self) -> Self {
        let thread = match self.thread {
            Thread::Listed(designation) => Thread::Listed(Designation {
                hand: Hand::Left,
                ..designation
            }),
            Thread::IsoForm {
                diameter,
                pitch,
                starts,
                class,
                ..
            } => Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand: Hand::Left,
                class,
            },
        };
        Spec { thread, ..self }
    }

    /// The same thread with a number of starts: its lead is that many pitches.
    ///
    /// # Errors
    ///
    /// - [`ThreadError::Value`] if `starts` is 0.
    /// - [`ThreadError::Starts`] if the thread is a pipe thread, which has one start.
    pub fn with_starts(self, starts: u32) -> Result<Self, ThreadError> {
        if starts == 0 {
            return Err(ThreadError::Value {
                what: "the number of starts",
                requirement: "1 or more",
                value: 0.,
            });
        }
        let thread = match self.thread {
            Thread::Listed(designation) => {
                if matches!(
                    designation.size,
                    Size::ParallelPipe(_) | Size::TaperPipe(..) | Size::Npt(_)
                ) && starts != 1
                {
                    return Err(ThreadError::Starts {
                        thread: designation.to_string(),
                        reason: "a pipe thread has one start".to_owned(),
                    });
                }
                Thread::Listed(Designation {
                    starts,
                    ..designation
                })
            }
            Thread::IsoForm {
                diameter,
                pitch,
                hand,
                class,
                ..
            } => Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class,
            },
        };
        Ok(Spec { thread, ..self })
    }

    /// The same thread with a class of its series, such as `6g`, `2A` or `A`.
    ///
    /// # Errors
    ///
    /// [`ThreadError::Class`] if the class is not one of the series' classes, or its standard
    /// gives no tolerance for it at this size.
    pub fn with_class(self, class: &str) -> Result<Self, ThreadError> {
        let thread = match self.thread {
            Thread::Listed(designation) => {
                Thread::Listed(designation.with_class_text(&designation.to_string(), class)?)
            }
            Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                ..
            } => {
                let parsed = MetricClass::parse(class)
                    .and_then(|parsed| parsed.check(diameter, pitch).map(|()| parsed))
                    .map_err(|reason| ThreadError::Class {
                        thread: format!(
                            "the ISO form at diameter {} and pitch {}",
                            number::format(diameter),
                            number::format(pitch)
                        ),
                        class: class.to_owned(),
                        reason,
                    })?;
                Thread::IsoForm {
                    diameter,
                    pitch,
                    starts,
                    hand,
                    class: Some(parsed),
                }
            }
        };
        Ok(Spec { thread, ..self })
    }

    /// The same thread with its profile moved away from the mating thread by `on_diameter`
    /// millimetres on the diameter, on both sides, in place of the class's allowance.
    ///
    /// # Errors
    ///
    /// [`ThreadError::Value`] if `on_diameter` is negative or not finite.
    pub fn with_allowance(self, on_diameter: f64) -> Result<Self, ThreadError> {
        if !(on_diameter.is_finite() && on_diameter >= 0.) {
            return Err(ThreadError::Value {
                what: "the allowance",
                requirement: "finite and not negative",
                value: on_diameter,
            });
        }
        Ok(Spec {
            allowance: Some(on_diameter),
            ..self
        })
    }

    /// The designation of a listed thread, with its class, starts and hand; `None` for
    /// [`iso_form`](Self::iso_form). An allowance from
    /// [`with_allowance`](Self::with_allowance) is not part of it.
    pub fn designation(&self) -> Option<Designation> {
        match self.thread {
            Thread::Listed(designation) => Some(designation),
            Thread::IsoForm { .. } => None,
        }
    }

    /// The text of the thread's callout: a listed thread's designation, or for
    /// [`iso_form`](Self::iso_form) `M`, the diameter, `x` and the pitch, with its class.
    pub fn callout(&self) -> String {
        match self.thread {
            Thread::Listed(designation) => designation.to_string(),
            Thread::IsoForm {
                diameter,
                pitch,
                class,
                ..
            } => {
                let size = format!("M{}x{}", number::format(diameter), number::format(pitch));
                match class {
                    Some(class) => format!("{size}-{class}"),
                    None => size,
                }
            }
        }
    }

    /// The shape of the thread's profile.
    pub fn form(&self) -> Form {
        match self.thread {
            Thread::Listed(designation) => match designation.size {
                Size::Metric(_) | Size::Unified(_) => Form::Iso,
                Size::ParallelPipe(_) | Size::TaperPipe(..) => Form::Whitworth,
                Size::Npt(_) => Form::Npt,
                Size::Trapezoidal(_) => Form::Trapezoidal,
            },
            Thread::IsoForm { .. } => Form::Iso,
        }
    }

    /// The distance between neighbouring ridges along the axis, in millimetres.
    pub fn pitch(&self) -> f64 {
        match self.thread {
            Thread::Listed(designation) => designation.size.pitch(),
            Thread::IsoForm { pitch, .. } => pitch,
        }
    }

    /// The number of separate ridges that wind side by side.
    pub fn starts(&self) -> u32 {
        match self.thread {
            Thread::Listed(designation) => designation.starts,
            Thread::IsoForm { starts, .. } => starts,
        }
    }

    /// The distance the thread advances along the axis in one turn, in millimetres: the pitch
    /// times the number of starts.
    pub fn lead(&self) -> f64 {
        self.pitch() * f64::from(self.starts())
    }

    /// Which way the thread turns as it advances.
    pub fn hand(&self) -> Hand {
        match self.thread {
            Thread::Listed(designation) => designation.hand,
            Thread::IsoForm { hand, .. } => hand,
        }
    }

    /// The side the thread's designation names: `Rc1/2` is internal, `M6-6g` external. `None`
    /// when it names neither.
    pub fn side(&self) -> Option<Side> {
        match self.thread {
            Thread::Listed(designation) => designation.side(),
            Thread::IsoForm { class, .. } => class.map(|class| class.side),
        }
    }

    /// The cone a taper thread lies on; `None` for a parallel thread.
    pub fn taper(&self) -> Option<Taper> {
        match self.thread {
            Thread::Listed(Designation {
                size: Size::TaperPipe(index, kind),
                ..
            }) => pipe::TAPER[index].taper(kind),
            Thread::Listed(Designation {
                size: Size::Npt(index),
                ..
            }) => Some(pipe::NPT[index].taper()),
            _ => None,
        }
    }

    /// The effective length of an NPT external thread, L2 of ASME B1.20.1, in millimetres: the
    /// length from its small end over which the thread is full. `None` for other threads.
    pub fn effective_length(&self) -> Option<f64> {
        match self.thread {
            Thread::Listed(Designation {
                size: Size::Npt(index),
                ..
            }) => Some(pipe::NPT[index].effective_length()),
            _ => None,
        }
    }

    /// The diameters of one side's thread, in millimetres: the basic profile moved by the
    /// allowance on that side. A taper thread's are at its gauge plane.
    pub fn diameters(&self, side: Side) -> Diameters {
        let basic = self.basic_diameters(side);
        let shift = self.shift(side);
        Diameters {
            major: basic.major + shift,
            pitch: basic.pitch + shift,
            minor: basic.minor + shift,
        }
    }

    /// The diameter of the plain cylinder a thread of this side is made on, in millimetres: the
    /// crest of its [`diameters`](Self::diameters), the major diameter outside and the minor
    /// inside. A Whitworth form's round crest is cut halfway down its height.
    pub fn blank_diameter(&self, side: Side) -> f64 {
        let d = self.diameters(side);
        let (peak, s) = match side {
            Side::External => (d.major / 2., 1.),
            Side::Internal => (d.minor / 2., -1.),
        };
        let radius = match self.form() {
            Form::Whitworth => {
                let (sin, _) =
                    golf_spaces::real::sin_cos((self.form().flank_angle() / 2.).to_radians());
                peak - s * ROUND_CREST_CUT * crate::WHITWORTH_RADIUS * self.pitch() * (1. - sin)
            }
            Form::Iso | Form::Npt | Form::Trapezoidal => peak,
        };
        2. * radius
    }

    /// The thread on the other side that mates with this one: the same size, pitch, hand, starts
    /// and allowance, with the class of the other side that pairs with this one's, such as 6H for
    /// 6g or 2B for 2A. No class where this one has none, or where golf has no class of the other
    /// side to pair with it: a pipe or trapezoidal class, or a metric class with no tolerance for
    /// the size.
    pub fn mating(&self) -> Spec {
        let thread = match self.thread {
            Thread::Listed(designation) => {
                let diameter = self.basic_diameters(Side::External).major;
                Thread::Listed(Designation {
                    class: (designation.class)
                        .and_then(|class| class.mating(diameter, self.pitch())),
                    ..designation
                })
            }
            Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class,
            } => Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class: class.and_then(|class| class.mating(diameter, pitch)),
            },
        };
        Spec { thread, ..*self }
    }

    /// The diameters of one side's basic profile, in millimetres: [`diameters`](Self::diameters)
    /// with no allowance. A taper thread's are at its gauge plane.
    pub fn basic_diameters(&self, side: Side) -> Diameters {
        match self.thread {
            Thread::IsoForm {
                diameter, pitch, ..
            } => metric::basic(diameter, pitch),
            Thread::Listed(designation) => match designation.size {
                Size::Metric(index) => {
                    let size = metric::SIZES[index];
                    metric::basic(size.diameter, size.pitch)
                }
                Size::Unified(index) => unified::SIZES[index].basic(),
                Size::ParallelPipe(index) => pipe::PARALLEL[index].basic(),
                Size::TaperPipe(index, _) => pipe::TAPER[index].parallel.basic(),
                Size::Npt(index) => pipe::NPT[index].gauge_diameters(),
                Size::Trapezoidal(index) => trapezoidal::SIZES[index].diameters(side),
            },
        }
    }

    /// The limits of size of one side, in millimetres, for the class on that side, or with no
    /// class there: grade 6 (`6h`, `6H`) for metric threads, `2A` and `2B` for unified threads,
    /// class B for external parallel pipe threads. The limits move with the allowance as the
    /// [`diameters`](Self::diameters) do.
    ///
    /// `None` for taper, NPT and trapezoidal threads, whose tolerances golf does not have, and
    /// for an ISO form size whose pitch or diameter ISO 965-1 has no tolerance for.
    pub fn limits(&self, side: Side) -> Option<Limits> {
        let class = self.class().filter(|class| class.side() == side);
        let limits = match self.thread {
            Thread::IsoForm {
                diameter,
                pitch,
                class,
                ..
            } => {
                let class = class.filter(|class| class.side == side);
                class
                    .unwrap_or(MetricClass::basic(side))
                    .tolerance_limits(diameter, pitch)?
            }
            Thread::Listed(designation) => match designation.size {
                Size::Metric(index) => {
                    let size = metric::SIZES[index];
                    let class = match class {
                        Some(Class::Metric(class)) => class,
                        _ => MetricClass::basic(side),
                    };
                    class.tolerance_limits(size.diameter, size.pitch)?
                }
                Size::Unified(index) => {
                    let class = match class {
                        Some(Class::Unified(class)) => class,
                        _ => UnifiedClass { fit: 2, side },
                    };
                    unified::SIZES[index].tolerance_limits(class)
                }
                Size::ParallelPipe(index) => {
                    let class = match class {
                        Some(Class::Pipe(class)) => Some(class),
                        _ => None,
                    };
                    pipe::PARALLEL[index].limits(side, class)
                }
                Size::TaperPipe(..) | Size::Npt(_) | Size::Trapezoidal(_) => return None,
            },
        };
        let shift = self.shift(side);
        let moved = |bounds: Bounds| Bounds {
            min: bounds.min.map(|value| value + shift),
            max: bounds.max.map(|value| value + shift),
        };
        Some(Limits {
            major: moved(limits.major),
            pitch: moved(limits.pitch),
            minor: moved(limits.minor),
        })
    }

    /// The drill for tapping the thread, in millimetres: ISO 2306's for a metric thread, and for a
    /// UNC or UNF thread from `#0` to 1 inch the drill of the common table for about 75 % of the
    /// thread's depth. `None` for other threads, the ISO form at a size of the caller's and
    /// threads of more than one start.
    pub fn tap_drill(&self) -> Option<f64> {
        let Thread::Listed(designation) = self.thread else {
            return None;
        };
        if designation.starts != 1 {
            return None;
        }
        match designation.size {
            Size::Metric(index) => {
                let size = metric::SIZES[index];
                Some(holes::metric_tap_drill(size.diameter, size.pitch))
            }
            Size::Unified(index) => {
                let size = unified::SIZES[index];
                holes::unified_tap_drill(size.size, size.tpi)
                    .map(|inches| inches * number::MM_PER_INCH)
            }
            _ => None,
        }
    }

    /// The clearance hole for a bolt of the thread's nominal diameter, in millimetres: ISO 273's
    /// for an ISO metric thread, and JIS B 1001's class 4 for `ExtraCoarse`; ASME B18.2.8's
    /// minimum hole for a unified thread, its close, normal and loose fits for `Fine`, `Medium`
    /// and `Coarse`.
    ///
    /// # Errors
    ///
    /// [`ThreadError::NotListed`] for a thread that is neither ISO metric nor unified, for
    /// `ExtraCoarse` with a unified thread, or a size the standard does not list (ISO 273 lists M1
    /// to M64; JIS B 1001 class 4 M4 to M39 except M7; ASME B18.2.8 `#0` to `#10`, 1/4 to 7/16
    /// inch by sixteenths and 1/2 to 1 1/2 inch by eighths); the error names the nearest sizes it
    /// lists.
    pub fn clearance_hole(&self, fit: ClearanceFit) -> Result<f64, ThreadError> {
        let thread = self.callout();
        match self.thread {
            Thread::Listed(Designation {
                size: Size::Unified(index),
                ..
            }) => {
                let hole: fn([f64; 3]) -> f64 = match fit {
                    ClearanceFit::Fine => |[close, _, _]| close,
                    ClearanceFit::Medium => |[_, normal, _]| normal,
                    ClearanceFit::Coarse => |[_, _, loose]| loose,
                    ClearanceFit::ExtraCoarse => {
                        return Err(ThreadError::NotListed {
                            thread,
                            standard: "JIS B 1001 class 4",
                            listed: "it lists metric bolts only, and ASME B18.2.8, which lists \
                                     unified bolts, has no hole larger than its loose one"
                                .to_owned(),
                        });
                    }
                };
                let size = unified::SIZES[index];
                let holes = holes::unified_clearance_holes(size.size).ok_or_else(|| {
                    ThreadError::NotListed {
                        thread,
                        standard: "ASME B18.2.8",
                        listed: holes::nearest_unified_clearance_bolts(size.diameter),
                    }
                })?;
                Ok(hole(holes) * number::MM_PER_INCH)
            }
            Thread::Listed(Designation {
                size: Size::Metric(index),
                ..
            }) => metric_clearance_hole(metric::SIZES[index].diameter, fit, thread),
            Thread::IsoForm { diameter, .. } => metric_clearance_hole(diameter, fit, thread),
            Thread::Listed(_) => Err(ThreadError::NotListed {
                thread,
                standard: "ISO 273",
                listed: "it lists clearance holes for ISO metric bolts only, and ASME B18.2.8 \
                         for unified bolts"
                    .to_owned(),
            }),
        }
    }

    /// Whether the pitch is the coarsest its standard lists for the diameter: ISO 261's coarse
    /// pitch, the UNC series, the one pitch of a pipe size, and the coarsest trapezoidal pitch.
    /// `false` for the ISO form at a size of the caller's.
    pub fn is_coarse(&self) -> bool {
        let Thread::Listed(designation) = self.thread else {
            return false;
        };
        match designation.size {
            Size::Metric(index) => metric::SIZES[index].coarse,
            Size::Unified(index) => unified::SIZES[index].series == unified::UnifiedSeries::Coarse,
            Size::ParallelPipe(_) | Size::TaperPipe(..) | Size::Npt(_) => true,
            Size::Trapezoidal(index) => index.checked_sub(1).is_none_or(|before| {
                trapezoidal::SIZES[before].diameter != trapezoidal::SIZES[index].diameter
            }),
        }
    }

    /// The diameters, in millimetres, of a plain cylinder that a model shows the thread on
    /// without modelling it. Inside a hole: from the basic minor diameter to the largest minor
    /// diameter of grade 6 (`6H`, `2B`). On a shaft: from the smallest major diameter of `6g`
    /// (`2A`, class B) to the basic major diameter. `None` for threads whose tolerances golf does
    /// not have, as [`limits`](Self::limits).
    pub fn cosmetic_diameters(&self, side: Side) -> Option<Bounds> {
        let plain = self.without_class();
        let basic = plain.basic_diameters(side);
        Some(match side {
            Side::Internal => Bounds {
                min: Some(basic.minor),
                max: plain.limits(side)?.minor.max,
            },
            Side::External => {
                let classed = match plain.thread {
                    Thread::Listed(Designation {
                        size: Size::Metric(_),
                        ..
                    })
                    | Thread::IsoForm { .. } => plain.with_class("6g").ok()?,
                    Thread::Listed(_) => plain,
                };
                Bounds {
                    min: classed.limits(side)?.major.min,
                    max: Some(basic.major),
                }
            }
        })
    }

    /// The least and greatest diameters, in millimetres, of a plain cylinder that a file may show
    /// the thread on without modelling it. On a shaft: from the least of the
    /// [`cosmetic_diameters`](Self::cosmetic_diameters), the [`blank_diameter`](Self::blank_diameter)
    /// and the major diameter, to the basic or made major diameter. Inside a hole: from the basic or
    /// made minor diameter to the basic or made major diameter, as programs model a tapped hole at
    /// its minor diameter, its tap drill or its major diameter.
    pub fn recorded_diameters(&self, side: Side) -> [f64; 2] {
        let basic = self.basic_diameters(side);
        let made = self.diameters(side);
        let major = basic.major.max(made.major);
        match side {
            Side::External => {
                let low = self
                    .cosmetic_diameters(side)
                    .and_then(|bounds| bounds.min)
                    .unwrap_or(made.major)
                    .min(made.major)
                    .min(self.blank_diameter(side));
                [low, major]
            }
            Side::Internal => [basic.minor.min(made.minor), major],
        }
    }

    /// The same thread with no class and no allowance.
    fn without_class(&self) -> Spec {
        let thread = match self.thread {
            Thread::Listed(designation) => Thread::Listed(Designation {
                class: None,
                ..designation
            }),
            Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                ..
            } => Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class: None,
            },
        };
        Spec {
            thread,
            allowance: None,
        }
    }

    fn class(&self) -> Option<Class> {
        match self.thread {
            Thread::Listed(designation) => designation.class,
            Thread::IsoForm { class, .. } => class.map(Class::Metric),
        }
    }

    /// How far the side's diameters move from the basic profile, in millimetres: down for an
    /// external thread, up for an internal one.
    fn shift(&self, side: Side) -> f64 {
        let allowance = self.allowance.unwrap_or_else(|| match self.class() {
            Some(Class::Metric(class)) if class.side == side => {
                class.deviation(self.pitch()).unwrap_or(0.)
            }
            Some(Class::Unified(class)) if class.side == side && class.has_allowance() => {
                match self.thread {
                    Thread::Listed(Designation {
                        size: Size::Unified(index),
                        ..
                    }) => unified::SIZES[index].allowance(),
                    _ => 0.,
                }
            }
            _ => 0.,
        });
        match side {
            Side::External => -allowance,
            Side::Internal => allowance,
        }
    }
}

/// A [`Spec`] in a form that can be saved: [`Spec::record`] writes it and [`Spec::from_record`]
/// reads it back to the same spec.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpecRecord {
    /// The thread.
    pub thread: ThreadRecord,
    /// The allowance on the diameter that [`Spec::with_allowance`] set, in millimetres.
    pub allowance: Option<f64>,
}

/// The thread of a [`SpecRecord`].
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ThreadRecord {
    /// A listed thread, by its designation's canonical spelling, with its starts, hand and class.
    Listed(String),
    /// The ISO metric form at a size of the caller's, as [`Spec::iso_form`] makes it.
    IsoForm {
        /// The major diameter, in millimetres.
        diameter: f64,
        /// The pitch, in millimetres.
        pitch: f64,
        /// The number of starts.
        starts: u32,
        /// The hand.
        hand: Hand,
        /// The class, as [`Spec::with_class`] reads it.
        class: Option<String>,
    },
}

impl Spec {
    /// The spec as a [`SpecRecord`].
    pub fn record(&self) -> SpecRecord {
        let thread = match self.thread {
            Thread::Listed(designation) => ThreadRecord::Listed(designation.to_string()),
            Thread::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class,
            } => ThreadRecord::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class: class.map(|class| class.to_string()),
            },
        };
        SpecRecord {
            thread,
            allowance: self.allowance,
        }
    }

    /// The spec a [`SpecRecord`] holds.
    ///
    /// # Errors
    ///
    /// The errors of [`Spec::named`], [`Spec::iso_form`], [`Spec::with_starts`],
    /// [`Spec::with_class`] and [`Spec::with_allowance`] for the record's values.
    pub fn from_record(record: &SpecRecord) -> Result<Self, ThreadError> {
        let spec = match &record.thread {
            ThreadRecord::Listed(designation) => Spec::named(designation)?,
            &ThreadRecord::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                ref class,
            } => {
                let spec = Spec::iso_form(diameter, pitch)?.with_starts(starts)?;
                let spec = match hand {
                    Hand::Right => spec,
                    Hand::Left => spec.left_handed(),
                };
                match class {
                    Some(class) => spec.with_class(class)?,
                    None => spec,
                }
            }
        };
        match record.allowance {
            Some(allowance) => spec.with_allowance(allowance),
            None => Ok(spec),
        }
    }
}

impl std::str::FromStr for Spec {
    type Err = ThreadError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Spec::named(text)
    }
}

fn positive(what: &'static str, value: f64) -> Result<(), ThreadError> {
    if value.is_finite() && value > 0. {
        Ok(())
    } else {
        Err(ThreadError::Value {
            what,
            requirement: "positive and finite",
            value,
        })
    }
}

/// The clearance hole of `fit` for a metric bolt of `diameter`, in millimetres: ISO 273's, or JIS
/// B 1001's class 4 for `ExtraCoarse`.
fn metric_clearance_hole(
    diameter: f64,
    fit: ClearanceFit,
    thread: String,
) -> Result<f64, ThreadError> {
    let iso = |hole: fn([f64; 3]) -> f64| holes::clearance_holes(diameter).map(hole);
    let (hole, standard, nearest): (_, _, fn(f64) -> String) = match fit {
        ClearanceFit::Fine => (
            iso(|[h, _, _]| h),
            "ISO 273",
            holes::nearest_clearance_bolts,
        ),
        ClearanceFit::Medium => (
            iso(|[_, h, _]| h),
            "ISO 273",
            holes::nearest_clearance_bolts,
        ),
        ClearanceFit::Coarse => (
            iso(|[_, _, h]| h),
            "ISO 273",
            holes::nearest_clearance_bolts,
        ),
        ClearanceFit::ExtraCoarse => (
            holes::jis_class_4_hole(diameter),
            "JIS B 1001 class 4",
            holes::nearest_jis_class_4_bolts,
        ),
    };
    hole.ok_or_else(|| ThreadError::NotListed {
        thread,
        standard,
        listed: nearest(diameter),
    })
}
