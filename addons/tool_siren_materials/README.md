# Siren materials to top

Moves the light materials to the top of the material list, those of your sirens first.

**Why:** see-through materials are drawn in the order of the list. When a glass material comes
before the light behind it, the glass can hide the flash. In ZModeler you drag the light material to
the top, directly under Default Material (McGinlay's lightbar video and the modding-forum guide).
This does the same in one step.

**Where:** Tools > Siren materials to top, the right-click menu of a siren, or the Modify list
(type "order").

The panel shows the old and new place of each material. All other materials keep their order.
Default Material stays first. Every part keeps the materials it had, and one Undo takes it back.

You can move only the materials used by `sirenN` parts, or every light material (the default).

**Not tested in the game.** The draw order is tutorial knowledge.

**In Preflight:** "Siren material is below a glass material", with a Fix.
