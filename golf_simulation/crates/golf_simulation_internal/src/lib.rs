/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The modules of [`golf_simulation`](https://docs.rs/golf_simulation), which re-exports this
//! crate. Depend on `golf_simulation`, not on this crate.
//!
//! - [`physics`]: assembly access checks and simulations of jointed mechanisms of golf parts.
//! - [`system`]: compiled, unit-checked system models of signals, states, events and lumped
//!   physical networks.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub use golf_simulation_physics as physics;
pub use golf_simulation_system as system;
