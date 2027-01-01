# The glTF reader

Teaches Sentinel 2 to open `.glb` and `.gltf` 3D files. It is no node: Sentinel runs it when such a file is opened, and it hands over
triangles, normals, colors, materials, pictures and objects in one form that every module can use.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

Look here first if you want Sentinel to open **another** 3D format. A reader is one module that names its file endings in its
`sentinel.toml` and turns the file into that form.

## Build it

In the repository's folder:

```sh
cargo module build gltf-reader
cargo module test gltf-reader
cargo module install gltf-reader
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## Try your change

Sentinel's own reader comes first for `.glb` and `.gltf`, so a changed copy would not be asked. While you work, give yours an ending
of its own: write `extensions = ["glbtest"]` in `sentinel.toml`, install it, and name your test file `chair.glbtest`. Put the endings
back before you send it.

## What it reads

glTF 2.0, as `.glb` and as `.gltf` with its files beside it. It holds one piece of a file at a time, so a file larger than the
module's own memory still opens. A reader may touch the model's own files and nothing else.

glTF is right-handed and Sentinel's form is left-handed, so the third axis and the order of each triangle are turned about.

## What has been tried

- Its tests cover fronts and mirrored objects, objects within objects, strips and fans, and files that don't hold.
- If a file of yours opens wrong, tell us which program wrote it. A small file that shows the problem helps most, if it's yours to
  give.

## Ideas

- **Another format**, as a reader of its own: OBJ, PLY or STL are good first ones.
- **Moving models.** The form has room for a still model's joints, but nothing moves yet.
- **Compressed files** (Draco, meshopt).

## The files

- `src/gltf.rs`: the reading. `src/gltf_tests.rs` checks it on small files made in memory.
- `src/lib.rs`: joins it to Sentinel.
