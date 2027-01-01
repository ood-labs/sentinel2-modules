//! Web Data: asks a web address again and again and puts out what it finds at one place of the answer.

#[allow(warnings)]
mod bindings;
pub mod answer;
#[cfg(target_arch = "wasm32")]
mod module;
