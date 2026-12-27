//! What the popup needs besides drawing. Nothing here may depend on a UI library.

pub mod backend;
pub mod i18n;
mod tabs;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use tabs::{CategoryTab, SearchScope};
