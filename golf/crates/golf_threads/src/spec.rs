/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::Bounds;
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
use crate::metric;
use crate::metric::MetricClass;
use crate::number;
use crate::pipe;
use crate::trapezoidal;
use crate::unified;
use crate::unified::UnifiedClass;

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
