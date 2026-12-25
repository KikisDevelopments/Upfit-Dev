# Siren flash size

A siren is tiny in the model while it is off, and the game makes it big when it lights. Two numbers
control that: the scale of the part in the model and `scaleFactor` in carcols.meta. They must fit
together, or the light flashes too small or as big as the car. This tool sets both from one number.

| You type | Size in the model | scaleFactor |
|---|---|---|
| 100 | 0.01 | 100 |
| 10 | 0.1 | 10 |
| 2 | 0.5 | 2 |

**Where:** Tools > Siren flash size, the right-click menu of a siren, or the Modify list (type
"scale"). It works on the selected sirens, or on all of them.

**Which number?** Guides disagree. 100 hides the siren best when it is off. The modding-forum guide
prefers 2, because a tiny siren jumps more when the car gets dented.

The panel shows both numbers for every siren, now and after. One Undo takes it back. Rotators that
do not change size, sirens without a lens and lenses whose small size was baked in are left alone,
with the reason. The corona size is a separate setting and is not changed.

**Not tested in the game.** "Scale times scaleFactor is 1" is the community's rule.

**In Preflight:** "Siren size and scaleFactor do not match". Fix changes only `scaleFactor`.
