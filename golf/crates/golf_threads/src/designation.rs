/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fmt;
use std::str::FromStr;

use itertools::Itertools;

use crate::Hand;
use crate::Series;
use crate::Side;
use crate::ThreadError;
use crate::inch::InchSize;
use crate::metric;
use crate::metric::MetricClass;
use crate::number;
use crate::pipe;
use crate::pipe::PipeClass;
use crate::pipe::TaperKind;
use crate::trapezoidal;
use crate::unified;
use crate::unified::UnifiedClass;
use crate::unified::UnifiedSeries;

/// How far a lead read from text may be from a whole number of pitches, relative to the lead: the
/// error of reading two decimal numbers and multiplying them. Also added to
/// [`UNIFIED_LEAD_DIGITS`] for the same error in inches.
const DECIMAL_READING: f64 = 1e-9;

/// Half the last digit of the inch pitch and lead of a multiple-start unified designation, which
/// writes them to four decimals.
const UNIFIED_LEAD_DIGITS: f64 = 0.000_05;

/// The most characters of a text taken as one designation by [`Designation::find_in`].
const LONGEST_DESIGNATION: usize = 64;

/// A standard thread as a designation names it: a listed size, its number of starts, its hand and
/// its class.
///
/// [`Designation::parse`] reads each standard's spellings, and [`Display`](fmt::Display) writes
/// one canonical spelling that parses back to the same value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Designation {
    pub(crate) size: Size,
    pub(crate) starts: u32,
    pub(crate) hand: Hand,
    pub(crate) class: Option<Class>,
}

/// A listed size: an index into its series' table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Size {
    Metric(usize),
    Unified(usize),
    ParallelPipe(usize),
    TaperPipe(usize, TaperKind),
    Npt(usize),
    Trapezoidal(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Class {
    Metric(MetricClass),
    Unified(UnifiedClass),
    Pipe(PipeClass),
    /// An ISO 2903 internal class, `7H` or `8H`, by its grade.
    Trapezoidal(u8),
}

impl Class {
    pub(crate) fn side(self) -> Side {
        match self {
            Class::Metric(class) => class.side,
            Class::Unified(class) => class.side,
            Class::Pipe(_) => Side::External,
            Class::Trapezoidal(_) => Side::Internal,
        }
    }

    /// The class of the other side that this one pairs with, on a thread of `diameter` and
    /// `pitch`: [`MetricClass::mating`]'s, or the unified class of the same fit, 2A and 2B. `None`
    /// for a pipe or trapezoidal class, whose other side has no class in golf.
    pub(crate) fn mating(self, diameter: f64, pitch: f64) -> Option<Self> {
        match self {
            Class::Metric(class) => class.mating(diameter, pitch).map(Class::Metric),
            Class::Unified(class) => Some(Class::Unified(UnifiedClass {
                side: class.side.other(),
                ..class
            })),
            Class::Pipe(_) | Class::Trapezoidal(_) => None,
        }
    }
}

impl fmt::Display for Class {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Class::Metric(class) => class.fmt(f),
            Class::Unified(class) => class.fmt(f),
            Class::Pipe(class) => class.fmt(f),
            Class::Trapezoidal(grade) => write!(f, "{grade}H"),
        }
    }
}

impl Size {
    pub(crate) fn series(self) -> Series {
        match self {
            Size::Metric(_) => Series::Metric,
            Size::Unified(_) => Series::Unified,
            Size::ParallelPipe(_) => Series::ParallelPipe,
            Size::TaperPipe(..) => Series::TaperPipe,
            Size::Npt(_) => Series::Npt,
            Size::Trapezoidal(_) => Series::Trapezoidal,
        }
    }

