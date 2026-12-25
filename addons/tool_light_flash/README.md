# Make this light flash

Turns a light part into a working siren in one step.

**Where:** select one or more lenses, then Tools > Make this light flash, the right-click menu of
the part, or the Modify list (type "flash").

**What it does for each part**

1. Copies the light, so the original keeps working (or uses the part itself, your choice).
2. Keeps only the faces on a light material. Glass and plastic in the copy are removed.
3. Clears the light ID, so the siren does not also switch on with the indicator or brake light.
4. Gives it the next free name, `siren1`, `siren2` and so on, within the project's siren limit.
5. Puts its axis point in the middle of the lens and makes its axes straight.
6. Turns a lens for the back or a side to the front. The game turns it back by `delta`.
7. Shrinks it to 1/100 and sets `scaleFactor` 100, so it is hidden when off. 1/10 and 1/2 are there too.
8. Writes its row in the siren setting: colour, `delta`, and a starter pattern (on, off, on, off).
   Every second siren gets the opposite pattern.

The siren stays below the same part as the light, so it moves with the boot or door it sits on. All
detail levels are kept. One Undo takes it all back.

**It refuses** parts without a light material (`vehicle_lightsemissive`), collision, parts that are
sirens already, and parts that are not exported. It also stops when all siren numbers are used.

**After it:** change the pattern in the Siren pattern tab.

**Not tested in the game.** The steps come from tutorials and from the game's
own files.

**In Preflight:** "Siren never lights", with a Fix that writes the starter pattern.
