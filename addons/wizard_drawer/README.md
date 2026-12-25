# Drawer / tray wizard

Makes equipment in the boot move by itself: a drawer that slides out, or a tray that swings, when
the boot is opened. It does the steps of the `cargodoor` tutorial for you.

**A sliding cargodoor has not been tested in the game yet.** See "Test it in the game" below.

**Where:** select the drawer or tray, then Tools > Drawer / tray wizard, the right-click menu of the
part, or the Modify list (type "drawer").

The equipment has to be a part of its own. If it is still one piece with the car, detach it first.

## The five steps

1. **What moves?** The selected parts, with everything below them, and their size.
2. **What opens it?** The *name* of the moving part tells the game when to move it. `cargodoor` moves
   with the boot. The door, bonnet and boot names are there for vehicles that do not have that part.
3. **How does it move?** Slide: which way and how many cm. Swing: where the hinge is and how many
   degrees. The view shows the closed box in grey, the open box in blue, and the way between them in yellow.
4. **Details.** Where the new dummy hangs and sits, collision, detail levels, the parts' own axes.
5. **Check and apply.** The list of every change. Apply is one Undo step.

## What it makes

- A dummy with the chosen name, under the chassis, straight with the car.
- The equipment below that dummy. It stays where it is.
- The slide or hinge on the dummy.
- A collision box around the equipment, named like the dummy with `[COL]`. Without collision the
  game does not move the drawer.

Detail levels are kept. "Contents: close-up level only" deletes L1 and further of everything except
the biggest part, because things inside a drawer are not seen from far away.

## Changing or removing one

- Run the wizard on a finished drawer to change it. It never puts a drawer inside a drawer.
- A car can have one `cargodoor`. For a second drawer, step 2 offers "Add it to that cargodoor":
  both then move together.
- Undo (Ctrl+Z) takes back the last change. "Remove drawer" turns a drawer into plain parts again,
  also later. It does not bring back detail levels you had deleted, or axes you had straightened.
- A `cargodoor` made by hand can be changed, but not removed, by the wizard.

## It refuses

The car's own parts (doors, boot, seats, lights, wheels), parts that are not exported, a name that is
already used, a distance or angle of 0, and a model that already has 128 bones.

## In Preflight

- **Moving part has a name nothing opens.** Fix names it `cargodoor` if that is free.
- **Slide is not straight with the car** (more than 5 degrees off). Fix sets it straight.
- **Drawer is not built as the recipe needs it:** nothing below it, no collision, or it hangs on
  a part that moves. Fix adds the box or hangs it on the chassis.
- **Drawer does not move:** no slide or hinge, or one of 0.

It does not check whether the drawer hits the car or sticks out of it. Look at the blue box.

## Test it in the game

1. Make a drawer that slides 50 cm to the rear, export, install and spawn the car in daylight.
2. Open the boot from a trainer's door menu. Then close it.

| What you see | What it means |
|---|---|
| The drawer slides out and back in | It works |
| The boot opens, the drawer stays | The game does not slide a `cargodoor`. Try the same drawer with Swing: if that moves, only sliding is the problem |
| Neither the boot nor the drawer moves | The boot itself is wrong, not the drawer |
| It slides the wrong way or too far | Note which way and how far, and report it |
| The drawer falls off or flies away | Its physics piece came loose: note when it happened |
| The game crashes when the car spawns | Remove the drawer, export again and spawn. If that works, the drawer is the cause |
