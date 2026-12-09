/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reading and writing STEP physical files (ISO 10303-21, "Part 21") as
//! generic entities.
//!
//! A [`StepData`] holds the header and every entity instance by its id, each
//! an [`Entity`]: one [`Record`] (a keyword and its parameters), or several
//! for a complex instance such as a rational B-spline. Nothing about any
//! particular schema is built in, so entities this crate has never heard of
//! read like any other; meaning is given by whoever reads them, through the
//! typed accessors on [`Record`] and [`Value`], whose errors say which
//! instance and parameter were wrong.
//!
//! An instance that can't be parsed is skipped, with a [`ParseIssue`] saying
//! where, rather than failing the file.
//!
//! [`StepData::write`] writes the data back as text, every instance by
//! increasing id. [`real`], [`write_real`] and [`string`] give single values
//! in Part 21's form.
//!
//! # Examples
//!
//! ```
//! use golf_step::{Id, StepData};
//!
//! let text = b"ISO-10303-21;
//! HEADER;
//! FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));
//! ENDSEC;
//! DATA;
//! #1=CARTESIAN_POINT('origin',(0.,0.,1.5));
//! ENDSEC;
//! END-ISO-10303-21;
//! ";
//! let data = StepData::parse(text)?;
//! assert_eq!(data.schemas()?, ["CONFIG_CONTROL_DESIGN"]);
//! let point = data.record(Id(1), "CARTESIAN_POINT")?;
//! assert_eq!(point.string(0)?, "origin");
//! assert_eq!(point.reals(1)?, [0., 0., 1.5]);
//! assert!(data.write()?.contains("#1=CARTESIAN_POINT('origin',(0.0,0.0,1.5));"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod data;
mod error;
mod parse;
mod string;
mod value;
mod write;

pub use data::StepData;
pub use error::DecodeError;
pub use error::ParseError;
pub use error::ParseIssue;
pub use error::WriteError;
pub use value::Entity;
pub use value::Id;
pub use value::Record;
pub use value::Value;
pub use write::real;
pub use write::string;
pub use write::write_real;
