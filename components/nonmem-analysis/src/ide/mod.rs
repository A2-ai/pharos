//! Editor features: plain functions over an [`Analysis`](crate::Analysis) that take and
//! return byte offsets into [`Analysis::text`](crate::Analysis::text).

pub mod completion;
mod cursor;
pub mod hover;
pub mod navigation;
pub mod signature;

#[cfg(test)]
mod completion_tests;
#[cfg(test)]
mod hover_tests;
#[cfg(test)]
mod robustness;
#[cfg(test)]
mod signature_tests;
