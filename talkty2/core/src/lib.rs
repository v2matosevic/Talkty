//! Platform-independent Talkty behavior.
#![forbid(unsafe_code)]
pub mod audio;
pub mod profile;
pub mod take;
pub mod text;
pub mod vocabulary;
pub use profile::*;
