//! What Sentinel 2's lighting modules share. It has no dependencies and is
//! `no_std` with `alloc`, so a module and a test on your computer run the
//! same code.
//!
//! - [`cid`]: an id for a node that stays the same across saves.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod cid;
