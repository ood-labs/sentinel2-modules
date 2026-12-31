//! LTC In: SMPTE linear timecode read from sound, handed to the host with the moment each word ended.

#[cfg(target_arch = "wasm32")]
#[allow(warnings)]
mod bindings;
pub mod ltc;
#[cfg(target_arch = "wasm32")]
mod module;
