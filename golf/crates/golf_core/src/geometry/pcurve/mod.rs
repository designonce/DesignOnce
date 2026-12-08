/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fitting pcurves to edges on surfaces.

pub(in crate::geometry) mod fit;
mod loops;

pub use fit::FitError;
pub use fit::FitMethod;
pub use fit::FitOptions;
pub use fit::FitSampling;
pub use fit::Fitted;
pub use fit::exact_pcurve;
pub use fit::exact_pcurve_range;
pub use fit::fit_pcurve;
pub use fit::fit_pcurve_range;
pub use loops::fit_pcurves;
