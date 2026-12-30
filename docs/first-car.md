# Your first car

From a model file to a package you can install. Work on a copy, and keep your original files.

## Which file do you have?

| You have | Start with |
|---|---|
| A ZModeler 3 project, `.z3d` | [In the app](#in-the-app), and pick the `.z3d` |
| A finished car for GTA V: `.yft` and `.ytd` files | [Get the files of a finished car](#get-the-files-of-a-finished-car) |
| Only an archive, `dlc.rpf` or `vehicles.rpf` | [In the app](#in-the-app), and pick the archive |
| OBJ, glTF, GLB or FBX | **File > Import model…**. This is a plain shape: bones, lights and materials for the game are still to be made |

You do not need ZModeler. You need the permission of a model's author before you change and share it. If the author has locked the model,
Upfit does not open it.

## Get the files of a finished car

A car for GTA V has up to four model files with the same name:

| File | What it is | Needed |
|---|---|---|
| `mycar.yft` | the model | yes |
| `mycar_hi.yft` | the detailed model for close up | if there is one |
| `mycar.ytd` | its textures | nearly always, see the note |
| `mycar+hi.ytd` | large versions of some textures | if there is one |

**From a FiveM resource:** they are in the `stream` folder. The `.meta` files are often in a folder called `data`.

**From a `dlc.rpf` add-on:** open the archive itself, with **File > Open file…** or by dropping it on the window. Upfit finds the car, its
textures and its `.meta` files in it, and asks which car you want when there are several. The archive is only read. Upfit cannot open the
game's own archives; [encrypted packs](help.md#encrypted-packs) are a case of their own. To get all files out, use
`upfit-cli rpf extract dlc.rpf --out folder`, or another program such as [OpenIV](https://openiv.com/).

For loose files, put the model files into **one folder**, together with `vehicles.meta`, `handling.meta`, `carvariations.meta` and `carcols.meta`. Upfit
then finds [the car's own values](#your-own-meta-files). A FiveM resource with a `stream` and a `data` folder can stay as it is.

> [!NOTE]
> A car without a `.ytd` of its own can be packaged only if it needs nothing but the textures the game shares between cars. Otherwise
> the build stops and names the missing textures.

Cars often use textures that the game shares between all vehicles, for example for tyres and glass. They are not in the car's own
`.ytd`, so these parts can look plain in Upfit. The import report lists them.

## In the app

1. Start Upfit and choose **Upfit Studio**. In the **Workspace** menu pick **ZModeler** or **Blender** if you know one of them,
   or **Upfit**. This sets panels, keys and mouse.
2. Choose **File > Open file…** and pick the `.z3d`, the `.yft` or the `.rpf`. For a `.yft` Upfit shows the model and texture files it found beside
   it, for an archive those it found inside.
   Press **Open**. The import report says which `.meta` files were read.
3. Choose **File > Save project as…** (*Save As…* in the ZModeler workspace). A project is a folder whose name ends in `.upfit`.
   Your original file is not changed.
4. Open the **Meta** tab and check the model name, or give the car one. Use small letters, digits and `_`, for example `mycar`.
   This is the name you will spawn.
5. Make your changes.
6. Open the **Preflight** tab and press **Check a trial export**. Preflight looks for known mistakes before you export. *Go to* shows the
   place, *Fix* repairs it where Upfit can.
7. Open the **Export** tab. Fill in title, author and credits, and press **Build package**.

Next: [Put your car in the game](install-in-game.md).

## On the command line

A finished car becomes a package in one step:

```text
upfit-cli package police2.yft --name mycar --title "My Car" --author "Me" --out out/mycar
```

To change the car first, make a project of it:

```text
upfit-cli import yft police2.yft --out mycar.upfit
upfit-cli meta init mycar.upfit --name mycar
upfit-cli check mycar.upfit
upfit-cli package mycar.upfit --name mycar --title "My Car" --author "Me" --out out/mycar
```

`meta init` adds the metadata the project does not have yet, with the values of the game's police car. It leaves the car's own files
alone. `check` may say that sirens have "no row in the siren setting": the project has no siren pattern of its own yet, and the package
gets the one of the game's police car.

A ZModeler project can be packaged directly too:

```text
upfit-cli package car.z3d --name mycar --title "My Car" --author "Me" --out out/mycar
```

The result is in `out/mycar/lml/mycar` and `out/mycar/fivem/mycar`.

If you leave out `--author`, the build adds a note that starts with "The package names no author". It is only a reminder, and the package is
complete without one. In the app the author is a field on the **Export** tab.

## What changes when you open and export a car

- **The physics parts are rebuilt**: collision groups and breakable glass. The import report says what was kept, approximated or
  dropped. An exported car is never identical to the file you opened.
- **The liveries stay.** Upfit keeps the textures of the car's own `.ytd`, also liveries (`..._sign_1`, `..._sign_2` and so on) that no
  material uses. It warns when a number is missing from the set. Only pictures the game draws itself, `script_rt_...`, are left out.
- **The car's own `.meta` files stay**, with the limits in the next section.

Both were tried in the game with cars made from the game's own `police2`: one with four liveries, one with its own four `.meta` files. Other
cars can differ. Keep your original files and compare.

## Your own meta files

A car has four `.meta` files: `vehicles` (the car itself), `handling` (how it drives), `carvariations` (colours and liveries) and
`carcols` (sirens and mod kits).

Opening a `.yft` also reads the car's own `vehicles.meta`, `handling.meta`, `carvariations.meta` and `carcols.meta`, from its folder or
the `data` folder of its package. For files that are missing, a package uses the values of the game's police car, and Upfit says so.
The output names the files it used. `--no-own-meta` leaves them out, `--meta <file or folder>` names others.

- The line starts with `meta files: the car's own values are kept, from` and lists the folder and the files. In the app it is in the
  import report.
- If a file holds several cars, only the entries of this car are taken.
- If the package gets another model name, the entries are renamed with it.
- Files that are written for another car are not used when Upfit finds them by itself. A warning says so. If you name them with
  `--meta`, Upfit uses their values and warns you.
- If the files are somewhere else, name the folder with `--meta`. Then only the files in it count:

  ```text
  upfit-cli package police2.yft --name mycar --meta path/to/metas --out out/mycar
  ```

**What is not carried over**

- **Part models of mod kits.** The kit entries are kept. A warning names the part models; copy their `.yft` files into the `stream`
  folders of the package yourself.
- **Other `.meta` files**, such as `vehiclelayouts.meta`. A warning names them. If the car needs them, copy them into the package and
  add them to `install.xml` and `fxmanifest.lua`.
- **Files beside a `.z3d`.** Opening a `.z3d` reads no `.meta` files. Give them to `upfit-cli package` with `--meta`, or fill in the
  forms on the **Meta** tab.

**Change values**

- **In the app:** the forms on the **Meta** tab, and the **Lighting** tab for sirens.
- **Single values on the command line:**

  ```text
  upfit-cli meta set mycar.upfit handling.meta fMass 1800
  upfit-cli meta get mycar.upfit handling.meta fMass
  ```

- **The siren pattern of another file:**

  ```text
  upfit-cli lighting import-carcols mycar.upfit my-carcols.meta
  ```

- **The names the game shows:**

  ```text
  upfit-cli meta names mycar.upfit --display "My Car" --make "Acme"
  ```

Then compare the files in the `data` folder of the package with your originals.
