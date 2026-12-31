//! MTC In: MIDI Time Code from a console or another program, handed to the host as it arrives.

#[cfg(target_arch = "wasm32")]
#[allow(warnings)]
mod bindings;
#[cfg(target_arch = "wasm32")]
mod module;
pub mod mtc;
