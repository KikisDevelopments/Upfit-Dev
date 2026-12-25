# Contributing to Upfit

Bug reports, fixes and add-ons are welcome. [Getting help](help.md#report-a-bug) says what a bug report needs. For anything larger than a fix, open an issue first so that we can
agree on the approach.

## Build

You need Windows, Rust 1.100 or newer from [rustup](https://rustup.rs), and the Visual Studio Build Tools with the *Desktop development
with C++* workload. The toolchain is set in [rust-toolchain.toml](../rust-toolchain.toml).

```
cargo build -p upfit-app -p upfit-cli --release
```

This builds `target/release/upfit.exe` (the app) and `target/release/upfit-cli.exe`.

## Test

```
cargo test --workspace --release --no-fail-fast
```

Some tests need sample vehicles or files extracted from a GTA V installation. Neither may be passed on, so they are not in the
public repository, and tests that can only run with them were left out of it. A few of the others have such a part: it returns
early, usually prints a line starting with `SKIP` or `skip` (`-- --nocapture` shows it), and still counts as passed.

`crates/upfit-limits/support/samples.rs` says where tests look for a model, if you have one of your own to try.

So a green run does not cover real vehicles. If you change the exporter, the importer or the `.z3d` reader, say in the pull
request which vehicles you tried.

`UPFIT_BLESS=1` rewrites expected files and the generated part of `docs/addons.md`. Read the diff before you commit.

The tests in `apps/upfit-app/src/glass_test.rs` draw on the graphics card. They skip when there is none.

`cargo test --workspace --release --no-default-features` tests a build without locked exports (feature `export-lock`).

`docs/cli.md` is generated. After changing a command or its help text, run
`upfit-cli gen-docs > docs/cli.md` in git-bash; a test fails when the file is out of date.

## Where things are

[architecture.md](architecture.md) explains the crates and how data moves through them. In short:

- Anything that changes a model is an undoable edit in `upfit-scene`, so that undo, autosave and crash recovery
  keep working. Do not change the scene any other way.
- Logic goes in a crate without UI. `upfit-app` and `upfit-cli` call the same functions.
- Keyboard shortcuts go through the `ACTIONS` table of the app. Never read a key directly.

## Add-on or core change?

Write an **add-on** when the feature serves one plugin, one server framework or one workflow: a config file
writer, a one-click tool, a wizard. Add-ons are Lua scripts, need no Rust, and people can switch them off.

Make a **core change** for file formats, the exporter, the renderer, mesh operations, or something the add-on
API cannot do yet.

To start an add-on:

```
upfit-cli addon new my_addon path/to/my_addon
upfit-cli addon install path/to/my_addon
```

[addons.md](addons.md) is the reference. [addons/_example](../addons/_example) and
[addons/_example_tools](../addons/_example_tools) are small working examples.

## UI changes

Attach screenshots from before and after, and describe the steps you took. Use a vehicle whose author allows it, without real
brand logos.

## Clean-room rules

Pull requests that break these rules cannot be merged.

- **CodeWalker** has no licence for the whole project, and **Sollumz** is under the GPL and has its own authors. You may read
  them to understand a format, and cite them. Do not copy or translate their code.
- The same goes for plugins such as ELS-FiveM, DLS and Luxart Vehicle Control. Learn the file format from them. Do not take
  code or template files: the add-ons here are under the MIT licence.
- **Closed programs** such as ZModeler are black boxes. Compare the files they write. Do not disassemble, decompile or unpack
  them. The code that recognises and writes the model lock, `crates/upfit-lockmark`, was made that way: its lock layout was
  worked out only by comparing locked and unlocked files exported from ZModeler. No ZModeler code was examined for it.
- Say where a format fact comes from: a measured file, a public document or a named tool. Mark anything you have
  not confirmed as unverified.
- Check the licence of every new dependency. It has to be compatible with the GPL, version 3.

## Never commit

- Game files, or anything copied from them.
- Other people's models, textures or templates, even free ones.
- Names, folders or addresses from your own PC.

## Commits and pull requests

- Commit subjects are one line that starts with the area, then says what changed:
  `library: insert a part as one SceneEdit`, `export: display name registered in the FiveM resource`.
- Keep one topic per commit, and stage files by name.
- In the pull request, say what you tested and what you did not. "Not tested in game" is a fine answer.
- You may use AI assistants. Say so in the pull request, and read and test what you submit: you are responsible for it.
- Add a line to [CHANGELOG.md](../CHANGELOG.md) when users will notice the change. If the newest version there is already released,
  start an `[Unreleased]` section above it.

By contributing you agree that your work is released under the licence of the files you change, see
[LICENSING.md](../LICENSING.md). Please also read the [code of conduct](../.github/CODE_OF_CONDUCT.md).
