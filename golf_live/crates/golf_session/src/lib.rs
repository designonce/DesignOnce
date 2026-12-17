/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A session of golf parts for an agent: runs of a script and the parts they show, their metrics,
//! validation reports, topology and files, and, natively, images of them. It reads and writes no
//! files; its host decides where outputs go. For wasm32 it builds without the images: it does not
//! link `golf_render`, and its `render` requests get a bad-request reply.

mod contacts;
mod features;
mod listing;
mod measure;
mod model_error;
pub use measure::MESH_ANGLE;
pub use measure::scene_chord;
pub mod mesh_files;
#[cfg(not(target_arch = "wasm32"))]
pub mod render;
mod report;
mod run;
mod section;
mod selection;
mod session;

pub use features::AxisInfo;
pub use features::FeatureAnalysis;
pub use features::FeatureLookupError;
pub use features::FeatureRef;
pub use features::HoleInfo;
pub use features::HoleStep;
pub use features::WallInfo;
#[cfg(not(target_arch = "wasm32"))]
pub use render::Rendered;
#[cfg(not(target_arch = "wasm32"))]
pub use render::RenderedView;
#[cfg(not(target_arch = "wasm32"))]
pub use render::Renderer;
#[cfg(not(target_arch = "wasm32"))]
pub use render::apply_feature_views;
#[cfg(not(target_arch = "wasm32"))]
pub use render::feature_view::view_for_feature;
#[cfg(not(target_arch = "wasm32"))]
pub use render::merge_display;
#[cfg(not(target_arch = "wasm32"))]
pub use render::render_parts;
#[cfg(not(target_arch = "wasm32"))]
pub use render::render_parts_with_features;
pub use report::Expected;
pub use report::Layer;
pub use report::Report;
pub use run::DEFAULT_COLOUR;
pub use run::RegionOf;
pub use run::Role;
pub use run::Run;
pub use run::ShowError;
pub use run::ShowOptions;
pub use run::ShowStyle;
pub use run::Shown;
pub use run::ShownClash;
pub use run::ShownDiff;
pub use run::ShownThreadFit;
pub use run::Source;
pub use section::Section;
pub use section::SectionError;
pub use selection::ArtifactContext;
pub use selection::ResolvedSelection;
pub use selection::SelectionError;
pub use selection::debug_record_key;
pub use selection::public_entity_id;
pub use session::EXTRAS_TRANSFER;
pub use session::Events;
pub use session::MODEL_TRANSFER;
pub use session::NoEvents;
pub use session::NothingToCommit;
pub use session::Output;
pub use session::OutputKind;
pub use session::Reply;
#[cfg(not(target_arch = "wasm32"))]
pub use session::SceneError;
pub use session::Session;
pub use session::TransferThreads;
pub use session::export_threads;