    /// The pitch, in millimetres.
    pub(crate) fn pitch(self) -> f64 {
        match self {
            Size::Metric(index) => metric::SIZES[index].pitch,
            Size::Unified(index) => number::MM_PER_INCH / unified::SIZES[index].tpi,
            Size::ParallelPipe(index) => pipe::PARALLEL[index].pitch(),
            Size::TaperPipe(index, _) => pipe::TAPER[index].parallel.pitch(),
            Size::Npt(index) => pipe::NPT[index].pitch(),
            Size::Trapezoidal(index) => trapezoidal::SIZES[index].pitch,
        }
    }
}

impl Designation {
    /// Reads a designation in its standard's spelling.
    ///
    /// Spaces are optional except inside an inch size (`1 1/4`), `x`, `X` and `×` are the same,
    /// and series letters ignore case; class letters keep theirs, since `6g` and `6G` differ. A
    /// left-hand thread ends in `-LH`. The forms, by [`Series`]:
    ///
    /// - Metric: `M6` (the coarse pitch), `M6x0.75`, `M6x1-6g`, `M6-5H6H`, `M16xPh3P1.5` (lead 3,
    ///   pitch 1.5, two starts).
    /// - Unified: `1/4-20 UNC`, `#10-32 UNF-2B`, `1/4-20` (the series follows from the size), and
    ///   ASME B1.1's multiple-start form `1/4-0.0500P-0.1000L (2 STARTS) UNC`.
    /// - Parallel pipe: `G1/2`, `G1/2A`, `G1 1/4B`.
    /// - Taper pipe: `R1/2` (external, taper), `Rc1/2` (internal, taper), `Rp1/2` (internal,
    ///   parallel).
    /// - NPT: `1/2-14 NPT`, `1/2 NPT`.
    /// - Trapezoidal: `Tr20x4`, `Tr20x8P4` and `Tr20x8(P4)` (lead 8, pitch 4), `Tr20x4-7H`.
    ///
    /// # Errors
    ///
    /// - [`ThreadError::Syntax`] if the text is in no series' spelling.
    /// - [`ThreadError::NotListed`] if the standard does not list the size, its pitch, or its
    ///   series letters, with the nearest threads it does list.
    /// - [`ThreadError::Class`] if the class is not one of the series' classes, or its standard
    ///   gives no tolerance for it at this size.
    /// - [`ThreadError::Starts`] if the lead is not a whole number of pitches.
    pub fn parse(text: &str) -> Result<Self, ThreadError> {
        let normal: String = text
            .trim()
            .chars()
            .map(|c| if c == '×' || c == 'X' { 'x' } else { c })
            .collect::<String>()
            .split_whitespace()
            .join(" ");
        let (body, hand) = split_hand(&normal);
        let upper = body.to_ascii_uppercase();
        let starts_with_digit_after =
            |prefix: &str| upper.strip_prefix(prefix).is_some_and(starts_with_digit);
        let mut designation = if starts_with_digit_after("TR") {
            parse_trapezoidal(text, &body[2..])
        } else if starts_with_digit_after("RC") {
            parse_taper(text, &body[2..], TaperKind::Internal)
        } else if starts_with_digit_after("RP") {
            parse_taper(text, &body[2..], TaperKind::Parallel)
        } else if starts_with_digit_after("R") {
            parse_taper(text, &body[1..], TaperKind::External)
        } else if starts_with_digit_after("G") {
            parse_parallel(text, &body[1..])
        } else if starts_with_digit_after("M") {
            parse_metric(text, &body[1..])
        } else if upper.ends_with("NPT") {
            parse_npt(text, &body[..body.len() - 3])
        } else if upper.starts_with('#') || upper.starts_with(|c: char| c.is_ascii_digit()) {
            parse_unified(text, body)
        } else {
            Err(syntax(
                text,
                "a designation starts with its series' letters (M, G, R, Rc, Rp, Tr), an inch \
                 size such as 1/4 or #10, or ends in NPT",
            ))
        }?;
        designation.hand = hand;
        Ok(designation)
    }

