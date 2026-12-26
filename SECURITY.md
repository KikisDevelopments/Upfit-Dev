# Security

## Supported versions

Only the newest beta gets fixes. They go to the `main` branch first and into the next beta.

## Reporting a problem

Please do not open a public issue for a security problem. Use
[Report a vulnerability](https://github.com/KikisDevelopments/Upfit-Dev/security/advisories/new) on the repository's Security tab. The
report stays private between you and the maintainer.

The button needs a GitHub account. If you have none, or the button is missing, write to the address in the
[code of conduct](.github/CODE_OF_CONDUCT.md#reporting) with "Security" in the subject. Please do not put the details in an issue.

Say which version or commit you used, what happens, and how to reproduce it. A small file that triggers the problem helps, as
long as you made it yourself: no game files and no other authors' models.

Upfit is made by one person, so an answer can take some days.

## What counts

Report privately:

- a model, texture, metadata, project, library or workspace file that makes Upfit run code, or write or move files outside the
  folder you chose
- a file that makes Upfit open other files or network addresses by itself
- an add-on that gets out of its sandbox, or changes models or adds scripts without the permission you gave
- an add-on package that installs files outside the add-ons folder

Please use an ordinary issue for these:

- a file that only makes Upfit close or show an error
- a way around the model lock (see below)

Report problems in GTA V, FiveM, mod loaders or other people's plugins to their makers.

## Add-ons

Add-ons are Lua scripts that run in a sandbox.

- The script gets Lua's table, string, math and UTF-8 libraries. The file, operating system, package and debug libraries are
  not loaded, and there is no network function. Functions that load other code are removed; `require` finds only the add-on's
  own files. This is set up in [runtime.rs](crates/upfit-addons/src/runtime.rs) and tested in
  [sandbox.rs](crates/upfit-addons/tests/sandbox.rs).
- Each call has a limit on instructions, time and memory.
- An add-on returns the text of the files it wants to add, and Upfit writes them into the package. Upfit checks the paths and
  refuses those that leave the package or replace its own files, see [security.rs](crates/upfit-export/tests/security.rs).
- An add-on lists the abilities it needs in its manifest. One you installed yourself must be allowed once before it can change
  a model.
- It needs a second permission, `export.scripts`, before it can put scripts into a package. The app asks before it builds, names
  the add-on and the files, and leaves them out unless you allow it. You can take the permission back in the Add-ons window. On
  the command line it is `upfit-cli addon allow-scripts`.

The sandbox limits what an add-on can do to your PC. It does not check what an add-on writes into a package, so read files meant
for a server before you install them. Only build packages from projects and with add-ons you trust.

## Known limits

- The released programs and the installer are code-signed. Only use a file from the official releases page. You can also compare
  its SHA-256 sum with the one listed there before you start it.
- Upfit contains Lua 5.4.7. A known bug in its `gmatch` function is avoided from the outside, not patched.

## Model lock

The model lock is not a security feature. It records that the author does not want the model edited, and Upfit respects that.
Other tools can ignore or remove it. A file that Upfit wrongly treats as locked, or as not locked, is a bug, and we would like
to hear about it.
