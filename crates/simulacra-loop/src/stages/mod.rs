//! Per-stage functions of the Golem body tick (port of `golem_stages/`).
//!
//! Each stage operates on the shared per-tick [`TickContext`] created fresh
//! by [`crate::golem::run_golem`] each call, in the original run_golem order:
//! intake, maintenance, autonomic, staging, affect, arbitration, adult,
//! presentation.

pub mod adult;
pub mod affect;
pub mod arbitration;
pub mod autonomic;
pub mod context;
pub mod intake;
pub mod maintenance;
pub mod presentation;
pub mod staging;

use crate::{get_f, get_i, get_s, Json};
use context::TickContext;

pub(crate) fn stim_f(t: &TickContext, key: &str, default: f64) -> f64 {
    get_f(&t.stimulus, key).unwrap_or(default)
}

pub(crate) fn stim_i(t: &TickContext, key: &str, default: i64) -> i64 {
    get_i(&t.stimulus, key).unwrap_or(default)
}

pub(crate) fn hist_f(t: &TickContext, key: &str, default: f64) -> f64 {
    t.history.get(key).and_then(|v| v.as_f64()).unwrap_or(default)
}

pub(crate) fn hist_s(t: &TickContext, key: &str, default: &str) -> String {
    get_s(&t.history, key).unwrap_or(default).to_string()
}

pub use adult::stage_adult;
pub use affect::stage_affect;
pub use arbitration::stage_arbitration;
pub use autonomic::stage_autonomic;
pub use context::TickContext;
pub use intake::{event_clock, stage_intake};
pub use maintenance::stage_maintenance;
pub use presentation::stage_presentation;
pub use staging::stage_staging;
