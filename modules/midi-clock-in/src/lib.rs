//! MIDI Clock In: the clock of a drum machine, a mixer or another program, handed to the host as it arrives.

#[cfg(target_arch = "wasm32")]
#[allow(warnings)]
mod bindings;
pub mod clock;
#[cfg(target_arch = "wasm32")]
mod module;
