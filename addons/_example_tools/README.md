# Tidy names (example)

A small tool add-on that uses every part of host API v2: it reads the model, renames parts as one undo step, adds a
command to the Tools and node menus, has a panel, asks you to click a part in the 3D view and marks it, and lists its
findings in Preflight with a one-click fix. `docs/addons.md` walks through the script.

Try it without the app, on a copy of a project:

```sh
upfit-cli addon install addons/_example_tools
upfit-cli addon run tidy_names tidy my-car.upfit --allow-edit
upfit-cli check my-car.upfit
```
