# Changing a module, or making one

You can send a fix, a change to one of these modules, or a whole module of your own. For the last, see
[Make a new module](#make-a-new-module) first.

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
3. Add the node: in the Graph, press Tab, or right-click an empty place and choose Add Node..., and type its name. Two rows
   have that name: yours is marked Unsigned, and the card beside the list shows the version of the row under the pointer.

`cargo module remove citp-server` takes yours out again. The copy that came with Sentinel 2 is never touched. A project
that uses your version may not run without it, so put Sentinel's own node in its place first.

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

## Make a new module

1. Copy the folder in `modules/` that comes nearest to what you want, under a name of your own in small letters with hyphens,
   like `modules/slow-follow`. Leave its `target` folder and its `Cargo.lock` behind: the first build makes both.
2. Write the new name where the old one stood: `name` and `display_name` in `sentinel.toml`, `name` and `package` in
   `Cargo.toml`, and the `package` line in `wit/world.wit`.
3. In `sentinel.toml`, put your own name in `author` and begin at `version = "0.1.0"`. Nothing else has its name, so it needs no
   100 on the version.
   If it draws colors, keep or add `color_rules = 2` under `[module]`: they then look as they do in other programs. It needs
   Sentinel 2 0.62.1 or later.
4. Write it, test it and install it with the same three commands as any other: `cargo module build`, `test` and `install`.

What a new module needs before it can come in:

- **It does something a person would use.** No demonstrations, and no tests of the interface.
- **It builds** from a fresh clone with `cargo module build`, and its tests pass.
- **A name of its own**, which no module of Sentinel 2 has and which isn't somebody's product or brand.
- **Everything in it is yours to give** under the MIT license: code, pictures, sounds, fonts. Name each library it uses.
- **It asks for no more than it needs.** What it reaches (the network, a device, files) stands in its `sentinel.toml`.
- **A `README.md`**: what it does, how to use it, what you tried it with and what you didn't.
- **A picture**, `picture.png` in its folder and shown in its README: the node at work in Sentinel 2, with nothing private in view.

## Send it

You need a GitHub account to send a change. Without one, your own copy works on your computer all the same.

1. Put the version back to the next number, for example `1.0.3`, in the module's `sentinel.toml` and in the list on the
   [first page](README.md). A new module goes out as `1.0.0`, with a row of its own in that list and its `Cargo.lock`.
2. Fork this repository on GitHub, commit your change to a branch of your fork, push it, and open a pull request from there.
   An agent can do this with GitHub's `gh` program, after it has shown you the change and you have said yes. The pull request is
   public as soon as it is open, with your GitHub name and the name and e-mail address in your commits. GitHub's settings
   give you a private address if you want one.

Keep it to one module where you can, and say in the pull request:

- what it does now that it didn't before,
- what you tried it with: the desk, the device or the program, with its version, and what you saw. "Not tried with a real desk"
  is a fine answer, as long as it's said.

Update the module's README if what it says is no longer true.

We build it, read it and run it. A change we accept ships in the next Sentinel 2, with your name.

Each new module is decided on by itself, by the maker of Sentinel 2. If yours isn't taken, it stays yours and goes on working in
your Sentinel 2.

Once your Sentinel 2 brings the change, put its node in place of yours in each project: add it, give it the same settings and
cables, delete yours, and save. Then `cargo module remove citp-server` takes your copy out.

By sending a change you put it under this repository's [MIT license](LICENSE), and you say that it's yours to give. If part of
it comes from somewhere else, name the source and its license. We can't take code under the GPL, LGPL or AGPL.
