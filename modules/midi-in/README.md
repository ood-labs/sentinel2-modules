# MIDI In

Brings in a MIDI device: its notes, and each knob or fader you teach it as an output of its own.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

## Use it

1. Pick the **Device**.
2. Turn on **Learn Next Control** and move a knob or fader. It becomes an output, and a row on the node's panel.
3. Cable that output to any setting, or cable **events** into something that plays notes.

With **Pickup** on, a knob takes over only once it passes the setting's present value, so nothing jumps.

## Build it

In the repository's folder:

```sh
cargo module build midi-in
cargo module test midi-in
cargo module install midi-in
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it reads

Notes, control changes, pitch bend, aftertouch and, if you turn it on, SysEx, on one channel or on all. Endless knobs work in three
ways of counting. Up to 64 learned controls a node. A device that is unplugged is opened again when it comes back.

## What has been tried

- Its tests cover the messages, the learned controls, pickup and all three kinds of endless knob.
- This page can't promise a particular controller. If yours behaves oddly, tell us which it is and what it sent.

## Ideas

- **Fourteen-bit controls**: two messages for one fine fader.
- **Ready-made lists** of controls for well-known devices.
- **MPE**, for keyboards that bend each note by itself.

## The files

- `src/mapping.rs`: messages, and how a knob's movement becomes a value.
- `src/model.rs`: the learned controls and the node's panel.
- `src/lib.rs`: the node.
