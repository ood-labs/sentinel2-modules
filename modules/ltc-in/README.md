# LTC In

Hears SMPTE linear timecode, the kind a console, a recorder or a tape machine sends as sound. Sentinel's timelines, cues and
beats can then run with it.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

## Use it

1. Cable the sound into it, for example from Audio In.
2. Pick the **Channel** the time code is on.
3. Pick this node as Root's **Clock**. The card shows the time it hears.

Its **Timecode** output gives that time in seconds, for any setting or module, whether or not the project's clock follows it.

## Build it

In the repository's folder:

```sh
cargo module build ltc-in
cargo module test ltc-in
cargo module install ltc-in
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it reads

24, 25, 29.97 drop and 30 frames a second, from half to double speed, whichever way round the cable is wired. The sound can't tell
29.97 without drop from 30: Root's **Rate** set to 29.97 puts it right. Time code that runs backwards isn't followed.

## What has been tried

- Its tests write time code from the standard's text and read it back, also with hiss, hum, holes and a changing speed.
- Time code made by another program was read in Sentinel 2.
- **No real tape machine or console has tried it yet.** If you have one, tell us which, the frame rate and how you connected it.

## Ideas

- **Running backwards**, for a tape that is wound back.
- **The user bits**: 32 bits in each word that some equipment uses for a date or a reel number.
- **How good the signal is**, on the card, to help set a level.

## The files

- `src/ltc.rs`: the time code, read from sound. `src/ltc_tests.rs` makes the sound and checks it.
- `src/module.rs`: the node.
