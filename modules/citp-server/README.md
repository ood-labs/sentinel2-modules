# CITP Server

A lighting desk that speaks CITP lists the looks of a Switcher in Sentinel 2, with their names and pictures, and sees which one
is on air. The desk picks a look with an ordinary DMX channel, so the operator sees what each value stands for.

Runs in Sentinel 2 from 0.62.1 on.

## Use it

1. Cable a Switcher's **Look** output into CITP Server's **Look** input.
2. Pick the desk's **Network**, then turn on **Serve**.
3. The desk should find it by itself. If it asks for an address, give it the one the node's Status shows as Listening.
4. For the desk to pick looks, add DMX In with a mapping onto the Switcher's Look. The help on **First Channel** gives each
   setting.
5. Turn on **Live Picture** if the desk should show what the Switcher puts out now, as a moving picture. Use a wired network.

Anyone on that network can see the names and pictures while Serve is on, and the live picture while a desk asks for it: CITP has no password. The node only shows. Nothing a
desk sends by CITP changes a setting or reaches another node.

## Build it

In the repository's folder:

```sh
cargo module build citp-server
cargo module test citp-server
cargo module install citp-server
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it speaks

CITP's MSEX 1.0, 1.1 and 1.2, for up to four desks at once: the server and its layer, one folder of up to 64 looks, a picture of
each as RGB8 or JPEG, and what is on air, four times a second. With Live Picture on it also streams what is on air, as JPEG or RGB8, at most 640 by 360 and 15 a second, and
no more than 20 megabits a second in all. It makes those pictures only while a desk asks.

## What has been tried

- With a stand-in desk: a program written from CITP's text by someone who didn't write this module. It listed the looks, got
  the right picture for each and followed what was on air, in all three versions, on macOS and Windows.
  You can run that program yourself: [tools/citp-desk](../../tools/citp-desk).
- The live picture, with the same stand-in desk, in the app on macOS.
- A desk finding the server by itself was seen on Linux only.
- **No real desk has tried it yet.** If you have one, that is the most useful thing you can do here. Tell us the desk, its
  software version and what it showed.

With a real desk, look first at the two places named at the top of [src/lib.rs](src/lib.rs). CITP's text can be read in two ways
there, and a desk may expect the other one.

## Ideas

- **Patch from the desk (CAEX).** Desks can also tell a visualizer their patch over CITP: which fixture has which address, live.
  This module doesn't read that layer. One thing stands in the way today: Fixture Rig takes its rig from an MVR file alone. So a
  module could read the patch and show it, but it can't change the rig yet.
- **More than one Switcher.** One folder for each, where there is one folder now.
- **Capture the bytes.** A recording of a real desk's session, turned into a test, helps even without other changes.

## The files

- `src/wire.rs`: CITP's messages, read and written. `src/wire_tests.rs` checks them byte by byte.
- `src/desk.rs`: one desk's connection.
- `src/shelf.rs`: the looks, their pictures, and how both are saved with the project.
- `src/thumb.rs`: making the pictures, in a background job.
- `src/live.rs`: who asked for the live picture, and how large, how often and how much goes out.
- `src/lib.rs`: the node.
