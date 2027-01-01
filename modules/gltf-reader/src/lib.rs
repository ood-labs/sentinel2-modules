//! The glTF reader: `.glb` and `.gltf` into `sentinel:mesh`'s one
//! form. [`gltf`] holds the reading; this file joins it to the host.

#[allow(warnings)]
mod bindings;
mod gltf;

use bindings::exports::sentinel::mesh::reader::{Guest, Note};
use bindings::sentinel::mesh::reader_host;
use bindings::sentinel::mesh::types::{Description, Stream};

struct Component;

/// The host, as the reading asks it.
struct Host;

impl gltf::Files for Host {
    fn size(&self, file: &str) -> Result<u64, String> {
        reader_host::size(file)
    }

    fn read(&self, file: &str, offset: u64, length: u32) -> Result<Vec<u8>, String> {
        reader_host::read_file(file, offset, length)
    }
}

impl gltf::Out for Host {
    fn begin(&mut self, what: &Description) -> Result<(), String> {
        reader_host::begin(what)
    }

    fn write(&mut self, stream: &Stream, offset: u64, bytes: &[u8]) -> Result<(), String> {
        reader_host::write(stream, offset, bytes)
    }

    fn write_picture(&mut self, picture: u32, offset: u64, bytes: &[u8]) -> Result<(), String> {
        reader_host::write_picture(picture, offset, bytes)
    }

    fn progress(&mut self, done: u64, of: u64) -> bool {
        reader_host::progress(done, of)
    }
}

impl Guest for Component {
    fn companions(file: String) -> Result<Vec<String>, String> {
        gltf::companions(&Host, &file)
    }

    fn read(file: String) -> Result<Vec<Note>, String> {
        gltf::read(&Host, &mut Host, &file)
    }
}

bindings::export!(Component with_types_in bindings);
