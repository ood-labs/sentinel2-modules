# Mesh

Brings a 3D model from the project's files onto a cable, as buffers any module can draw. Drop a `.glb` or `.gltf` file on the Graph and
you get this node.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

## Use it

1. Drop a 3D file on the Graph, or place the node and pick a file.
2. Cable it into [Mesh View](../mesh-view) to see it, or into a shader of your own.
3. If the model lies on its back, is a hundred times too large or shows its inside, the node's settings put it right.

A file that is saved again is read again. One that fails leaves the last model standing, and the node says why.

## Build it

In the repository's folder:

```sh
cargo module build mesh
cargo module test mesh
cargo module install mesh
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What comes out

Meters, Y up, left-handed. A front face's corners run clockwise as you see it. The cable carries the vertices, the indices, the
objects and more, each by its name; the list stands in `src/lib.rs`.

## What has been tried

- Its tests cover turning a model over and models too large for one pass.
- On Windows, macOS and Linux, with models of up to a million triangles.

`fixtures/` holds three small models of our own, and the programs that make them. They show at a glance whether a picture is upside
down, a side is missing or a surface is lit wrong.

## Ideas

- **A module that makes a model** in place of reading one: a grid, a tube, a landscape. It can give out the same cable.
- **A module that changes one** on its way: bend it, scatter it, keep a part of it.

## The files

- `src/lib.rs`: the node. `src/place.rs`: how it stands a model.
- `src/*.wgsl`: the shaders that turn it, turn it over and make its normals anew.
