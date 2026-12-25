//! Safe, reference-counted wrappers around the libobs objects this plugin handles: settings
//! (`obs_data_t`), property sheets, sources and the strings libobs hands out. Each wrapper owns
//! exactly one reference and releases it on drop, so the rest of the crate needs almost no
//! `unsafe`.

mod data;
mod graphics;
mod profile;
mod properties;
mod source;
mod text;

pub use data::{Data, DataArray};
pub use graphics::Graphics;
pub use profile::Measured;
pub use properties::{InfoKind, Properties};
pub use source::{Source, SourcePtr, SourceRef, add_to_scene, canvas_size};
pub use text::{cstring, intern, take_bstr, to_string};
