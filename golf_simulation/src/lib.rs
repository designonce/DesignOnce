/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Engineering tests for golf designs: assembly access checks, simulations of jointed mechanisms,
//! and system models.
//!
//! - [`physics`]: a [`Simulation`](physics::Simulation) of named golf parts with joints and
//!   motors. It checks that ordered straight moves can assemble the parts, and simulates the
//!   mechanism with the Rapier physics engine. Reports have `check_*` methods that return an error
//!   naming the part or joint.
//! - [`system`]: a [`Model`](system::Model) compiled from a [`ModelSpec`](system::ModelSpec) of
//!   signals, states, clocks, events and a lumped physical network, with units checked. A
//!   [`Run`](system::Run) simulates it and records the results.
//!
//! Both give recordings that Cinema JS plays back.
//!
//! # Units
//!
//! [`physics`] uses millimetres, degrees, kilograms and seconds. [`system`] values are in each
//! variable's declared unit, such as `"mm"` or `"N·m"`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub use golf_simulation_internal::*;
