//! Dubbo Service Navigator for OpenIDEA.
mod plugin;
mod scan;
pub mod source;
pub use plugin::Navigator;
openidea_plugin::register_plugin!(Navigator, language_features);
pub mod index;
pub mod java;
pub mod navigation;

#[cfg(test)]
mod tests;
