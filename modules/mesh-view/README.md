# Mesh View

Shows a 3D model lit plainly, with its materials, its pictures and a camera you can turn.

Needs Sentinel 2 0.62.1 or later, which brings it too. You only need this copy to change it.

## Use it

Cable a [Mesh](../mesh) into it. Drag over the picture to turn the model; W comes closer and S goes back. **Whole model** counts the
camera's place in the model's own size, so any model fills the picture.

## Build it

In the repository's folder:

```sh
cargo module build mesh-view
cargo module test mesh-view
cargo module install mesh-view
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it draws

Base color, metal and roughness, normals, shadowed corners, glow, glass, and the colors a model holds at its vertices. One lamp and a
plain room give the light. 4 samples a pixel smooth the edges, and you can turn that off.
An export that blends several pictures into each frame gets each from a place of its own within a pixel, so edges come out smoother still.

## What has been tried

- Its tests cover which parts are drawn together and the camera's directions.
- On Windows, macOS and Linux, with models of up to a million triangles.

## Ideas

- **A room of your own**: a picture all round, as light and as background.
- **Shadows**, and a floor to throw them on.
- **Another look**: lines, a drawing, clay.

## The files

- `src/lib.rs`: the node and its camera. `src/plan.rs`: what is drawn in how many draws.
- `src/model.wgsl`: how a surface is lit. `src/measure.wgsl` finds the model's size, and `src/present.wgsl` lays it over the
  background.
