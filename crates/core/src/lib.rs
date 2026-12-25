//! Everything the CLI and the Desktop app share.
pub mod accounts;
pub mod appupdate;
mod archive;
pub mod errors;
pub mod files;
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

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