    /// The designations in a text such as a drawing's callout or a part's name, in the order they
    /// appear and not overlapping. Each starts at the start of a word, which a count such as `2X`
    /// may run into, and is the longest run of up to 64 characters that [`parse`](Self::parse)
    /// reads.
    pub fn find_in(text: &str) -> Vec<Designation> {
        let chars = text.char_indices().collect::<Vec<_>>();
        let mut found = Vec::new();
        let mut k = 0;
        while k < chars.len() {
            let (start, c) = chars[k];
            let after_word = k.checked_sub(1).map(|j| chars[j].1).is_none_or(|before| {
                matches!(before, 'X' | 'x')
                    || !(before.is_alphanumeric() || ".,/-".contains(before))
            });
            let longest = (after_word && (c.is_ascii_alphanumeric() || c == '#'))
                .then(|| {
                    (k + 1..=(k + LONGEST_DESIGNATION).min(chars.len()))
                        .rev()
                        .find_map(|next| {
                            let end = chars.get(next).map_or(text.len(), |&(end, _)| end);
                            Designation::parse(&text[start..end])
                                .ok()
                                .map(|designation| (next, designation))
                        })
                })
                .flatten();
            match longest {
                Some((next, designation)) => {
                    found.push(designation);
                    k = next;
                }
                None => k += 1,
            }
        }
        found
    }

    /// Every size the standard of a series lists, smallest first and from the coarsest pitch,
    /// with one start, right-handed and with no class. Taper pipe sizes come as `R`, `Rc` and
    /// `Rp` in turn.
    pub fn listed(series: Series) -> Vec<Designation> {
        let sizes: Vec<Size> = match series {
            Series::Metric => (0..metric::SIZES.len()).map(Size::Metric).collect(),
            Series::Unified => (0..unified::SIZES.len()).map(Size::Unified).collect(),
            Series::ParallelPipe => (0..pipe::PARALLEL.len()).map(Size::ParallelPipe).collect(),
            Series::TaperPipe => (0..pipe::TAPER.len())
                .cartesian_product(TaperKind::ALL)
                .map(|(index, kind)| Size::TaperPipe(index, kind))
                .collect(),
            Series::Npt => (0..pipe::NPT.len()).map(Size::Npt).collect(),
            Series::Trapezoidal => (0..trapezoidal::SIZES.len())
                .map(Size::Trapezoidal)
                .collect(),
        };
        sizes.into_iter().map(Designation::of).collect()
    }

    pub(crate) fn of(size: Size) -> Self {
        Designation {
            size,
            starts: 1,
            hand: Hand::Right,
            class: None,
        }
    }

    /// The series the designation belongs to.
    pub fn series(&self) -> Series {
        self.size.series()
    }

    /// The same designation with no class: the size, pitch, starts and hand alone.
    pub fn without_class(self) -> Designation {
        Designation {
            class: None,
            ..self
        }
    }

    /// The side the designation names, by its class (`6g` is external) or its letters (`Rc` is
    /// internal); `None` when it names neither.
    pub fn side(&self) -> Option<Side> {
        match self.size {
            Size::TaperPipe(_, kind) => Some(kind.side()),
            _ => self.class.map(Class::side),
        }
    }

    /// Checks that a class belongs to this designation's series and size, and returns the
    /// designation with it.
    pub(crate) fn with_class_text(self, text: &str, class: &str) -> Result<Self, ThreadError> {
        let error = |reason: String| ThreadError::Class {
            thread: text.to_owned(),
            class: class.to_owned(),
            reason,
        };
        let parsed = match self.size {
            Size::Metric(index) => {
                let size = metric::SIZES[index];
                Class::Metric(metric_class(class, size.diameter, size.pitch).map_err(error)?)
            }
            Size::Unified(_) => Class::Unified(UnifiedClass::parse(class).ok_or_else(|| {
                error("unified classes are 1A, 2A and 3A outside, 1B, 2B and 3B inside".to_owned())
            })?),
            Size::ParallelPipe(_) => Class::Pipe(match class {
                "A" | "a" => PipeClass::A,
                "B" | "b" => PipeClass::B,
                _ => {
                    return Err(error(
                        "ISO 228-1 external classes are A and B; internal threads have one class, \
                         with no letter"
                            .to_owned(),
                    ));
                }
            }),
            Size::TaperPipe(..) | Size::Npt(_) => {
                return Err(error(
                    "taper pipe threads have one class, with no letter".to_owned(),
                ));
            }
            Size::Trapezoidal(_) => match class {
                "7H" => Class::Trapezoidal(7),
                "8H" => Class::Trapezoidal(8),
                _ => {
                    return Err(error(
                        "golf has the ISO 2903 internal classes 7H and 8H, which do not move the \
                         profile"
                            .to_owned(),
                    ));
                }
            },
        };
        Ok(Designation {
            class: Some(parsed),
            ..self
        })
    }
}

