# PSN Out

Sends performers' positions by PosiStageNet to a desk or another program. They can be the ones PSN In hears, or made-up ones for
a rehearsal.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

## Use it

1. Cable a **trackers** output into it, from [PSN In](../psn-in) or [Test Trackers](../test-trackers).
2. Set **Destination**. It starts at 127.0.0.1, this computer alone. PosiStageNet's own group is 236.10.10.10.
3. If the computer has several networks, pick the right one under **Interface**.

It sends as soon as it has trackers. On a network with stage equipment, know what listens there before you set a destination: a
moving light may follow what this node says.

## Build it

In the repository's folder:

```sh
cargo module build psn-out
cargo module test psn-out
cargo module install psn-out
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it sends

PosiStageNet 2: where everyone is, 60 times a second or as **Rate** says, and what they are called once a second.

## What has been tried

- Its packets are read back right by the same code PSN In uses.
- **No real desk or tracking receiver has tried it yet.** If you have one, tell us which, its version and what it showed.

## Ideas

- **Rename and renumber.** Desks often expect a certain number for each performer.
- **An offset and a turn**, for a stage whose middle isn't where the tracking system thinks it is.

## The files

- `src/lib.rs`: the node. `src/plan.rs`: the buffer it takes.
- [shared/sentinel-psn](../../shared/sentinel-psn): PosiStageNet's packets and the rows.
