# Updates and your settings

## Updating

Get the new version from the page you got Upfit from. Run the installer over the old version, or unpack the new zip into a new
folder. You do not have to remove the old version first.

## The update check

Upfit can tell you when there is a newer version. It is switched on when you get Upfit, and you can switch it off.

**What it does.** The first start only tells you about the check and where to switch it off; nothing is contacted. From the second
start on, at most once a day, Upfit looks for a newer version. If there is one, a small notice shows what is new. *Open download page* opens the page in your browser, *Later* closes the notice until the next check, *Skip this version* hides
it until the version after that. Upfit does not download or install anything by itself.

If the check at start gets no answer, Upfit says nothing and does not try again until the next day. *Help > Check for updates* and *Check
now* in About always tell you the result. *The update server has no update information* means that no version has been announced yet.

**What is sent.** Upfit asks github.com, where its releases are, for two small files. GitHub passes the request on to its own download
server (githubusercontent.com). Upfit sends its version number: no id, no cookies, nothing about your PC, your files or what you do. Like
every web server, GitHub's sees your IP address.

**Switching it off.** *Help > About Upfit*, or *Workspace > Settings > Start and Discord*: untick *Check for updates when Upfit
starts*. *Check now* still works when you press it.

**Why you can trust the answer.** The files are signed. Upfit has the matching key built in and ignores everything that is not signed with
it, that is older than what it saw before, or that points to another website.

| Version you have | You hear of |
|---|---|
| a beta | newer betas and full releases |
| a full release | newer full releases. Betas only if you tick *Also tell me about beta versions* |

## Where Upfit keeps your settings

Not in the program folder. Updating, reinstalling and replacing the zip do not touch them.

| What | Where |
|---|---|
| Workspace, colours, keys, mouse, panels | `%LOCALAPPDATA%\upfit\workspace.json`, and `workspace_studio.json`, `workspace_sirens.json` for the one not in use |
| Workspaces and themes you saved | `%LOCALAPPDATA%\upfit\workspaces`, `%LOCALAPPDATA%\upfit\themes` |
| Other settings, recent files | the other `.json` files in `%LOCALAPPDATA%\upfit` |
| Add-ons you installed | `%LOCALAPPDATA%\upfit\addons` |
| Files Upfit moved out of the game | `%LOCALAPPDATA%\upfit\parked` |
| Library | `Documents\Upfit Library`, or the folder you chose |
| Exports | `Documents\Upfit\Exports`, or the folder you chose |
| Projects | where you saved them, with their notes and undo history inside |

**Removing Upfit** in Windows Settings asks whether your settings should go too. *No* is preset. Projects, the library, exports,
`parked`, `uv_layouts` and the `.bak` copies stay in any case.

**After an update** Upfit reads your old files value by value. If it cannot read one, only that value goes back to its default. Upfit
says so once and keeps the old file beside the new one, as `<name>.bak-<version>`. Settings of a newer Upfit stay in the files when you
go back to an older one.

**New arrangement of panels.** If you never changed the arrangement of a built-in workspace, it follows the new version. Your colours, keys
and mouse stay. If you changed anything in it, it stays exactly as you left it. If the new version has a panel that yours lacks, Upfit says so
once: *Workspace > Reset to* ... brings the new arrangement, and also puts keys, mouse and colours back. Workspaces you saved or imported yourself
are never changed.
