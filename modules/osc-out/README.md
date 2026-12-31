# OSC Out

Sends values, triggers and events as OSC to another program, a phone or a console. You fill a list: each message has an OSC
address, a type, and either a cable or a value you type.

Runs in Sentinel 2 from 0.1.59 on. It comes with Sentinel 2, so you only need this copy to change it.

## Use it

1. Set **Send To** and **Port** to where the other side listens. It starts at 127.0.0.1, which is this computer alone.
2. Under **Messages**, add one for each thing you want to send, with its OSC address. Each gets an input on the node.
3. Cable a value into that input, or type one beside the message.

**On Change** sends a value when it changes. **Always** repeats every value at **Rate**, for a receiver that may have missed one.
A trigger leaves the moment its value rises past 0.5.

## Build it

In the repository's folder:

```sh
cargo module build osc-out
cargo module test osc-out
cargo module install osc-out
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What it sends

OSC 1.0 over UDP: floats, whole numbers, on and off, triggers, text and lists. Values that leave together travel as one bundle,
or one by one if the receiver reads no bundles. Up to 256 messages a node, 64 of them with a cable.

## What has been tried

- Its tests hold each type's bytes against OSC's own text, written out by hand.
- It was tried with a receiver of ours on the same computer.
- This page can't promise a particular program or console. If you try one, tell us which, its version and what it did.

## Ideas

- **OSC over TCP**, which some programs want.
- **Host names** in Send To, where only an IP address works today. Sentinel 2's interface gives modules no name look-up yet.
- **Answers.** Some consoles reply to a question. This node only sends; OSC In only hears.

## The files

- `src/message.rs`: the list, each type's arguments, and the packets.
- `src/pace.rs`: when each value leaves.
- `src/lib.rs`: the node.
