# Walk navigation

Move through the model as in a first-person game: look around with the mouse, walk or fly with W A S D. It works like *Walk Navigation* in
Blender and has the same speeds.

> [!NOTE]
> New, and not tried by many people yet. The [last section](#not-tried-yet) says what nobody has checked.

## Start it

Put the mouse over the 3D view you want to walk in, then use the key or the menu.

| Workspace / key layout | Key | Menu |
|---|---|---|
| Upfit | `Shift` + `` ` `` | **View > Walk navigation** |
| ZModeler | `Shift` + `` ` `` | **View > Walk navigation** |
| Blender | `Shift` + `` ` `` | **View > Walk navigation**, and **View > Navigation > Walk Navigation** in the header of the views |

`` ` `` is the key left of `1`. It was free in every layout, so all three use Blender's key. Not every keyboard sends that sign there: if the
key does nothing, use the menu, or choose another key for *Walk navigation* in the key editor.

The mouse pointer disappears and a small cross marks the middle of the view. The keys and the speed are shown at the bottom.

## Keys while walking

They are the same in every key layout. None of them does its usual job until you stop.

| Key | What it does |
|---|---|
| Mouse | Look around |
| `W` `S` `A` `D`, or the arrow keys | Forward, back, left, right |
| `E` / `Q` | Straight up / down (without gravity) |
| `R` / `F` | Up / down as the view is tilted (without gravity) |
| `Shift` held | Five times as fast |
| `Alt` held (`Option` on a Mac) | A fifth of the speed |
| Mouse wheel, or `+` / `-` | Change the speed by 10 %; with `Alt` by 1 % |
| `Tab` or `G` | Gravity on / off |
| `V` | Jump (with gravity); hold it for the full height |
| `.` / `,` | Jump higher / lower |
| `Space` or the middle mouse button | Teleport to the point under the cross |
| Left click or `Enter` | Stop and **keep** the new view |
| Right click or `Esc` | Stop and go **back** to the view you had |

The letters go by their place on the keyboard. On a French keyboard they are Z Q S D.

## Speed

You start at 2.5 metres per second. The wheel changes that, and Upfit remembers it until you close it.

## Gravity

Gravity is off at the start, so you fly, also through walls. `Tab` switches it on: you fall and then stand with your eyes 1.6 m above whatever is
below you, and you walk level. Where there is no part, the ground is at the lowest point of the model.

Walls do not stop you. Everything lower than your eyes counts as a step, so walking into a car takes you up onto its bonnet or roof. To look
around inside a cab, leave gravity off. Parts that are hidden or disabled do not carry you.

## Teleport

Point the cross at a surface and press `Space`. You stop 1.6 m away from it: on the ground you stand, in front of a door you keep that distance. If
there is nothing under the cross, nothing happens. The ground counts as far as the grid reaches.

Inside a cab 1.6 m is more than the room you have, so teleporting to a seat puts you above the roof. Fly in instead.

## Front, Top and the other flat views

A view without perspective switches to perspective when you start. `Esc` brings the flat view back exactly as it was. If you keep the new view,
it stays in perspective.

Your selection and your work do not change, and walking adds no undo step.

## When it stops by itself

If you switch to another program, drop a file on the window, or a window opens in Upfit, walking ends, the view is kept, and the mouse pointer is
back.

If it does not start, the line at the bottom of the window says why, for example that a tool is still running.

## Not tried yet

- Looking around over a streamed desktop (Moonlight) or Remote Desktop
- More than one monitor, and display scaling above 100 %
- A trackpad
- Mac and Linux
- How it feels: whether the speed of the mouse is right and the movement smooth
