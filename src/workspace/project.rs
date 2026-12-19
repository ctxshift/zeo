mod index;
#[cfg(feature = "host")]
mod interop;
#[cfg(feature = "host")]
mod loader;
#[cfg(feature = "host")]
mod local_value_paths;
#[cfg(feature = "host")]
mod snapshot;
mod source;
mod standalone;

#[cfg(feature = "host")]
pub(crate) use loader::{ParseCache, in_law_directory};
#[cfg(feature = "host")]
pub(crate) use snapshot::{Input, Snapshot};
#[cfg(feature = "host")]
pub(crate) use source::CBackends;
#[cfg(feature = "host")]
pub(crate) use source::{Disk, SourceProvider, is_ordinary_source, lexical_key};
pub use source::{Project, Source, symbol, visible};
pub(crate) use source::{is_law_sidecar, paired_private_access};
