/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The modules of the [`golf`](https://docs.rs/golf) CAD kernel. Depend on `golf`, not on this
//! crate: `golf` re-exports all of it, and this crate's layout may change in any release.
//!
//! Each of the kernel's crates, and each module of `golf_core`, is one module here.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub use golf_bvh as bvh;
pub use golf_clearance as clearance;
pub use golf_core::geometry;
pub use golf_core::intersect;
pub use golf_core::mesh;
pub use golf_core::nurbs;
pub use golf_core::part;
pub use golf_facets as facets;
pub use golf_features as features;
pub use golf_inspect as inspect;
pub use golf_modelling_api as modelling_api;
pub use golf_ops as ops;
pub use golf_sketch as sketch;
pub use golf_spaces as spaces;
pub use golf_step as step;
pub use golf_step_io as step_io;
pub use golf_surfacing as surfacing;
pub use golf_threads as threads;
pub use golf_transfer as transfer;
pub use golf_visibility as visibility;
pub use golf_xt_io as xt_io;
