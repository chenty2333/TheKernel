#![no_std]
#![feature(allocator_api)]
#![forbid(unsafe_code)]

//! Linux pseudo-filesystem nodes, procfs observations, and an MM sysfs tree.
//!
//! The caller supplies live observations and effects and enforces actor access.
//! The MM tree owns discovery, attribute modes and write admission; renderers
//! and parsers do not consult a running kernel.

extern crate alloc;

pub mod inventory;
pub mod memory;
pub mod mm_sysfs;
pub mod sysfs;
pub mod task_memory;
pub mod vfs;
