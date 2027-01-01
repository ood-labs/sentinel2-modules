# MTC In

Receives MIDI Time Code from a console, a recorder or another program. Sentinel's timelines, cues and beats can then run with it.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

## Use it

1. Pick the **Device**.
2. Pick this node as Root's **Clock**.
3. Start the console. The card shows the time it hears.

Its **Timecode** output gives that time in seconds, for any setting or module, whether or not the project's clock follows it.

## Build it

In the repository's folder:

```sh
cargo module build mtc-in
cargo module test mtc-in
cargo module install mtc-in
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it reads

24, 25, 29.97 drop and 30 frames a second. MIDI Time Code has no word for 29.97 without drop: such a console says 30, and Root's
**Rate** set to 29.97 puts it right. Time code that runs backwards isn't followed.

## What has been tried

- Time code from another program on the same computer, on macOS and Windows.
- **No real console has tried it yet.** If you have one, tell us which, the frame rate, and whether jumps and stops were followed.

## Ideas

- **Running backwards**, for a tape that is wound back.
- **A lamp for a bad signal.** Lost messages are passed over in silence today.

## The files

- `src/mtc.rs`: MIDI Time Code, read from messages, with its tests.
- `src/module.rs`: the node.
