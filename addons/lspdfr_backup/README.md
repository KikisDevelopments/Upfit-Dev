# LSPDFR backup registration - Upfit add-on

Makes the car, or a fleet, callable as backup in LSPDFR. Single player only. Off until you use it. **Nothing here has been tested in game yet.**

The car itself must be installed first. A backup entry for a missing car can crash LSPDFR.

| Target | What Upfit writes into the package | What you do |
|---|---|---|
| Stock LSPDFR 0.4.9 | `gamefiles/lspdfr/data/custom/agency_upfit_<model>.xml`: a new agency with this car. LML copies it into the game folder | Pick the agency at the top of the backup menu |
| Stock, "Answer normal calls" (off) | also `backup_upfit_<model>.xml` for the areas you tick | See the warning below |
| Ultimate Backup 1.8.7.1 | `backup_setup/UltimateBackup/1_vehicle_line.txt`, `2_special_unit.txt` | Paste them into the plugin's XML |
| Policing Redefined 1.0.0.5 | `backup_setup/PolicingRedefined/1_vehicle_line.txt`, `2_special_unit.txt` | Paste them into the plugin's XML |

## Units

| Unit | Stock LSPDFR | Ultimate Backup | Policing Redefined |
|---|---|---|---|
| Patrol, sheriff, state | yes | yes | yes |
| Female | patrol unit with female officers (no type of its own) | own type | own type |
| K9 | patrol unit **without a dog** | with dog, no special unit | with dog |
| SWAT, NOOSE SWAT | yes, own agency | yes | yes |
| Helicopter, NOOSE helicopter | yes, own agency | yes | yes, but no special unit |
| Ambulance / EMS, fire | yes, own agency | yes | yes |
| Prisoner transport | as a duty of patrol cars, or a unit of its own | yes, needs Stop The Ped | yes |
| Patrols on its own | yes; probably needs "Answer normal calls" | no such setting | no such setting |
| Boats | no | no | no |

**Uniforms.** Set Officers to "Own uniforms" and paste one outfit per row from EUP Menu
(`Top=49:1` ...) or from an Ultimate Backup officer (`comp_shirt="15"` ...). LSPDFR gets them as an
outfit file of its own (`outfits_upfit_<model>.xml`), counted from 0; the plugins get the numbers as they
are. Rain and snow uniforms work in the plugins only. The clothes are not included: the player needs the
same EUP packs.

**Fleet.** "More cars and units" adds other cars to the unit, or more units of any type. Fill it in for
one car of the fleet only; every car named there must be installed. In a batch export you need not type
the names: tick "Take in all cars of a batch export" in one car, and every other car of the batch that
has LSPDFR backup settings joins that car's files. The others then have no backup files of their own,
so install all of them, and remove the backup files when you remove that one car.

Files that appear when these options are used: `3_own_set.txt` (a unit variation with your officers, dog
and crew), `4_transport_line.txt`, and a folder `unit_<n>_<type>` per extra unit.

`backup_setup/README.txt` in the package has the steps for the chosen targets: which file, where
in it, the chances, special areas, updates and removing. `backup_setup` installs nothing.

**"Answer normal calls" is untested.** Nobody has confirmed whether LSPDFR adds such a file to
the usual agencies of an area or uses it instead of them. In the worst case only this car answers
in those areas. Deleting `backup_upfit_<model>.xml` undoes it. Upfit never changes LSPDFR's own
files and never overrides one of its agencies.

**Why the plugins need a paste.** Neither has an option for extra files, and Upfit does not edit
your plugin files. The blocks sit between `<!-- Upfit: <model> begin -->` and `end`, so they are
easy to find again. They are `.txt` so they open in a text editor and are not mistaken for
complete files. Names are written with character codes (`&#xF6;`), which survive any encoding.

**When you uninstall the car**, remove the blocks from the plugin files first, then check
`lspdfr/data/custom` for left-over `*_upfit_<model>.xml` files.

## Checks

| Code | Meaning |
|---|---|
| `BAK/E1` | Model name missing or invalid |
| `BAK/E2` | No area ticked (or only Cayo Perico for Ultimate Backup, which has no such area) |
| `BAK/E3` | Own officer list empty or not a model name |
| `BAK/E4` | An extra is both always on and always off |
| `BAK/E6` | Car name in "More cars and units" missing, invalid or twice in one unit |
| `BAK/E7` | A uniform cannot be read, is empty, holds two outfits, or is for the other gender |
| `BAK/E8` | No uniform for normal weather, or none with numbers for the plugins |
| `HOST/FORM` | A number is out of range (share of calls 1-100 and so on) |
| `BAK/W1` | "Answer normal calls" is on |
| `BAK/W2`, `W3` | Officer model not in Upfit's list; freemode ped, which would have no uniform |
| `BAK/W4` | No target ticked |
| `BAK/W5`, `W6` | Extra not on the model; extra above 12, which the plugins do not know |
| `BAK/W7` | Cayo Perico is left out for Ultimate Backup |
| `BAK/W8` | Sheriff with only the city ticked |
| `BAK/W9` | Special unit without a response type |
| `BAK/W10` | "Answer normal calls" without the stock target |
| `BAK/W11` | K9 with stock LSPDFR: no dog there |
| `BAK/W12` | Rain and snow uniforms are left out for stock LSPDFR |
| `BAK/W13` | A helicopter unit with a model that is no helicopter |
| `BAK/W14` | Helicopter with Policing Redefined: no special unit |
| `BAK/W15` | "Patrols on its own" without "Answer normal calls" or without stock LSPDFR |
| `BAK/W16` | Prisoner transport without free rear seats |
| `BAK/W17`, `W18` | An extra duty, or "Answer normal calls", has no unit it applies to |
| `BAK/W19` | Female unit with male officers |
| `BAK/W20`, `W21` | A uniform has no numbers for the plugins; uniforms filled in but not used |
| `BAK/W22` | More people in a unit than the car has seats (counted by its `seat_*` bones) |
| `BAK/W23` | "Take in all cars of a batch export" is ticked in several cars; the first one is used |
| `BAK/W24` | A car of the batch has its own officer list, which the shared files cannot hold |
| `BAK/I1`, `I2` | A plugin is ticked: paste needed |
| `BAK/I3`, `I4`, `I5` | EUP, the other cars, or Stop The Ped must be installed |

An error stops this add-on's files; the rest of the package is still built.

Files: `main.lua` (form), `backup.lua` (writers and checks), `guide.lua` (the package's README).
Tests: `crates/upfit-addons/tests/backup.rs`.
