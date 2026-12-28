# Roadmap

What comes next, in order. There are no dates. What works today is in the [README](README.md#features), and what is in this version is in
the [changelog](CHANGELOG.md).

## Done

- **First beta, `0.1.0-beta.1`.** An installer and a portable version for Windows, code-signed.
- **First in-game round**, in single player. The [README](README.md#status) lists what was tried.

## Next

| # | Item | State |
|---|---|---|
| 1 | **More in-game testing.** Models whose shape was edited in Upfit, glass, generated detail levels and collision, mod kits, add-on files, and a FiveM server | not started |
| 2 | **Better generated detail levels.** Lighter L3 and L4 (done in 0.1.0 beta 1.1), a lighter L2 (done in beta 2), exact seams in L2, cleaner close up | started |
| 3 | **Updates that install themselves** | not started |
| 4 | **macOS and Linux versions.** Editing and exporting. Installing to the game and testing stay on Windows. Planned, not promised | not started |
| 5 | **Opening Blender files** (`.blend`), as an add-on. Needs Blender on the PC | not started |
| 6 | **Reading `.rpf` archives** | not started |
| 7 | **Second monitor.** Move a view into a window of its own | not started |
| 8 | **Upfit Guard** | coming soon |
| 9 | **Upfit Meta.** A fourth tool on the start screen for working on a vehicle pack's meta files directly, without opening a model: with a preview of each change, a backup, and undo | planned, after the beta |

## Known gaps

The list for users, with what to do about each, is in [known issues](docs/help.md#known-issues).

- Models whose shape was edited in Upfit have not been tried in the game.
- The part models of a car's mod kits, and `.meta` files other than the usual four, are not carried into a package. Upfit names them.
- In the generated detail level L2 the seams between neighbouring parts are not exact, and generated levels have not been tried in the game.
- There are no bevel, cut or inset tools.
- Upfit writes no `.rpf` archives, and *Upfit Check* does not read them.
- Files for ELS, DLS, ULC, Luxart Vehicle Control, FiveM frameworks and LSPDFR backup have not been tried in the game or on a
  server.
- A test program of the app has crashed a few times with a memory error whose cause is not known.

## Later, order not decided

- Livery tools, as an add-on.
- Writing `dlc.rpf`.
- A list inside the app of add-ons other people published. Writing and installing add-ons works today.

Ideas and votes are welcome as [feature requests](https://github.com/KikisDevelopments/Upfit-Dev/issues).
