//! Explicit one-slot hosted worker executors.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Storage,
    Start,
    Run,
    Join,
    Shutdown,
}
