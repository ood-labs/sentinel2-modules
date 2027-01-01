use std::cell::RefCell;

use super::*;

/// Files in memory.
struct Held(BTreeMap<String, Vec<u8>>);

impl Files for Held {
    fn size(&self, file: &str) -> Result<u64, String> {
        self.0.get(file).map(|bytes| bytes.len() as u64).ok_or_else(|| format!("{file} was not named"))
    }

    fn read(&self, file: &str, offset: u64, length: u32) -> Result<Vec<u8>, String> {
        let bytes = self.0.get(file).ok_or("not named")?;
        let from = (offset as usize).min(bytes.len());
        Ok(bytes[from..(from + length as usize).min(bytes.len())].to_vec())
    }
}

/// What the reading hands over, whole.
#[derive(Default)]
struct Kept {
    what: Option<Description>,
    streams: RefCell<Vec<(String, Vec<u8>)>>,
}

impl Out for Kept {
    fn begin(&mut self, what: &Description) -> Result<(), String> {
        let streams = what.streams.iter().map(|size| (format!("{:?}", size.name), vec![0xEE; size.bytes as usize]));
        self.streams = RefCell::new(streams.collect());
        self.what = Some(what.clone());
        Ok(())
    }

    fn write(&mut self, stream: &Stream, offset: u64, bytes: &[u8]) -> Result<(), String> {
        let mut streams = self.streams.borrow_mut();
        let name = format!("{stream:?}");
        let (_, held) = streams.iter_mut().find(|(held, _)| *held == name).ok_or("not described")?;
        held[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }

    fn write_picture(&mut self, _picture: u32, _offset: u64, _bytes: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn progress(&mut self, _done: u64, _of: u64) -> bool {
        true
    }
}

impl Kept {
    fn bytes(&self, stream: Stream) -> Vec<u8> {
        let name = format!("{stream:?}");
        self.streams.borrow().iter().find(|(held, _)| *held == name).map(|(_, bytes)| bytes.clone()).unwrap()
    }

    fn vertex(&self, index: usize) -> Vec<f32> {
        let bytes = self.bytes(Stream::Vertices);
        bytes[index * VERTEX..(index + 1) * VERTEX].chunks_exact(4).map(|word| f32::from_bits(super::word(word, 0))).collect()
    }

    fn indices(&self) -> Vec<u32> {
        self.bytes(Stream::Indices).chunks_exact(4).map(|bytes| word(bytes, 0)).collect()
    }
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

/// One triangle facing +Z, its three points and normals in `m.bin`, with
/// `change` made to the document.
fn triangle(change: impl Fn(&mut serde_json::Value)) -> Held {
    let mut bytes = floats(&[0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0]);
    bytes.extend(floats(&[0.0, 0.0, 1.0].repeat(3)));
    bytes.extend([0u16, 1, 2, 0].iter().flat_map(|index| index.to_le_bytes()));
    let mut document = serde_json::json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"name": "One", "mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2}]}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 0, "byteOffset": 36, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}],
        "bufferViews": [
            {"buffer": 0, "byteLength": 72},
            {"buffer": 0, "byteOffset": 72, "byteLength": 8}],
        "buffers": [{"uri": "m%20one.bin", "byteLength": bytes.len()}],
    });
    change(&mut document);
    Held(BTreeMap::from([("a.gltf".into(), document.to_string().into_bytes()), ("m one.bin".into(), bytes)]))
}

fn kept(files: &Held) -> (Kept, Vec<Note>) {
    let mut out = Kept::default();
    let notes = read(files, &mut out, "a.gltf").unwrap();
    (out, notes)
}

fn refused(files: &Held) -> String {
    read(files, &mut Kept::default(), "a.gltf").unwrap_err()
}

#[test]
fn a_front_stays_a_front_with_z_turned_about() {
    let files = triangle(|_| {});
    assert_eq!(companions(&files, "a.gltf").unwrap(), ["m one.bin"]);
    let (out, notes) = kept(&files);
    assert!(notes.is_empty());
    assert_eq!(out.vertex(1)[..3], [1.0, 0.0, -1.0]);
    assert_eq!(out.vertex(1)[4..7], [0.0, 0.0, -1.0]);
    // Clockwise seen from the front in a left-handed space.
    assert_eq!(out.indices(), [0, 2, 1]);
    let what = out.what.unwrap();
    assert_eq!((what.objects[0].name.as_str(), what.materials.len(), what.groups[0].index_count), ("One", 1, 3));
}

#[test]
fn a_mirrored_object_still_faces_outward() {
    let (out, _) = kept(&triangle(|document| document["nodes"][0]["scale"] = serde_json::json!([-2, 1, 1])));
    assert_eq!(out.vertex(1)[..3], [-2.0, 0.0, -1.0]);
    assert_eq!(out.vertex(1)[4..7], [0.0, 0.0, -1.0]);
    assert_eq!(out.indices(), [0, 1, 2]);
}

#[test]
fn a_child_stands_in_its_parents_place() {
    let (out, _) = kept(&triangle(|document| {
        document["nodes"] = serde_json::json!([
            {"name": "Arm", "translation": [10, 0, 0], "rotation": [0, 0.70710678, 0, 0.70710678], "children": [1]},
            {"name": "Hand", "mesh": 0, "translation": [0, 2, 0]}]);
    }));
    // A quarter turn about Y takes +X to -Z and +Z to +X.
    let at = out.vertex(1);
    for (value, wanted) in at[..3].iter().zip([11.0, 2.0, 1.0]) {
        assert!((value - wanted).abs() < 1e-5, "{at:?}");
    }
    let what = out.what.unwrap();
    assert_eq!((what.objects[1].name.as_str(), what.objects[1].parent, what.groups[0].object), ("Hand", Some(0), 1));
}

#[test]
fn a_strip_and_a_fan_become_triangles_that_face_one_way() {
    let strip = |mode: u32| {
        let mut files = triangle(|document| {
            document["meshes"][0]["primitives"][0] =
                serde_json::json!({"attributes": {"POSITION": 0}, "indices": 2, "mode": mode});
            document["accessors"][2]["count"] = 4.into();
        });
        let bytes = files.0.get_mut("m one.bin").unwrap();
        bytes.splice(72..80, [0u16, 1, 2, 1].iter().flat_map(|index| index.to_le_bytes()));
        kept(&files).0.indices()
    };
    assert_eq!(strip(5), [0, 2, 1, 2, 1, 1]);
    assert_eq!(strip(6), [0, 2, 1, 0, 1, 2]);
}

#[test]
fn each_thing_left_out_is_one_note_with_its_count() {
    let (_, notes) = kept(&triangle(|document| {
        document["cameras"] = serde_json::json!([{}, {}]);
        document["skins"] = serde_json::json!([{}]);
        document["extensions"] = serde_json::json!({"KHR_lights_punctual": {"lights": [{}, {}, {}]}});
    }));
    let found: Vec<&str> = notes.iter().map(|note| note.found.as_str()).collect();
    assert_eq!(found, ["3 lamps", "2 cameras", "1 skin"]);
}

#[test]
fn a_file_that_does_not_hold_is_refused_by_name() {
    type Change = fn(&mut serde_json::Value);
    let changes: [(&str, Change); 9] = [
        ("save it as version 2", |d| d["asset"]["version"] = "1.0".into()),
        ("packed with Draco", |d| d["extensionsRequired"] = serde_json::json!(["KHR_draco_mesh_compression"])),
        ("it needs \"ACME_thing\"", |d| d["extensionsRequired"] = serde_json::json!(["ACME_thing"])),
        ("fewer than its mesh needs", |d| d["accessors"][1]["count"] = 2.into()),
        ("leaves its view", |d| d["accessors"][0]["byteOffset"] = 60.into()),
        ("holds 80 of its 800 bytes", |d| d["buffers"][0]["byteLength"] = 800.into()),
        ("stands under two others", |d| d["nodes"][0]["children"] = serde_json::json!([0])),
        ("there is no triangle in it", |d| d["meshes"][0]["primitives"][0]["mode"] = 1.into()),
        ("mesh 7 is not in the file", |d| d["nodes"][0]["mesh"] = 7.into()),
    ];
    for (words, change) in changes {
        let said = refused(&triangle(change));
        assert!(said.contains(words), "{words:?} is not in {said:?}");
    }
    let mut files = triangle(|_| {});
    files.0.get_mut("m one.bin").unwrap()[74] = 9;
    assert_eq!(refused(&files), "a triangle names point 9 of 3");
}
