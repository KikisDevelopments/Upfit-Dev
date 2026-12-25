# Roadmap

What comes next, in order. There are no dates. What works today is in the [README](README.md#features), and what is in this version is in
the [changelog](CHANGELOG.md).

## Next

| # | Item | State |
|---|---|---|
| 1 | **First beta, `0.1.0-beta.1`.** An installer and a portable version for Windows | in progress |
| | **In-game test round**, together with the beta. Until now only unchanged and locked exports of two of the game's own police cars were tried. Next: edited models, complete packages, glass, generated detail levels, siren patterns, mod kits and add-on files | not started |
| | **Signed programs**, so that Windows knows who made them | not started |
| 2 | **macOS version.** Editing and exporting on a Mac. Installing to the game and testing stay on Windows | not started |
| 3 | **Reading `.rpf` archives** | not started |
| 4 | **Second monitor.** Move a view into a window of its own | not started |
| 5 | **Upfit Guard** | coming soon |

## Known gaps

The list for users, with what to do about each, is in [known issues](docs/help.md#known-issues).

- Nothing edited inside the app, and no complete package, has been tested in the game.
- The part models of a car's mod kits, and `.meta` files other than the usual four, are not carried into a package. Upfit names them.
- Generated detail levels L3 and L4 are heavier than their targets and look rough close up.
- There are no bevel, cut or inset tools.
- Upfit writes no `.rpf` archives, and *Verify files* does not read them.
- Files for ELS, DLS, ULC, Luxart Vehicle Control, FiveM frameworks and LSPDFR backup have not been tried in the game or on a
  server.
- A test program of the app has crashed a few times with a memory error whose cause is not known.

## Later, order not decided

- Livery tools, as an add-on.
- Writing `dlc.rpf`.
- Finding and installing community add-ons from inside the app.

Ideas and votes are welcome as [feature requests](https://github.com/KikisDevelopments/Upfit-Dev/issues).
