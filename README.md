# Sentinel 2 modules

These are modules that come with Sentinel 2, with their source. Take one, change it, run it in your own Sentinel 2, and send
the change back if others could use it. Everything here is under the [MIT license](LICENSE). The Rust libraries the modules use
come from crates.io under MIT or Apache-2.0, one of them under Unicode-3.0 as well. None is copyleft.

A module is a node you place in Sentinel 2's graph. It is written in Rust and built to one WebAssembly file, which runs on
Windows, macOS and Linux as it is. These modules use the same public interface as anyone's: nothing here has a private way in.

| Module | What it does | Version here | Runs in Sentinel 2 |
|---|---|---|---|
| [citp-server](modules/citp-server) | Shows the names and pictures of a Switcher's looks on a lighting desk that speaks CITP | 1.0.2 | 0.1.59 and later |
| [osc-in](modules/osc-in) | Sets settings and recalls presets from OSC messages | 1.1.4 | 0.1.59 and later |
| [osc-out](modules/osc-out) | Sends values, triggers and events as OSC messages | 1.0.0 | 0.1.59 and later |
| [midi-in](modules/midi-in) | Brings in a MIDI device's notes, knobs and faders | 0.3.7 | 0.61.2 and later |
| [midi-out](modules/midi-out) | Sends notes and control changes to a MIDI device | 0.2.6 | 0.61.2 and later |
| [mtc-in](modules/mtc-in) | Runs the project with MIDI Time Code | 1.1.1 | 0.61.2 and later |
| [ltc-in](modules/ltc-in) | Runs the project with SMPTE linear timecode, read from sound | 1.1.0 | 0.61.2 and later |
| [psn-in](modules/psn-in) | Receives performers' positions by PosiStageNet | 1.0.0 | 0.1.59 and later |
| [psn-out](modules/psn-out) | Sends performers' positions by PosiStageNet | 1.0.0 | 0.1.59 and later |
| [tracker](modules/tracker) | Follows one performer, as values any setting can take | 1.0.0 | 0.1.59 and later |
| [test-trackers](modules/test-trackers) | Makes performers who walk about, for a rehearsal. No Rust: shaders alone | 1.0.0 | 0.1.59 and later |
| [midi-clock-in](modules/midi-clock-in) | Runs the project with MIDI clock | 1.0.0 | 0.61.2 and later |
| [web-data](modules/web-data) | Puts out a number from a web address | 1.0.0 | 0.61.2 and later |
| [mesh](modules/mesh) | Brings a 3D model onto a cable | 1.0.0 | 0.61.2 and later |
| [mesh-view](modules/mesh-view) | Shows a 3D model, with a camera to turn it | 1.1.0 | 0.61.2 and later |
| [gltf-reader](modules/gltf-reader) | Teaches Sentinel to open `.glb` and `.gltf` files. No node of its own | 1.0.0 | 0.61.2 and later |

## Build one and run it

You need [Rust](https://rustup.rs) and cargo-component, which takes a few minutes to install:

```sh
cargo install cargo-component --version 0.21.1 --locked
```

Rust also needs a linker. On a Mac, `xcode-select --install` brings one. On Linux it is the package `gcc`. On Windows it is
Microsoft's C++ Build Tools.

Then get this folder and work in it:

```sh
git clone https://github.com/ood-labs/sentinel2-modules.git
cd sentinel2-modules
cargo module build citp-server      # makes modules/citp-server/target/wasm32-wasip1/release/citp_server.wasm
cargo module install citp-server    # builds it and puts it into your Sentinel 2
```

Sentinel 2 brings these modules too, so give yours a version of its own before you install it, to tell the two apart.
[CONTRIBUTING.md](CONTRIBUTING.md) says how, how to go back, and how to send your change.

## What is where

- `modules/<name>/`: one module, with its source, its `sentinel.toml` (ports, settings and what it may reach), and a README
  that says what has been tried and what hasn't.
- `wit/`: the parts of Sentinel 2's interface that these modules use.
- `shared/`: code that more than one module can use.
- `tools/`: what `cargo module` runs, and a [stand-in lighting desk](tools/citp-desk) to try CITP Server without a desk.
