# OSC In

Receives OSC from a phone, a tablet, another program or a console, and sets the settings you map: one mapping for each control.
It can also recall presets, and every message leaves on its **events** output for other nodes to use.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

## Use it

1. Set **Port** to the one your sender uses. 9000 is the default.
2. **Listen On** 0.0.0.0 hears every network this computer is on. 127.0.0.1 hears this computer alone.
3. Under **Mappings**, add one for each control: the OSC address it sends, and the setting it moves.

OSC has no password. Anyone who can reach the port can move what you mapped, and can recall presets.

A mapping can name a preset in place of a setting. Then a value of 0.5 or more recalls it, so letting go of a button does
nothing. Two addresses work without a mapping: `/sentinel/presets/recall` with the preset's name as text, and
`/sentinel/presets/<name>/recall` with a press.

## Build it

In the repository's folder:

```sh
cargo module build osc-in
cargo module test osc-in
cargo module install osc-in
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it reads

OSC 1.0 over UDP. Bundles are opened and their messages taken in order, but their time tags are not waited for. Numbers, true
and false, and text can be mapped. Up to 64 mappings a node.

## What has been tried

- Its tests cover the preset addresses and how the mappings are read. They don't open a socket.
- It is part of Sentinel 2 and is used with messages sent on the same computer in our own checks.
- This page can't promise a particular phone app or console. If you try one, tell us its name, its version and what it sent.

## Ideas

- **Learn.** Move a control and have its address filled in, where you type it today.
- **Ranges.** A mapping that scales what arrives, for senders that don't send what the setting expects.
- **OSC over TCP.** Some programs send it that way. This module listens on UDP alone.
- **Time tags.** Wait for a bundle's time, where it is taken as it arrives now.

## The files

- `src/lib.rs`: the whole node, with its tests.
- `sentinel.toml`: its settings, its output and what it may reach.
