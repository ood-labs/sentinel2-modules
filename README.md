# Sentinel 2 modules

These are modules that come with Sentinel 2, with their source. Take one, change it, run it in your own Sentinel 2, and send
the change back if others could use it. Everything here is under the [MIT license](LICENSE).

A module is a node you place in Sentinel 2's graph. It is written in Rust and built to one WebAssembly file, which runs on
Windows, macOS and Linux as it is. These modules use the same public interface as anyone's: nothing here has a private way in.

| Module | What it does | Version here | Runs in Sentinel 2 |
|---|---|---|---|
| [citp-server](modules/citp-server) | Shows the names and pictures of a Switcher's looks on a lighting desk that speaks CITP | 1.0.2 | 0.1.59 and later |
| [osc-in](modules/osc-in) | Sets settings and recalls presets from OSC messages | 1.1.4 | 0.1.59 and later |

## Build one and run it

You need [Rust](https://rustup.rs) and cargo-component, which takes a few minutes to install:

```sh
cargo install cargo-component --version 0.21.1 --locked
```

Rust also needs a linker. On a Mac, `xcode-select --install` brings one. On Linux it is the package `gcc`. On Windows it is
Microsoft's C++ Build Tools.

Then, in this folder:

```sh
cargo module build citp-server      # makes modules/citp-server/target/wasm32-wasip1/release/citp_server.wasm
cargo module install citp-server    # builds it and puts it into your Sentinel 2
```

[CONTRIBUTING.md](CONTRIBUTING.md) says how to see your change running, how to go back, and how to send it.

## What is where

- `modules/<name>/`: one module, with its source, its `sentinel.toml` (ports, settings and what it may reach), and a README
  that says what has been tried and what hasn't.
- `wit/`: the parts of Sentinel 2's interface that these modules use.
- `shared/`: code that more than one module can use.
- `tools/`: what `cargo module` runs.
