# How many sirens fit

GTA V drives 20 sirens per car. With a plugin, the SirenSetting Limit Adjuster, it is 32. Every player who sees the car needs that
plugin, not only you.

> [!IMPORTANT]
> Nothing on this page has been tried in the game yet: not more than 20 sirens, not siren ids above 255, not a car with 128 bones. The
> numbers come from files Upfit read and wrote, and from the plugin's own readme.

## Set the limit of your car

In the app, open the **Lighting** tab and set **Siren limit** to 20 or 32. Choose 32 only if every player has the plugin.

If the pattern has more rows than the limit, `upfit-cli check` and the checks in the app warn:

```text
The siren setting has 32 rows but the project's siren limit is 20: rows 21 to 32 are above it (12 too many).
Without the SirenSetting Limit Adjuster these lights do not work.
```

Remove the extra sirens, or set the limit to 32 if your players have the plugin.

**A project from a newer Upfit.** If a project was made for more sirens than your version knows, Upfit treats the limit as 32 and shows a
note that ends with "this version handles 32. The setting is kept as it is". Saving does not change the setting. It changes only when you
choose 20 or 32 yourself.

## Is there room for more?

Every siren needs a bone, and a car can have 128 bones. Doors, wheels, lights and glass use bones too. Upfit counts them for you, in the
**Lighting** tab and at the end of `upfit-cli check mycar.upfit`. For the game's own police cruiser `police2` it says:

```text
94 of 128 bones used, 18 of them sirens. Room for 2 more because of the siren limit of 20
```

With the limit set to 32, the same car has room for 14 more. The line names what runs out first, the siren limit or the bones.

More than 128 bones is an error. The package is still written, but its verdict is ERRORS and `upfit-cli package` ends with exit code 3. Do
not use that package: remove bones the car does not need, or join parts that never move by themselves, and build again.

## Siren ids

Each siren pattern has a number, its siren id. Without the plugin the game knows only the ids up to 255. With it, higher ids work too.
Upfit picks a fitting id by itself.

If you choose one yourself: **0, 255 and 65535 are reserved by the plugin. Do not use them.** 255 and 65535 are an error at every
siren limit, in `check`, `package`, `verify` and the app's export. The message says that the id "is reserved by the SirenSetting Limit
Adjuster and must not be used" and names the ids you can take. The package is still written, but its verdict is ERRORS and
`upfit-cli package` ends with exit code 3. Change the id and build again.

## Check finished packs

`verify` cannot see whether your players have the plugin. Tell it:

```text
upfit-cli verify path/to/pack --siren-limit 20
upfit-cli verify path/to/pack --siren-limit 32
```

In **Upfit Check** it is the question **Players have the limit adjuster: not sure / no / yes**. Upfit does not remember the answer.

| You say | In Upfit Check | Siren ids from 256 to 65534 | More than 20 lights |
|---|---|---|---|
| nothing | not sure | reported, not changed | reported |
| `--siren-limit 20` | no | reported, a repair is offered | reported |
| `--siren-limit 32` | yes | fine | fine up to 32 |

- "Not changed" has one exception: if two packs use the same id for different patterns, Upfit offers a new id.
- The reserved ids 255 and 65535 are always reported, and a repair is offered.
- `verify` writes nothing unless you add `--fix`. `--fix --dry-run` shows the changes first.
