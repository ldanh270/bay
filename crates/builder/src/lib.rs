#[cfg(target_os = "linux")]
mod filesystem;
pub mod frontend;
#[cfg(target_os = "linux")]
mod image;
#[cfg(target_os = "linux")]
mod mounts;
#[cfg(target_os = "linux")]
mod network;
#[cfg(target_os = "linux")]
mod solve;

pub use frontend::{BuildGraph, BuildRequest, compile};
#[cfg(target_os = "linux")]
pub use image::{BuiltImage, CachedImage};
#[cfg(target_os = "linux")]
pub use solve::solve;

fn invalid(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message)
}
