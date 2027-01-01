# Changing a module

You can work in any editor, or let an agent do it: [AGENTS.md](AGENTS.md) tells it what it needs.

## See your change running

1. Give the module a version of your own in its `sentinel.toml`: put 100 on its first number, so `1.0.2` becomes `101.0.2`, and
   raise the last one with each change. Sentinel 2 brings its own copy of the module, and the version tells the two apart. Don't
   take the next number, like `1.0.3`: a later Sentinel 2 may bring that one, and yours would hide it.
2. Put it into your Sentinel 2:

   ```sh
   cargo module install citp-server
   ```

   This copies the built module into `.sentinel/store` in your home folder. Sentinel 2 can be open meanwhile. If this is your
   first module, open your project again or restart Sentinel 2.
3. Add the node from the Library or by typing its name in the Graph. Two rows have that name: yours is marked Unsigned, and
   the card beside the list shows the version of the row under the pointer.

`cargo module remove citp-server` takes yours out again. The copy that came with Sentinel 2 is never touched. A project
that uses your version may not run without it, so switch its node back first.

## Test it

```sh
cargo module test citp-server
```

This runs the module's own tests on your computer, without Sentinel 2. A change to how a protocol is read or written needs a
test with the bytes in it. Then try the node in Sentinel 2, and with the real device if you have it.

If a module sends or listens, try it on `127.0.0.1` first, which stays on your computer. Know what is connected before you let
it reach a network with stage equipment on it.

## If you need more of Sentinel 2's interface

`wit/` holds the interfaces these modules use. Sentinel 2 has more. Your own Sentinel 2 brings all of them in its `wit/`
folder. On a Mac that is inside the app: right-click Sentinel 2, choose Show Package Contents, then `Contents/Resources/wit`.
To use one:

1. Copy its interface into `wit/<package>-<version>/`, keeping its `package` line.
2. Name it in the module's `wit/world.wit`.
3. Add its folder to `[package.metadata.component.target.dependencies]` in the module's `Cargo.toml`. Where its
   file uses another package, copy that one and add it too. Otherwise the build says `package ... not found`, with its name.

With a second version of a package, the generated code puts the version into the name: `sentinel::graphics` becomes
`sentinel::graphics0_2_0`. The compiler points at each place.

## Send it

Put the version back to the next number first, for example `1.0.3`. Then open a pull request. Keep it to one module where you can,
and say:

- what it does now that it didn't before,
- what you tried it with: the desk, the device or the program, with its version, and what you saw. "Not tried with a real desk"
  is a fine answer, as long as it's said.

Update the module's README if what it says is no longer true.

We build it, read it and run it. A change we accept ships in the next Sentinel 2, with your name.

By sending a change you put it under this repository's [MIT license](LICENSE), and you say that it's yours to give. If part of
it comes from somewhere else, name the source and its license. We can't take code under the GPL, LGPL or AGPL.
