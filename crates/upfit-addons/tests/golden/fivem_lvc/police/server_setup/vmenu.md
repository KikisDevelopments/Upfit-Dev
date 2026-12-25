# vMenu and `mycar`

NOT YET TESTED ON A LIVE SERVER.

## vMenu Enhanced (version 1.0 and later)

It finds add-on cars by itself. In `server.cfg`, `ensure` this resource before `vMenu.Enhanced`.

Optional, to give the car its own category: add it to `vMenu.Enhanced/config/vehicle-categories.json`, then restart vMenu. A car can be in one category only.

```json
{ "Police": ["mycar"] }
```

To limit it, grant `vMenu.Enhanced.Menus.VehicleSpawner.Categories.police` only to the group that may use it.

## Older vMenu (3.x)

Add `"mycar"` to the `"vehicles"` list in `vMenu/config/addons.json`, then restart vMenu. Do not replace the file: other add-ons are listed there too.

```json
"vehicles": ["mycar"]
```
