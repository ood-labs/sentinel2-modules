# Tracker

Follows one performer of a tracking system. Position, speed and direction come out as values you can cable to any setting, so a
light or an effect moves with a person.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

## Use it

1. Cable a **trackers** output into it, for example from [PSN In](../psn-in).
2. Pick the performer under **Tracker**. The list names everyone heard now.
3. Cable **position**, or **x**, **y** or **z**, to what should follow.

When a performer is lost, the last place is kept and **heard** goes off. The card says so too.

## Build it

In the repository's folder:

```sh
cargo module build tracker
cargo module test tracker
cargo module install tracker
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What comes out

Metres, with x to the right, y up and z in depth, as PosiStageNet has it. Speed is in metres a second. Orientation is an axis whose
length is the turn in radians. The values are one or two frames late, since the rows are read back from the graphics card.

## What has been tried

- With made-up performers walking about inside Sentinel 2, and with positions sent on the same computer.
- **Not with a real tracking system yet.**

## Ideas

- **Smoothing**, for a system whose positions shake.
- **Prediction**, to make up for the way from the sensor to the light.
- **The nearest performer to a point**, in place of one by number.

## The files

- `src/lib.rs`: the node. `src/plan.rs`: its input and outputs.
- [shared/sentinel-psn](../../shared/sentinel-psn): the rows, and how they are read back.