impl FromStr for Designation {
    type Err = ThreadError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Designation::parse(text)
    }
}

impl fmt::Display for Designation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pitch = number::format(self.size.pitch());
        match self.size {
            Size::Metric(index) => {
                let size = metric::SIZES[index];
                write!(f, "M{}", number::format(size.diameter))?;
                if self.starts > 1 {
                    let lead = f64::from(self.starts) * size.pitch;
                    write!(f, "xPh{}P{pitch}", number::format(lead))?;
                } else if !size.coarse {
                    write!(f, "x{pitch}")?;
                }
            }
            Size::Unified(index) => {
                let size = unified::SIZES[index];
                if self.starts > 1 {
                    write!(
                        f,
                        "{}-{:.4}P-{:.4}L ({} STARTS) {}",
                        size.size,
                        1. / size.tpi,
                        f64::from(self.starts) / size.tpi,
                        self.starts,
                        size.series
                    )?;
                } else {
                    write!(
                        f,
                        "{}-{} {}",
                        size.size,
                        number::format(size.tpi),
                        size.series
                    )?;
                }
            }
            Size::ParallelPipe(index) => write!(f, "G{}", pipe::PARALLEL[index].size)?,
            Size::TaperPipe(index, kind) => {
                write!(f, "{}{}", kind.prefix(), pipe::TAPER[index].parallel.size)?;
            }
            Size::Npt(index) => {
                let size = pipe::NPT[index];
                write!(f, "{}-{} NPT", size.size, number::format(size.tpi))?;
            }
            Size::Trapezoidal(index) => {
                let size = trapezoidal::SIZES[index];
                write!(f, "Tr{}x", number::format(size.diameter))?;
                if self.starts > 1 {
                    write!(
                        f,
                        "{}P{pitch}",
                        number::format(f64::from(self.starts) * size.pitch)
                    )?;
                } else {
                    write!(f, "{pitch}")?;
                }
            }
        }
        match self.class {
            Some(Class::Pipe(class)) => write!(f, "{class}")?,
            Some(class) => write!(f, "-{class}")?,
            None => {}
        }
        if self.hand == Hand::Left {
            f.write_str("-LH")?;
        }
        Ok(())
    }
}

fn starts_with_digit(text: &str) -> bool {
    text.trim_start().starts_with(|c: char| c.is_ascii_digit())
}

fn syntax(text: &str, expected: &str) -> ThreadError {
    ThreadError::Syntax {
        text: text.to_owned(),
        expected: expected.to_owned(),
    }
}

/// Splits off a trailing `LH`, with or without a `-` or a space before it.
fn split_hand(text: &str) -> (&str, Hand) {
    let upper = text.to_ascii_uppercase();
    match upper.strip_suffix("LH") {
        Some(rest) => (text[..rest.len()].trim_end_matches(['-', ' ']), Hand::Left),
        None => (text, Hand::Right),
    }
}

