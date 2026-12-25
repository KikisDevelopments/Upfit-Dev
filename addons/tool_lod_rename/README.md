# Fix detail level names

Copied parts often keep the names of the part they came from: the right wing's collision is called
`wing_lf [COL]`, the L1 of a light is called `taillight_l_L2`. This tool gives every entry the name
of the part it is in.

| Entry | Name |
|---|---|
| detail levels | `door_dside_f_L0` to `door_dside_f_L4` |
| collision | `door_dside_f [COL]` |
| the part's property entry | `door_dside_f` |

**Where:** Tools > Fix detail level names, the right-click menu, or the Modify list (type "lod").
It works on the selected parts, or on the whole car when nothing is selected.

The panel lists every old and new name first. A name that another entry there uses already is
refused, the others still go through. One Undo takes everything back. Only names change: on the
sample car the exported model files were byte for byte the same before and after.

ZModeler's "Options" alternatives are left out unless you tick the box, because they are not exported.
Settings for single parts in the LODs tab are stored by the L0's name, so set those again after a rename.

**In Preflight:** "Detail level is not named after its part", with a Fix for each part.
