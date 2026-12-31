# PSN In

Receives performers' positions from a tracking system that speaks PosiStageNet. It gives everyone it hears as rows of one buffer:
who they are, where they are, and how they move.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

## Use it

1. Place the node. It joins PosiStageNet's group, 236.10.10.10, on port 56565, and starts to listen. It sends nothing.
2. If the computer has several networks, pick the tracking system's under **Listen On**.
3. Cable **trackers** into a [Tracker](../tracker) for each performer you want to follow.

No tracking system at hand? [Test Trackers](../test-trackers) makes people who walk about, or let
[PSN Out](../psn-out) send to 127.0.0.1.

## Build it

In the repository's folder:

```sh
cargo module build psn-in
cargo module test psn-in
cargo module install psn-in
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it reads

PosiStageNet 2: positions, speeds, orientations and the other fields its text names, for up to 256 trackers of one system at a
time. A position more than 100 km away, or one that is no number, is left out.

The rows have one fixed form, `TrackerRecord`, in [shared/sentinel-psn](../../shared/sentinel-psn/src/record.rs). Any module that
fills or reads the same rows works with these.

## What has been tried

- Packets written by the PosiStageNet makers' own encoder are read right. They are part of the tests.
- **No real tracking system has tried it yet.** If you have one, tell us which, its version, and whether names and places were
  right.

## Ideas

- **Another tracking protocol**, giving out the same rows. Then Tracker and PSN Out work with it as they are.
- **Two systems at once.** It takes one at a time today, since each system counts its trackers from the same numbers.
- **PosiStageNet 1**, for older systems. It is noticed and counted, but not read.

## The files

- `src/lib.rs`: the node. `src/own.rs`: how it leaves out what this Sentinel itself sent. `src/plan.rs`: its buffer.
- [shared/sentinel-psn](../../shared/sentinel-psn): PosiStageNet's packets and the rows, shared with PSN Out and Tracker.
