//! Everything the CLI and the Desktop app share.
pub mod accounts;
mod archive;
pub mod errors;
pub mod githubapi;
pub mod json;
pub mod platform;
pub mod runnerpkg;
pub mod runners;
pub mod state;
pub mod task;
#[cfg(test)]
mod testserver;
pub mod toolchain;
pub mod vault;
mod web;
