# MIDI Out

Sends notes and control changes to a MIDI device or another program.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

## Use it

1. Pick the **Device** and the **Channel**.
2. Cable **events** in for notes.
3. For a control change, add one under **Control Changes**. It gets an input that takes 0 to 1.

Notes leave **Latency** after they were played, 40 ms at first, so that all are equally late in place of some being early. One that
would leave later than **Late Limit** allows is skipped. The end of a note is always sent, so none is left sounding.

A MIDI cable carries about 1,000 messages a second. When more controls move than fit, each sends fewer steps, always its newest value,
and notes don't wait for them.

## Build it

In the repository's folder:

```sh
cargo module build midi-out
cargo module test midi-out
cargo module install midi-out
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What has been tried

- Its tests cover the list of controls and the values sent.
- This page can't promise a particular device. If you try one, tell us which and what it did.

## Ideas

- **More messages**: pitch bend, program change, aftertouch.
- **MIDI clock out**, so a drum machine follows Sentinel's tempo.
- **Fourteen-bit controls.**

## The files

- `src/model.rs`: the control changes and their values.
- `src/lib.rs`: the node.