/// Reads the class of a metric size, and checks that ISO 965-1 gives its tolerances there.
fn metric_class(class: &str, diameter: f64, pitch: f64) -> Result<MetricClass, String> {
    if UnifiedClass::parse(class).is_some() {
        return Err(
            "it is a unified class; metric classes are such as 6g, 6h or 4h outside and \
                    6H or 5H inside"
                .to_owned(),
        );
    }
    let parsed = MetricClass::parse(class)?;
    parsed.check(diameter, pitch)?;
    Ok(parsed)
}

/// The number of starts of a lead and pitch read from text.
fn starts_of(text: &str, lead: f64, pitch: f64) -> Result<u32, ThreadError> {
    let starts = (lead / pitch).round();
    let error = |reason: String| ThreadError::Starts {
        thread: text.to_owned(),
        reason,
    };
    if !(1. ..=f64::from(u32::MAX)).contains(&starts)
        || (starts * pitch - lead).abs() > DECIMAL_READING * lead
    {
        return Err(error(format!(
            "the lead {} is not a whole number of pitches {}",
            number::format(lead),
            number::format(pitch)
        )));
    }
    Ok(starts as u32)
}

/// Splits `body` at the first `-` into the size part and an optional class.
fn split_class(body: &str) -> (&str, Option<&str>) {
    match body.split_once('-') {
        Some((size, class)) => (size, Some(class)),
        None => (body, None),
    }
}

fn parse_metric(text: &str, body: &str) -> Result<Designation, ThreadError> {
    let compact: String = body.chars().filter(|c| *c != ' ').collect();
    let (size, class) = split_class(&compact);
    let (diameter_text, pitch_text) = match size.split_once('x') {
        Some((diameter, pitch)) => (diameter, Some(pitch)),
        None => (size, None),
    };
    let diameter = number::parse(diameter_text).ok_or_else(|| {
        syntax(
            text,
            "a metric designation starts with M and a diameter, as M6",
        )
    })?;
    let (pitch, lead) =
        match pitch_text {
            None => (None, None),
            Some(pitch_text) => {
                let lower = pitch_text.to_ascii_lowercase();
                match lower.strip_prefix("ph") {
                    Some(lead_and_pitch) => {
                        let (lead, pitch) = lead_and_pitch
                            .split_once('p')
                            .and_then(|(lead, pitch)| {
                                Some((number::parse(lead)?, number::parse(pitch)?))
                            })
                            .ok_or_else(|| {
                                syntax(
                                    text,
                                    "a multiple-start metric thread is written as M16xPh3P1.5",
                                )
                            })?;
                        (Some(pitch), Some(lead))
                    }
                    None => (
                        Some(number::parse(pitch_text).ok_or_else(|| {
                            syntax(text, "the pitch after x is a number, as M8x1")
                        })?),
                        None,
                    ),
                }
            }
        };
    let index = metric_index(text, diameter, pitch)?;
    let size = metric::SIZES[index];
    let starts = lead.map_or(Ok(1), |lead| starts_of(text, lead, size.pitch))?;
    let designation = Designation {
        starts,
        ..Designation::of(Size::Metric(index))
    };
    match class {
        Some(class) => designation.with_class_text(text, class),
        None => Ok(designation),
    }
}

/// The table index of a metric diameter and pitch (the coarse pitch when `None`).
pub(crate) fn metric_index(
    text: &str,
    diameter: f64,
    pitch: Option<f64>,
) -> Result<usize, ThreadError> {
    metric::SIZES
        .iter()
        .position(|size| {
            size.diameter == diameter && pitch.map_or(size.coarse, |pitch| size.pitch == pitch)
        })
        .ok_or_else(|| {
            let listed: Vec<_> = metric::SIZES
                .iter()
                .filter(|size| size.diameter == diameter)
                .collect();
            let listed = if listed.is_empty() {
                let below = metric::SIZES
                    .iter()
                    .rev()
                    .find(|size| size.diameter < diameter);
                let above = metric::SIZES.iter().find(|size| size.diameter > diameter);
                format!(
                    "the nearest listed diameters are {}",
                    [below, above]
                        .into_iter()
                        .flatten()
                        .map(|size| format!("M{}", number::format(size.diameter)))
                        .join(" and ")
                )
            } else {
                format!(
                    "M{} is listed with pitch {}",
                    number::format(diameter),
                    english_list(listed.iter().map(|size| {
                        let pitch = number::format(size.pitch);
                        if size.coarse {
                            format!("{pitch} (coarse)")
                        } else {
                            pitch
                        }
                    }))
                )
            };
            let pitch_hint = pitch.map_or_else(String::new, |pitch| {
                format!(
                    "; `iso_form({}, {})` makes the unlisted size",
                    number::format(diameter),
                    number::format(pitch)
                )
            });
            ThreadError::NotListed {
                thread: text.to_owned(),
                standard: "ISO 261",
                listed: format!("{listed}{pitch_hint}"),
            }
        })
}

