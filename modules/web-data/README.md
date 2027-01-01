# Web Data

Asks a web address every so often and puts out a number from the answer: a temperature, a price, a score, or a reading of a
device on your own network that has a web page.

Needs Sentinel 2 0.61.2 or later, which brings it too. You only need this copy to change it.

## Use it

1. Type the **Address**.
2. Type the **Place** of what you want in the answer. In `{"list": [{"main": {"temp": 21.5}}]}` the temperature is at
   `list.0.main.temp`. A name that isn't there is answered on the card with the names that are.
3. Set how often it asks under **Every**, 60 seconds at first, and cable **number** to any setting.

With no Place it takes the whole answer, which may be plain text. When the address stops answering, the last number stays, the card
says why, and it asks again.

It asks any address you type except those of the computer it runs on, and it can't hold a key. A service that wants one needs a module
of its own, which names the service and the key in its `sentinel.toml`. The key itself then stays with the person who typed it.

## Build it

In the repository's folder:

```sh
cargo module build web-data
cargo module test web-data
cargo module install web-data
```

See [the first page](../../README.md) for what you need, and [CONTRIBUTING.md](../../CONTRIBUTING.md) for the rest.

## What has been tried

- Its tests cover how a place is found in an answer.
- The node was run against a small server on another computer.
- If a service you use doesn't work with it, tell us which, and what its answer looks like, without your key.

## Ideas

- **A module for one service**: a weather forecast, a train board, a ticket counter, with the right place filled in.
- **More than one place** from one answer, each with an output.
- **Text as an output**, for a title that changes.

## The files

- `src/answer.rs`: finds the place in the answer, with its tests.
- `src/module.rs`: the node.
