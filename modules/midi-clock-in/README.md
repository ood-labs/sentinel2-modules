# MIDI Clock In

Receives MIDI clock from a drum machine, a DJ mixer or a music program. Sentinel's tempo, start and stop are then that device's.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

## Use it

1. Pick the **Device**.
2. Pick this node as Root's **Clock**. The card shows the tempo.

The tempo is known after eight pulses, a sixth of a second at 120. A device that sends clock but never a start, as many DJ mixers do,
gives the tempo alone, and Play and Stop stay yours. If your speakers or your device are always late by the same time, Root's
**Offset** makes up for it.

## Build it

In the repository's folder:

```sh
cargo module build midi-clock-in
cargo module test midi-clock-in
cargo module install midi-clock-in
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What has been tried

- Its tests cover start, stop, continue and song positions.
- MIDI clock from another program on the same computer.
- **No real drum machine or mixer has tried it yet.** If you have one, tell us which, and whether the tempo was steady and start and
  stop were followed.

## Ideas

- **Ableton Link**, as a module of its own beside this one. Any module can hand Sentinel a beat the way this one does.
- **A tap pad or a foot switch** as the clock.

## The files

- `src/clock.rs`: MIDI clock, read from messages, with its tests.
- `src/module.rs`: the node.
