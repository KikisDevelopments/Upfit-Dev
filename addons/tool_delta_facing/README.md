# Aim sirens (delta)

Points each siren's light the right way in the game.

The game does not look at how a siren part is turned. It uses a number in carcols.meta called
`delta`. This tool writes that number from the way each siren faces in Upfit, and puts the siren's
own axes back to straight, as on the game's own police cars.

**Where:** Tools > Aim sirens, the right-click menu of a siren, or the Modify list (type "delta").
It works on the selected sirens, or on all of them when none is selected.

**How to use it**

1. Turn a siren with the facing buttons in the Modify panel, or pick a direction in the panel.
2. Look at the list: it shows the delta now, the new delta, and what happens to the bone and lens.
3. Press Aim. One Undo takes everything back.

| Faces | delta |
|---|---|
| front | 0 |
| left (driver side) | 1.5708 |
| back | 3.1416 |
| right (passenger side) | -1.5708 |

**The lens question.** The game turns the lens together with the light. A lens for the back of the
car must therefore be modelled facing the *front*. Upfit cannot see which way your lens is modelled,
so it asks:

- *Not sure*: nothing happens to that siren (this is the default).
- *Lens already faces that way*: the lens is turned to the front, about the siren's own point. It
  looks wrong in Upfit and right in the game.
- *Lens is modelled facing the front*: the lens stays as it is.

**What it never does:** it does not touch `start`, `speed` or the pattern, it leaves rotators alone,
it does not write to a siren setting that belongs to the game's own cars, and it does not aim two
parts with the same siren number. ELS lights are extras, not sirens, and delta does nothing for them.

**Not tested in the game.** The rule comes from the game's own files and two guides.
What the game does with a *turned* bone plus a delta is not known. That is why this tool always
makes the bone straight.

**In Preflight:** "Siren bone is turned, but delta aims the light", with Go to. Fix is offered for
sirens without a lens.
