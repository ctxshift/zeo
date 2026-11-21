//! Freestanding-safe formatting primitives (`intrinsic.fmt`).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    FormatI64,
    FormatU64,
    FormatUsize,
    FormatHexU64,
    FormatF64,
    FormatBool,
    WriteText,
    ParseI64Slice,
}
