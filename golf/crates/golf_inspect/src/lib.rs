/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Properties and measurements of placed parts and datums, for a person to read.
//!
//! [`inspect`] takes [`Occurrence`]s, each a placed copy of a part, and [`Selection`]s, each a
//! [`Target`] in one occurrence or a datum. It returns a [`Report`] with:
//!
//! - an [`Item`] per selection: its [`ShapeKind`], position, direction and measurements;
//! - totals of length, area and volume;
//! - a [`Pair`] per pair of selections: minimum and maximum distances, with the [`Witness`]
//!   points they are between, and relations such as angles and axis separations;
//! - [`Diagnostic`]s for selections that could not be measured.
//!
//! Each [`Measurement`] has a [`Field`], a value in [`Measurement::unit`] and a [`Status`] that
//! says whether it is a closed form, an estimate, or limited by the request's work limits.
//! Lengths are in millimetres, areas in square millimetres, volumes in cubic millimetres and
//! angles in degrees. Estimates aim for the accuracy that [`Options`] sets, with no proof of it.
//! Queries on curves and surfaces do not mesh them.
//!
//! # Examples
//!
//! ```
//! use golf_inspect::{Field, Options, Selection, Target, inspect};
//! use golf_spaces::Point3;
//!
//! let selections = [
//!     Selection { id: 1, occurrence: None, target: Target::Point(Point3::new(0., 0., 0.)) },
//!     Selection { id: 2, occurrence: None, target: Target::Point(Point3::new(3., 4., 0.)) },
//! ];
//! let report = inspect(&[], &selections, &Options::default())?;
//! let distance = report.pairs[0]
//!     .measurements
//!     .iter()
//!     .find(|m| m.field == Field::MinimumDistance)
//!     .and_then(|m| m.value);
//! assert_eq!(distance, Some(5.));
//! # Ok::<(), golf_inspect::InspectError>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod properties;
mod query;
mod relations;
mod report;
mod selection;

pub use golf_core::geometry::inspection::Parameter;
pub use query::inspect;
pub use report::Diagnostic;
pub use report::DiagnosticKind;
pub use report::Entity;
pub use report::Field;
pub use report::Item;
pub use report::Measurement;
pub use report::Pair;
pub use report::Report;
pub use report::ShapeKind;
pub use report::Status;
pub use report::Witness;
pub use selection::FreeCurve;
pub use selection::InspectError;
pub use selection::Occurrence;
pub use selection::Options;
pub use selection::Selection;
pub use selection::Target;