/// `a`, `a and b`, `a, b and c`.
fn english_list(items: impl Iterator<Item = String>) -> String {
    let items: Vec<String> = items.collect();
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn parse_unified(text: &str, body: &str) -> Result<Designation, ThreadError> {
    let expected = "a unified designation is a size, threads per inch and a series, as 1/4-20 UNC";
    let (size_text, rest) = body.split_once('-').ok_or_else(|| syntax(text, expected))?;
    let size = InchSize::parse(size_text).ok_or_else(|| syntax(text, expected))?;
    let rest: String = rest
        .chars()
        .filter(|c| *c != ' ')
        .collect::<String>()
        .to_ascii_uppercase();
    let (pitch, lead_and_starts, rest) = match rest.split_once("P-") {
        Some((pitch, rest)) => {
            let pitch = number::parse(pitch).ok_or_else(|| syntax(text, expected))?;
            let (lead, rest) = rest.split_once("L(").ok_or_else(|| {
                syntax(text, "a multiple-start unified thread is written as 1/4-0.0500P-0.1000L (2 STARTS) UNC")
            })?;
            let lead = number::parse(lead).ok_or_else(|| syntax(text, expected))?;
            let (starts, rest) = rest
                .split_once("STARTS)")
                .ok_or_else(|| syntax(text, expected))?;
            let starts: u32 = starts.parse().map_err(|_| syntax(text, expected))?;
            (
                Some(pitch),
                Some((lead, starts)),
                rest.trim_start_matches('-').to_owned(),
            )
        }
        None => (None, None, rest),
    };
    let (tpi, rest) = match pitch {
        Some(_) => (None, rest.as_str()),
        None => {
            let digits = rest
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rest.len());
            let tpi = number::parse(&rest[..digits]).ok_or_else(|| syntax(text, expected))?;
            (Some(tpi), &rest[digits..])
        }
    };
    let (series_text, class) = split_class(rest);
    let series = match series_text {
        "" => None,
        letters => Some(
            UnifiedSeries::parse(letters)
                .ok_or_else(|| syntax(text, "the unified series are UNC, UNF, UNEF and UN"))?,
        ),
    };
    let index = unified::SIZES
        .iter()
        .position(|row| {
            row.size == size
                && match (tpi, pitch) {
                    (Some(tpi), _) => row.tpi == tpi,
                    (None, Some(pitch)) => {
                        (1. / row.tpi - pitch).abs() <= UNIFIED_LEAD_DIGITS + DECIMAL_READING
                    }
                    (None, None) => false,
                }
        })
        .ok_or_else(|| unified_not_listed(text, size, None, series))?;
    let row = unified::SIZES[index];
    if series.is_some_and(|series| series != row.series) {
        return Err(unified_not_listed(text, size, Some(&row), series));
    }
    let starts = match lead_and_starts {
        None => 1,
        Some((lead, starts)) => {
            if starts < 2
                || (lead - f64::from(starts) / row.tpi).abs()
                    > UNIFIED_LEAD_DIGITS + DECIMAL_READING
            {
                return Err(ThreadError::Starts {
                    thread: text.to_owned(),
                    reason: format!(
                        "{starts} starts of pitch {:.4} make a lead of {:.4}",
                        1. / row.tpi,
                        f64::from(starts) / row.tpi
                    ),
                });
            }
            starts
        }
    };
    let designation = Designation {
        starts,
        ..Designation::of(Size::Unified(index))
    };
    match class {
        Some(class) => designation.with_class_text(text, class),
        None => Ok(designation),
    }
}

