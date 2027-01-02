# For agents

This repository holds modules for Sentinel 2, a real-time node-graph app. Each folder in `modules/` is one node: Rust, built to
a WebAssembly component.

## Commands, run in this folder

```sh
cargo module list
cargo module build <module>
cargo module test <module>       # tests on this computer, no Sentinel 2 needed
cargo module install <module>    # writes to the person's Sentinel 2: ask first
cargo module remove <module>
```

They need Rust and `cargo install cargo-component --version 0.21.1 --locked`. Ask before you install either.

## What is where

- `modules/<name>/sentinel.toml`: ports, settings, and what the module may reach. A call it doesn't declare is refused.
- `modules/<name>/wit/world.wit`: the interfaces it uses. Their text and rules are in `wit/`.
- `modules/<name>/src/lib.rs`: `process` runs at every evaluation, up to 60 times a second.
- `modules/<name>/src/bindings.rs`: written by each build. Never edit it or commit it.

## Rules

- `process` never waits. Network calls answer at once; read what came at the next evaluation. Long work goes to a job through
  `sentinel:host/background`.
- What a person made is kept in settings or in the node's state. Anything else is gone when the module is built again.
- Bytes from the network are untrusted: check every length, and never panic on them.
- While you try a change, `version` in `sentinel.toml` is one of your own: 100 on its first number (`1.0.2` becomes `101.0.2`), its last
  number raised with every change. In a pull request it is the next number (`1.0.3`).
- A change to a protocol needs a test with the bytes in it.
- Sending: [CONTRIBUTING.md](CONTRIBUTING.md#send-it). Show the person the whole change and its text first. Fork, push and open the pull request
  only after they say yes: it is public at once, under their name.
- Write in the README only what was tried. Say what wasn't.
- Test on `127.0.0.1`. Before a node sends to any other address, ask the person what is there.
- New dependencies are under MIT, Apache-2.0, BSD or similar. No GPL, LGPL or AGPL.

## A new module

[CONTRIBUTING.md](CONTRIBUTING.md#make-a-new-module) has the steps and what it needs to be taken. Ask the person what it is
called, which name stands in `author`, and for the picture of it, or show them yours before it goes in. Each new module is
decided on by itself, by the maker of Sentinel 2: never tell the person that theirs will be taken.

## Seeing it run

Sentinel 2 has an MCP server. With the app open, a node's state is under `/sentinel/modules/<id>/`: `status/message` in words,
and `diagnostics` with each refused call and the line to add to `sentinel.toml`.
