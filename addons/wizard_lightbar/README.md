# Light-bar install wizard

Puts a light bar on the car and turns its lights into working sirens, step by step.

**Where:** Tools > Light-bar install wizard, the right-click menu of a part, or the Modify list (type
"light bar"). From the right-click menu it starts with the part you clicked.

**The five steps**

1. **Bar.** Pick one from your Asset Library, or use parts that are on the car already.
2. **Place.** The middle of the roof, or click the roof yourself. The bar stands on the car's centre
   line, with a gap you can type. Move it by centimetres, or turn it around. A green outline shows
   where it will be, a blue line shows the middle of the car. Nothing moves before Apply.
3. **Lights.** Every light gets a siren number, a direction and a colour. The numbers show on the car
   and in a list. Choose another order, move one light up or down, leave a light out, or change where
   it faces. If one part holds several lenses, split it: click the lenses, or split all of them.
4. **Collision.** A box around the bar. It is on by default: the tutorials make it by hand, and without
   it shots and objects go through the bar. A bar that has collision keeps its own.
5. **Check.** The list of everything that will change. Apply does it all in one go, and one Undo takes
   it all back.

**The rules it follows**

- Numbers run from the driver side to the passenger side. Lights at the same distance: front before
  back. This is the rule of Upfit's own Number sirens window. Only free numbers are used, within the
  project's siren limit. If there are not enough, nothing is changed.
- A light faces the side of the bar it sits on. `delta` turns it in the game: front 0, left 1.5708,
  back 3.1416, right -1.5708. The lens itself is turned to the front in the model, because the game
  turns it back.
- Each light becomes a siren the same way as with "Make this light flash": small when off, and an on,
  off, on, off pattern as a start. Neighbours alternate.
- Sirens the bar already has keep their colour, pattern and direction. Only their number can change.
- The credits of a library bar are kept with the project, as with a normal insert.

**A bar from the library**

Upfit can only read its lights once it is on the car. So the numbers do not show before the first
Apply. After it, the wizard stays open on step 3 with the numbers, and you can change the order there.
That is a second undo step.

A lens needs a material with the shader `vehicle_lightsemissive`. Other parts are left alone.

**In Preflight:** a light of a bar that is not a siren, sirens out of order, a bar that is off centre by
more than you allowed, and a bar without collision. Each has a Fix.

**Not tested in the game:** nothing this wizard makes has been driven yet. That goes for the flash size,
the directions, the collision box and the starter pattern.

**Not changed:** settings of other add-ons (ELS, DLS, ULC) that name sirens by number, and the column
order of the Siren pattern tab. Check them after numbers changed.
