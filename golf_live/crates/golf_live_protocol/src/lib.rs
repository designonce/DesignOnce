/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The requests and replies between `golf-live`, its worker and `golf_session`, the phases and
//! their time limits, the error kinds.

mod compare_assemblies;
mod error;
mod message;
mod phase;
mod selection;

/// The version of the requests and replies between golf-live, its worker and the live process.
/// Raise it when they change.
pub const PROTOCOL_VERSION: &str = include_str!("protocol_version.txt").trim_ascii();

pub use compare_assemblies::AssemblyCompareOptions;
pub use compare_assemblies::CompareAssemblies;
pub use error::Details;
pub use error::ErrorKind;
pub use error::ErrorReply;
pub use error::GolfErrorDetail;
pub use message::Analyse;
pub use message::AxisInfo;
pub use message::Bundle;
pub use message::BundleWasm;
pub use message::Configure;
pub use message::Contacts;
pub use message::Context;
pub use message::DEFAULT_IMAGE_SIZE;
pub use message::Display;
pub use message::Docs;
pub use message::Export;
pub use message::FeatureAnalysis;
pub use message::FeatureSelection;
pub use message::Features;
pub use message::Format;
pub use message::HoleInfo;
pub use message::HoleStep;
pub use message::IMAGE_SIZES;
pub use message::InFolder;
pub use message::Inspect;
pub use message::MAX_PIXELS;
pub use message::MAX_VIEWS;
pub use message::Method;
pub use message::NamedView;
pub use message::On;
pub use message::PlacedHighlight;
pub use message::Recover;
pub use message::Render;
pub use message::Request;
pub use message::Response;
pub use message::ResponseBody;
pub use message::Run;
pub use message::SHEET_VIEWS;
pub use message::Selection;
pub use message::SessionMethod;
pub use message::Test;
pub use message::ThreadOutput;
pub use message::Validate;
pub use message::View;
pub use message::WallInfo;
pub use phase::Phase;
pub use selection::EntitySelection;
pub use selection::OccurrenceRef;
pub use selection::SelectionContext;
pub use selection::SelectionSchema;