/// The error for a unified size whose pitch or series is not listed: what the size has.
fn unified_not_listed(
    text: &str,
    size: InchSize,
    found: Option<&unified::UnifiedSize>,
    series: Option<UnifiedSeries>,
) -> ThreadError {
    let rows: Vec<_> = unified::SIZES
        .iter()
        .filter(|row| row.size == size)
        .collect();
    let listed = match found {
        _ if rows.is_empty() => format!("ASME B1.1 has no size {size}"),
        Some(found) => {
            let wanted = series.map_or_else(String::new, |series| {
                match rows.iter().find(|row| row.series == series) {
                    Some(row) => format!("; {size} {series} is {size}-{}", number::format(row.tpi)),
                    None => format!("; {size} has no {series}"),
                }
            });
            format!(
                "{size}-{} is {}{wanted}",
                number::format(found.tpi),
                found.series
            )
        }
        None => format!(
            "{size} is listed with {} threads per inch",
            english_list(rows.iter().map(|row| format!(
                "{} ({})",
                number::format(row.tpi),
                row.series
            )))
        ),
    };
    ThreadError::NotListed {
        thread: text.to_owned(),
        standard: "ASME B1.1",
        listed,
    }
}

fn parse_parallel(text: &str, body: &str) -> Result<Designation, ThreadError> {
    let body = body.trim();
    let (size_text, class) = match body.char_indices().last() {
        Some((at, 'A' | 'a' | 'B' | 'b')) => (&body[..at], Some(&body[at..])),
        _ => (body, None),
    };
    let size = InchSize::parse(size_text).ok_or_else(|| {
        syntax(
            text,
            "a parallel pipe thread is G and an inch size, as G1/2",
        )
    })?;
    let index = pipe::PARALLEL
        .iter()
        .position(|row| row.size == size)
        .ok_or_else(|| ThreadError::NotListed {
            thread: text.to_owned(),
            standard: "ISO 228-1",
            listed: nearest_inch(pipe::PARALLEL.iter().map(|row| row.size), size, "G"),
        })?;
    let designation = Designation::of(Size::ParallelPipe(index));
    match class {
        Some(class) => designation.with_class_text(text, class),
        None => Ok(designation),
    }
}

fn parse_taper(text: &str, body: &str, kind: TaperKind) -> Result<Designation, ThreadError> {
    let size = InchSize::parse(body).ok_or_else(|| {
        syntax(
            text,
            "a taper pipe thread is R, Rc or Rp and an inch size, as Rc1/2",
        )
    })?;
    let index = pipe::TAPER
        .iter()
        .position(|row| row.parallel.size == size)
        .ok_or_else(|| ThreadError::NotListed {
            thread: text.to_owned(),
            standard: "ISO 7-1",
            listed: nearest_inch(
                pipe::TAPER.iter().map(|row| row.parallel.size),
                size,
                kind.prefix(),
            ),
        })?;
    Ok(Designation::of(Size::TaperPipe(index, kind)))
}

