//! Nominal records and interned structural types shared by checking and C lowering.
mod layout;
mod resolve;
mod shapes;

pub use layout::literal_length;
#[cfg(feature = "host")]
pub(crate) use resolve::BUILTIN_TYPE_NAMES;
pub(crate) use resolve::{Declaration, lookup_declaration};
pub use shapes::*;
