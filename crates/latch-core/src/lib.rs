//! Core webhook relay engine, cryptography, filtering, transforms, storage,
//! contract verification, and deploy code generation for Latch.

pub mod codegen;
pub mod config;
pub mod crypto;
pub mod engine;
pub mod settings;
pub mod store;
pub mod templates;
pub mod transform;
pub mod verify;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