fn parse_npt(text: &str, body: &str) -> Result<Designation, ThreadError> {
    let expected = "an NPT thread is an inch size, threads per inch and NPT, as 1/2-14 NPT";
    let body = body.trim();
    let (size_text, tpi) = match body.split_once('-') {
        Some((size, tpi)) => (
            size,
            Some(number::parse(tpi.trim()).ok_or_else(|| syntax(text, expected))?),
        ),
        None => (body, None),
    };
    let size = InchSize::parse(size_text).ok_or_else(|| syntax(text, expected))?;
    let not_listed = |listed: String| ThreadError::NotListed {
        thread: text.to_owned(),
        standard: "ASME B1.20.1",
        listed,
    };
    let index = pipe::NPT
        .iter()
        .position(|row| row.size == size)
        .ok_or_else(|| not_listed(nearest_inch(pipe::NPT.iter().map(|row| row.size), size, "")))?;
    let row = pipe::NPT[index];
    if tpi.is_some_and(|tpi| tpi != row.tpi) {
        return Err(not_listed(format!(
            "{size} NPT is {size}-{} NPT",
            number::format(row.tpi)
        )));
    }
    Ok(Designation::of(Size::Npt(index)))
}

/// The listed inch sizes on either side of `size`.
fn nearest_inch(
    sizes: impl Iterator<Item = InchSize> + Clone,
    size: InchSize,
    prefix: &str,
) -> String {
    let value = |size: InchSize| match size {
        InchSize::Number(number) => 0.060 + 0.013 * f64::from(number),
        InchSize::Inches {
            whole,
            numerator,
            denominator,
        } => f64::from(whole) + f64::from(numerator) / f64::from(denominator),
    };
    let below = sizes
        .clone()
        .filter(|listed| value(*listed) < value(size))
        .last();
    let above = sizes.clone().find(|listed| value(*listed) > value(size));
    format!(
        "the nearest listed sizes are {}",
        [below, above]
            .into_iter()
            .flatten()
            .map(|size| format!("{prefix}{size}"))
            .join(" and ")
    )
}

fn parse_trapezoidal(text: &str, body: &str) -> Result<Designation, ThreadError> {
    let expected = "a trapezoidal thread is written as Tr20x4, or Tr20x8P4 for two starts";
    let compact: String = body
        .chars()
        .filter(|c| !matches!(c, ' ' | '(' | ')'))
        .collect();
    let (size, class) = split_class(&compact);
    let (diameter, rest) = size.split_once('x').ok_or_else(|| syntax(text, expected))?;
    let diameter = number::parse(diameter).ok_or_else(|| syntax(text, expected))?;
    let rest = rest.to_ascii_lowercase();
    let (lead, pitch) = match rest.split_once('p') {
        Some((lead, pitch)) => (Some(lead), pitch),
        None => (None, rest.as_str()),
    };
    let pitch = number::parse(pitch).ok_or_else(|| syntax(text, expected))?;
    let lead = lead
        .map(|lead| number::parse(lead).ok_or_else(|| syntax(text, expected)))
        .transpose()?;
    let index = trapezoidal::SIZES
        .iter()
        .position(|row| row.diameter == diameter && row.pitch == pitch)
        .ok_or_else(|| {
            let pitches: Vec<String> = trapezoidal::SIZES
                .iter()
                .filter(|row| row.diameter == diameter)
                .map(|row| number::format(row.pitch))
                .collect();
            let listed = if pitches.is_empty() {
                let below = trapezoidal::SIZES
                    .iter()
                    .rev()
                    .find(|row| row.diameter < diameter);
                let above = trapezoidal::SIZES
                    .iter()
                    .find(|row| row.diameter > diameter);
                format!(
                    "the nearest listed diameters are {}",
                    [below, above]
                        .into_iter()
                        .flatten()
                        .map(|row| format!("Tr{}", number::format(row.diameter)))
                        .join(" and ")
                )
            } else {
                format!(
                    "Tr{} is listed with pitch {}",
                    number::format(diameter),
                    english_list(pitches.into_iter())
                )
            };
            ThreadError::NotListed {
                thread: text.to_owned(),
                standard: "ISO 2902",
                listed,
            }
        })?;
    let starts = lead.map_or(Ok(1), |lead| starts_of(text, lead, pitch))?;
    let designation = Designation {
        starts,
        ..Designation::of(Size::Trapezoidal(index))
    };
    match class {
        Some(class) => designation.with_class_text(text, class),
        None => Ok(designation),
    }
}
