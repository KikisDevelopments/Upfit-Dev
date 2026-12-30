# Roadmap

What comes next, beta by beta. There are no dates, and planned is not promised. What works today is in the [README](README.md#features), and what is in this version is in
the [changelog](CHANGELOG.md).

## Done

- **First beta, `0.1.0-beta.1`.** An installer and a portable version for Windows, code-signed.
- **First in-game round**, in single player. The [README](README.md#status) lists what was tried.

## Beta 3: released

Out now. The [changelog](CHANGELOG.md) has the details.

- **A better preview of lights and sirens**, with a stage view. It is an approximation of the game, not a copy of it.
- **Stock siren settings** for 41 of the game's cars.
- **A view in a window of its own**, for a second monitor.
- **Updates that install with one click.**
- **`.rpf` archives.** Opening a car straight from a `.rpf` archive, and building a `dlc.rpf` from the Export tab. Tried in story mode on one PC: the packs loaded and the cars spawned.
- **Clearer wording** throughout the app.

## Beta 4: next release

- **Upfit Meta.** A fourth tool on the start screen for a vehicle pack's files, without opening a model: `vehicles.meta`, `carcols.meta`, `carvariations.meta`, `handling.meta`, and the vehicle files of ELS, DLS, ULC and Luxart Vehicle Control. It opens a `dlc.rpf` directly.
- **Improvements to the siren editor.**
- **Features users ask for.**

## Beta 5: planned

- **macOS and Linux versions.** Editing and exporting. Installing to the game and testing in it stay on Windows.
- **Upfit Guard.** A tool for people who publish or sell their models: it puts a mark in a model that says whose it is, and looks for that mark in a file later. It works offline.
- **Light stages** for ELS, DLS and ULC in Upfit Sirens.

## Beta 6: planned

- **Upfit in a browser.** A version that runs on your own server, such as a home server, and is used from a web browser.

## Later, not assigned to a beta

- **Rotating lights.**
- **More than 32 sirens on a car.**
- **Opening Blender files** (`.blend`), as an add-on. It will need Blender installed on your PC.
- **Livery tools**, as an add-on.
- **A list of community add-ons inside the app.** Writing and installing add-ons works today.

## Known gaps

The list for users, with what to do about each, is in [known issues](docs/help.md#known-issues).

- Models whose shape was edited in Upfit have not been tried in the game.
- The part models of a car's mod kits, and `.meta` files other than the usual four, are not carried into a package. Upfit names them.
- In the generated detail level L2 the seams between neighbouring parts are not exact, and generated levels have not been tried in the game.
- There are no bevel, cut or inset tools.
- Upfit cannot open the game's own `.rpf` archives, and *Upfit Check* repairs nothing inside an archive.
- Files for ELS, DLS, ULC, Luxart Vehicle Control, FiveM frameworks and LSPDFR backup have not been tried in the game or on a
  server.
- A test program of the app has crashed a few times with a memory error whose cause is not known.

Ideas and votes are welcome as [feature requests](https://github.com/KikisDevelopments/Upfit-Dev/issues).
