# Siren colour sync

Shows the colour of each siren's lens next to its carcols colour and can copy one to the other.

## The rule

**The lens texture carries the colour, so carcols follows it.** A material tint is only used for white
lens textures.

> **Not confirmed yet.** The rule comes from measuring the game's own cars:
> on 119 of 136 sirens the lens texture has the same hue as carcols, and the materials
> are neutral. That is why the tool is switched off by default.

| Lens colour | lens -> carcols (default) | carcols -> lens |
|---|---|---|
| **What the lens texture shows** (default) | carcols gets the texture's colour; a white texture gives its tint | a white texture gets a tint; a coloured one is left alone |
| **Only the material tint** | carcols gets the tint | as above, and also when the texture cannot be read |
| **Only compare** | nothing changes | nothing changes |

Good to know:

- Colours are compared by kind (red, amber, yellow, green, blue, purple), not by shade. A dark red lens
  fits a bright red light.
- carcols gets the clean colour of that kind: red `#FF0000`, amber `#FF5000`, green `#00FF00`, blue
  `#0000FF`. Yellow and purple get the texture's own colour at full brightness. A tint is copied exactly.
- The colour is the average over the lens faces of the most detailed level. A lens that is half red and
  half blue on one texture gives a mix: check it by eye.
- Left alone, with the reason in the list: a texture that is nearly black, a white lens without a tint,
  a coloured texture that also has a tint, a lens with several colours.
- With *carcols -> lens* the lens gets its own copy of the material. Other lights on it keep theirs.

**Where:** Tools > Siren colour sync, the right-click menu of a siren, or the Modify list (type
"colour"). One Undo takes a change back.

**In Preflight:** "Siren lens texture shows another colour than carcols" and "Siren lens tint differs
from its carcols colour". Fix writes the lens colour into carcols.

**Not tested in the game.** None of the game's own cars uses a coloured tint on a siren lens.
