#![no_std]
#![forbid(unsafe_code)]

//! Text contracts for Linux procfs and sysfs files.
//!
//! The caller supplies observations and handles access, path lookup, and
//! updates. Renderers and parsers do not consult a running kernel.

extern crate alloc;

pub mod inventory;
pub mod memory;
pub mod sysfs;
pub mod task_memory;
