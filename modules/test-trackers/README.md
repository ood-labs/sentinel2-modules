# Test Trackers

Makes up to eight performers who walk about, so you can build a look without a tracking system. Cable it where PSN In would go.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

This is the smallest module here: two shaders and a `sentinel.toml`, with no Rust. It is a good first one to change.

## Use it

Cable **trackers** into a [Tracker](../tracker), or into [PSN Out](../psn-out) to try a desk. **Performers**, **Speed**, **Width**,
**Depth** and **Height** say who walks where.

## Change it

There is nothing to build. Edit the shaders, then:

```sh
cargo module install test-trackers
```

See [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What has been tried

With Tracker and PSN Out in Sentinel 2. It has no tests of its own.

## Ideas

- **Other ways to walk**: a line dance, a crowd, people who come and go.
- **Someone who gets lost** now and then, to see what a look does when tracking fails.
- **A recorded walk**, played back.

## The files

- `trackers.wgsl`: fills a row for each performer. The rows' form is written at its top.
- `step.wgsl` and `walk.wgsl`: how far round everyone is.
