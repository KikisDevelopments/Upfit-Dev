# Getting help

What Upfit needs, what is known not to work, how to report a problem, and where your files are.

## System requirements

| | |
|---|---|
| Windows | 10 or 11, 64-bit. Upfit is developed and tested on Windows 11, and has not been tried on Windows 10 yet |
| Graphics | A driver with Vulkan or DirectX 12. We have not measured which cards are too slow |
| Game | GTA V Legacy, only to use what you export. Upfit itself starts without the game |
| Single player | [Lenny's Mod Loader](https://www.lcpdfr.com/lml/index/) and a trainer |
| FiveM | A server you can add resources to. FiveM for GTA V Enhanced is not supported |

Upfit needs no account, no ZModeler and no Rust. Rust is only for [building it yourself](../README.md#build-from-source).

## Known issues

**Export**

- The part models of a car's own mod kits are not imported. A warning names them.
- `.meta` files other than `vehicles`, `handling`, `carvariations` and `carcols` are not carried into the package. A warning names them.
- Opening a `.z3d` reads no `.meta` files. `upfit-cli package` takes them with `--meta`.
- `upfit-cli batch` has no `--meta`, and a car that you import into an existing project with `--into` does not bring its `.meta` files.
- A car without its own `.ytd` can be packaged only if it needs nothing but the game's shared textures.
- Upfit opens `.rpf` archives, but not the game's own ones. *Upfit Check* reads archives too, also those inside a `dlc.rpf`, but it repairs nothing in
  them: unpack the archive with `upfit-cli rpf extract`, repair the folder, and build it again with `upfit-cli rpf build`.
- Tried in story mode on one PC: the packs loaded, the cars spawned, and the game showed the display name of a car that had one. That is all that is known about the `dlc.rpf` that the Export tab can build. [How to install it](install-in-game.md#if-you-use-dlcrpf-add-ons)
- Generated detail levels, the simple versions of the car for far away, have not been tried in the game. From beta 2 on, L2 meets its target like L3 and L4, but the seams between neighbouring parts are not exact in it.

[Your first car](first-car.md#your-own-meta-files) says what to do about the `.meta` files.

**Checks**

- No findings does not mean that the game will run. The check lists what it did not read.
- A siren setting that is not in the package is an error in `upfit-cli check` and `package`, even if another pack of yours has it.
  [What to do](install-in-game.md#the-siren-setting-is-missing).
- Upfit cannot see whether players have a siren limit plugin. [Tell it](siren-limit.md#check-finished-packs) before you let it repair siren ids.

**Editing**

- There is no bevel, cut or inset tool.

**Starting**

- The programs and the installer are code-signed. The publisher Windows shows is the developer's own name, not "Upfit". The
  certificate is new, so Windows SmartScreen can still warn for a while. A build you compile yourself is not signed, and Smart App
  Control, which is on for some Windows 11 PCs, can block it.

**Not tried in the game yet:** models whose shape was edited in Upfit, glass, generated detail levels and collision, mod kits, add-on
files, more than 20 sirens, and anything on a FiveM server. The [README](../README.md#status) has the whole list, and says what was tried.

### Encrypted packs

Most add-on packs are not encrypted. For one that is (with AES), Upfit needs a key that is in every copy of the game. It asks first, then
reads `GTA5.exe` of your own game, takes the key from it and keeps it in memory until you close Upfit. The key is not saved, and nothing in
the game folder is changed. **This has not been tried on a real encrypted pack yet.**

| Message | What it means |
|---|---|
| "Upfit did not find the key in this GTA5.exe" | It may be a newer or changed version of the game. Choose another `GTA5.exe`, or ask the author for an open pack |
| "… did not open with the key from your GTA5.exe" | The pack was encrypted with another key, or it is damaged |
| "… is encrypted the way the game's own archives are (NG)" | Upfit cannot open the game's own archives |

## Report a bug

Look at the list above first. Then use the
[bug report form](https://github.com/KikisDevelopments/Upfit-Dev/issues/new/choose).

**Please include**

- the version, system and graphics card: **Help > About Upfit > Copy version info**. For the command line tool, `upfit-cli --version`
- what kind of file you opened, and the steps, one by one
- the exact words of the message

**Useful attachments**

| Problem | Attach |
|---|---|
| Something in the app looks wrong | A screenshot of the whole window |
| Opening a car | The text of the import report (**File > Import reports**), or of `upfit-cli import info mycar.yft` |
| A finding you think is wrong | The text of the finding, or of `upfit-cli check mycar.upfit` |
| A pack that Upfit Check misreads | The text of `upfit-cli verify path/to/pack`, and the lines of the `.meta` file it names |
| The car does not work in the game | Single player or FiveM, what happens and when, the output of `upfit-cli verify` and `upfit-cli validate`, and the lines about your car in `vfs.log` |
| Upfit closes by itself | What it prints when you start it from a terminal |

**Please do not attach** game files, or models and textures of other authors, not even free ones. If a sample is needed, we ask for
something you made yourself.

Logs and reports can contain folder names with your user name. Look through them before you post.

**Questions** go through the same page: choose *Question*. **Security problems** do not belong in a public issue, see
[SECURITY.md](../SECURITY.md). **Bad behaviour** in the project: write to the address in the
[code of conduct](../.github/CODE_OF_CONDUCT.md).

## Where Upfit keeps your files

Not in the program folder, so updating or reinstalling Upfit keeps them.

| What | Where |
|---|---|
| Settings: workspace, colours, keys, recent files | `.json` files in `%LOCALAPPDATA%\upfit` |
| Workspaces and themes you saved | `%LOCALAPPDATA%\upfit\workspaces` and `themes` |
| Add-ons you installed | `%LOCALAPPDATA%\upfit\addons` |
| Files Upfit moved out of the game | `%LOCALAPPDATA%\upfit\parked` |
| Library | `Documents\Upfit Library`, or the folder you chose |
| Exports from the app | `Documents\Upfit\Exports`, or the folder you chose |
| Projects | where you saved them. Notes and undo history are inside |

To open the first folder, paste `%LOCALAPPDATA%\upfit` into the address bar of Explorer. When you remove Upfit in Windows Settings,
it asks whether the settings should go too. Look into `parked` before you delete it by hand: it can hold files of your game.

[Updates and your settings](updates.md) has the full list, and says what the update check does and how to switch it off.
