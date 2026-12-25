-- What a drawer is and how it is made: a dummy whose NAME says when it moves, the equipment below
-- it, a joint that says how it moves, and a collision shape, without which nothing moves.

local scene = upfit.scene
local L = require("lib")
local D = {}

D.MARK = "upfit.drawer"      -- on the dummy: the wizard made it, with its choices
D.FROM = "upfit.drawer.from" -- on a moved part: where it was

D.TRIGGERS = {
  { value = "cargodoor", label = "The boot (cargodoor)", what = "Moves when the boot / tailgate is opened. This is the name for drawers and trays." },
  { value = "boot", label = "As the boot itself (boot)", what = "Is the car's boot lid. Only for a vehicle without one." },
  { value = "bonnet", label = "As the bonnet (bonnet)", what = "Is the car's bonnet. Only for a vehicle without one." },
  { value = "door_dside_r", label = "As the rear left door (door_dside_r)", what = "Is the rear left door, as the sliding doors of vans are. Only for a vehicle without that door." },
  { value = "door_pside_r", label = "As the rear right door (door_pside_r)", what = "Is the rear right door, as the sliding doors of vans are. Only for a vehicle without that door." },
  { value = "door_dside_f", label = "As the front left door (door_dside_f)", what = "Is the driver's door. Only for a vehicle without one." },
  { value = "door_pside_f", label = "As the front right door (door_pside_f)", what = "Is the front passenger's door. Only for a vehicle without one." },
}
D.opens = {}
for _, x in ipairs(D.TRIGGERS) do D.opens[x.value] = x end

D.WAYS = {
  { value = "rear", label = "To the rear", axis = "Y", sign = -1 },
  { value = "front", label = "To the front", axis = "Y", sign = 1 },
  { value = "left", label = "To the left (driver side)", axis = "X", sign = -1 },
  { value = "right", label = "To the right (passenger side)", axis = "X", sign = 1 },
  { value = "up", label = "Up", axis = "Z", sign = 1 },
  { value = "down", label = "Down", axis = "Z", sign = -1 },
}
local ways = {}
for _, w in ipairs(D.WAYS) do ways[w.value] = w end

D.AXES = {
  { value = "X", label = "Left to right (tips up or down)" },
  { value = "Z", label = "Upright (swings sideways, like a door)" },
  { value = "Y", label = "Front to rear (tips to the side)" },
}

local MIDDLE = { value = "middle", label = "In the middle (turntable)" }
local OWN = { value = "own", label = "At the part's own axis point" }
local PICKED = { value = "picked", label = "At the point picked in the view" }
D.EDGES = {
  X = { { value = "rear_bottom", label = "Rear edge, bottom" }, { value = "rear_top", label = "Rear edge, top" }, { value = "front_bottom", label = "Front edge, bottom" }, { value = "front_top", label = "Front edge, top" }, MIDDLE, OWN, PICKED },
  Z = { { value = "rear_left", label = "Rear left corner" }, { value = "rear_right", label = "Rear right corner" }, { value = "front_left", label = "Front left corner" }, { value = "front_right", label = "Front right corner" }, MIDDLE, OWN, PICKED },
  Y = { { value = "left_bottom", label = "Left edge, bottom" }, { value = "left_top", label = "Left edge, top" }, { value = "right_bottom", label = "Right edge, bottom" }, { value = "right_top", label = "Right edge, top" }, MIDDLE, OWN, PICKED },
}
D.PLACES = { { value = "middle", label = "In the middle of the equipment" }, OWN, PICKED }
D.MAX_CM, D.MAX_DEG = 500, 180

function D.default()
  return { trigger = "cargodoor", hang = "chassis", motion = "slide", way = "rear", cm = 50, axis = "X", edge = "rear_bottom", turn = "auto", deg = 90, place = "middle", col = "box", straighten = false, lods = "keep" }
end

-- Parts of the car that keep their own job and never go into a drawer.
local FIXED = { chassis = 1, chassis_dummy = 1, chassis_lowlod = 1, bodyshell = 1, engine = 1, steeringwheel = 1, windscreen = 1, windscreen_r = 1, bonnet = 1, boot = 1, platelight = 1 }
local FIXED_LIKE = {
  "^door_[dp]side_[fr]$", "^window_[lr][frm]$", "^wing_[lr][fr]$", "^bumper_[fr]$", "^wheel_[lr][frm]", "^wheelmesh_", "^hub_[lr][frm]", "^seat_[dp]side_",
  "^handle_[dp]side_", "^exhaust$", "^exhaust_%d+$", "^headlight_[lr]$", "^taillight_[lr]$", "^indicator_[lr][fr]$", "^brakelight_[lrm]$", "^reversinglight_[lr]$",
}

local function fixed(name)
  if FIXED[name] then return true end
  for _, p in ipairs(FIXED_LIKE) do if name:match(p) then return true end end
  return false
end

function D.marked(id) return scene.prop(id, D.MARK) ~= nil end

-- The drawer a node is or sits in. A `cargodoor` somebody else made counts too.
function D.above(t, id)
  while id do
    local b = t.real[id]
    if b and (b.name == "cargodoor" or D.marked(id)) then return id end
    id = t.by[id].parent
  end
end

-- Selected nodes -> parts: {id, name, why (cannot be used), size}, and the drawer they are in.
function D.parts(t, sel)
  local out, drawer, seen = {}, nil, {}
  for _, s in ipairs(sel) do
    local id = L.part_of(t, s)
    local d = D.above(t, id)
    if d then
      if drawer and drawer ~= d then return {}, nil, "Two different drawers are selected. Select one." end
      drawer = d
    elseif not seen[id] then
      seen[id] = true
      local n, r = t.by[id], { id = id, name = t.by[id].name }
      out[#out + 1] = r
      local b = scene.bounds(id)
      local up = n.parent
      while up do
        for _, x in ipairs(sel) do if L.part_of(t, x) == up then r.within = true end end
        up = t.by[up].parent
      end
      if not L.exported(t, id) then
        r.why = "is not part of the exported car"
      elseif n.kind == "group" or n.kind == "layer" then
        r.why = "is a group, not a part"
      elseif not b then
        r.why = "has no geometry"
      else
        r.size = b.size
        L.each_below(t, id, function(k)
          local c = L.clean(k.name)
          if not r.why and t.real[k.id] and fixed(c) then
            r.why = (k.id == id and "is the car's own " or "holds the car's own ") .. c
          end
          if not r.why and k.id ~= id and (c == "cargodoor" or (t.real[k.id] and D.marked(k.id))) then r.why = "holds a drawer of its own" end
        end)
      end
    end
  end
  -- a part inside another selected part comes along with it
  for i = #out, 1, -1 do if out[i].within then table.remove(out, i) end end
  return out, drawer
end

-- The choices of a finished drawer, read back from the model.
function D.read(t, id)
  local o, b, mark = D.default(), t.real[id], scene.prop(id, D.MARK)
  for k, v in (mark or ""):gmatch("([%w_]+)=([^;]*)") do
    if k == "name" then o.name = v elseif k == "edge" or k == "place" then o[k] = v end
  end
  o.trigger, o.hang, o.col = b.name, "keep", "box"
  for _, k in ipairs(t.kids[id] or {}) do
    if t.by[k].level == "COL" then o.col = "keep" elseif not o.name and t.real[k] then o.name = t.by[k].name end
  end
  o.name = o.name or t.by[id].name
  local j = L.joint(b.joint)
  if j then
    local axis, sign = L.snap(id, j.axis)
    local far = math.abs(j.min) > math.abs(j.max) and j.min or j.max
    if j.type == "slide" then
      far = far * sign
      for _, w in ipairs(D.WAYS) do if w.axis == axis and w.sign * far > 0 then o.way = w.value end end
      o.cm = math.floor(math.abs(far) * 1000 + 0.5) / 10
    else
      o.motion, o.axis, o.deg, o.turn = "swing", axis, math.floor(math.abs(far) * 10 + 0.5) / 10, far * sign > 0 and "pos" or "neg"
    end
    o.moves = true
  end
  if not mark then o.edge, o.place = "keep", "keep" end
  return o
end

-- Geometry -------------------------------------------------------------------------------------

local function box_of(ids)
  local lo, hi
  for _, id in ipairs(ids) do
    local b = scene.bounds(id)
    if b then
      for _, c in ipairs({ L.gta(b.min), L.gta(b.max) }) do
        lo, hi = lo or { c[1], c[2], c[3] }, hi or { c[1], c[2], c[3] }
        for i = 1, 3 do lo[i], hi[i] = math.min(lo[i], c[i]), math.max(hi[i], c[i]) end
      end
    end
  end
  return lo, hi
end

function D.size_text(lo, hi)
  local s = {}
  for i = 1, 3 do s[i] = L.num((hi[i] - lo[i]) * 100, 0) end
  return s[2] .. " long x " .. s[1] .. " wide x " .. s[3] .. " high cm"
end

local function middle(lo, hi) return { (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2, (lo[3] + hi[3]) / 2 } end

local function edge_point(edge, lo, hi)
  local p = middle(lo, hi)
  local side = { left = { 1, lo }, right = { 1, hi }, rear = { 2, lo }, front = { 2, hi }, bottom = { 3, lo }, top = { 3, hi } }
  for w in edge:gmatch("%a+") do if side[w] then p[side[w][1]] = side[w][2][side[w][1]] end end
  return p
end

-- Turn a point about an axis through `at` (right-handed, as the game's doors do).
function D.turn(p, at, axis, deg)
  local a, b = ({ X = 2, Y = 3, Z = 1 })[axis], ({ X = 3, Y = 1, Z = 2 })[axis]
  local c, s = math.cos(math.rad(deg)), math.sin(math.rad(deg))
  local x, y, q = p[a] - at[a], p[b] - at[b], { p[1], p[2], p[3] }
  q[a], q[b] = at[a] + x * c - y * s, at[b] + x * s + y * c
  return q
end

-- Which way the middle of the box starts to go for a positive angle.
local NAMES = { { "to the left", "to the right" }, { "to the rear", "to the front" }, { "down", "up" } }
function D.turn_words(p, sign)
  local m, q = p.middle, D.turn(p.middle, p.pivot, p.o.axis, sign * 1)
  local best, d = nil, 1e-5
  for i = 1, 3 do if math.abs(q[i] - m[i]) > d then best, d = i, math.abs(q[i] - m[i]) end end
  if best then return NAMES[best][q[best] > m[best] and 2 or 1], best, q[best] - m[best] end
  local from = ({ X = "the right", Y = "the front", Z = "above" })[p.o.axis]
  return (sign > 0 and "anticlockwise" or "clockwise") .. " seen from " .. from
end

-- Plan ------------------------------------------------------------------------------------------

local function has(list, value) for _, x in ipairs(list) do if x.value == value then return true end end end

function D.taken(t, name, target)
  local b = t.bone[name]
  if b and b.id ~= target then return "used", b.id end
  if not b and scene.name_taken(name) then return "outside" end
end

-- The part's own facing as one of the four level ways, and how far off it is.
function D.facing_way(id)
  local yaw = scene.facing(id).yaw % 360
  local best, off
  for _, w in ipairs({ { "front", 0 }, { "left", 90 }, { "rear", 180 }, { "right", 270 }, { "front", 360 } }) do
    local d = math.abs(yaw - w[2])
    if not off or d < off then best, off = w[1], d end
  end
  return best, off
end

-- Everything that would happen. `parts` = new parts, `target` = existing drawer or nil.
-- p.problem = nothing can be done, with the reason.
function D.plan(t, parts, target, o, picked)
  local p = { parts = parts, target = target, o = o, steps = {} }
  local function step(what, how) p.steps[#p.steps + 1] = { what = what, how = how } end
  if not target and #parts == 0 then p.problem = "Select the equipment that should move: the drawer or tray, as parts of their own." return p end
  if not t.root then p.problem = "This model has no chassis to hang the drawer on." return p end
  local ids = {}
  if target then ids[1] = target end
  for _, r in ipairs(parts) do
    if r.why then p.problem = r.name .. " " .. r.why .. ", so it cannot be a drawer. Take it out of the selection." return p end
    ids[#ids + 1] = r.id
  end
  p.old = target and D.read(t, target)
  p.name = p.old and p.old.name or parts[1].name
  p.lo, p.hi = box_of(ids)
  if not p.lo then p.problem = "Nothing with geometry hangs on " .. t.by[target].name .. ". Select it together with the equipment." return p end
  p.middle = middle(p.lo, p.hi)

  -- 1. what opens it
  local how, other = D.taken(t, o.trigger, target)
  if not D.opens[o.trigger] and not (target and o.trigger == t.real[target].name) then
    p.problem = "Nothing in the game opens a part named " .. o.trigger .. "."
  elseif how == "outside" then
    p.problem = "A part outside the exported car is already named " .. o.trigger .. ". Rename or delete that one first."
  elseif how and o.trigger == "cargodoor" then
    p.problem, p.join = "This car already has a cargodoor, and it can have only one: two with one name become one bone in the game. Add the equipment to it, so that both move together.", other
  elseif how then
    p.problem = "This car already has a " .. o.trigger .. ": a second one would melt into it. To make equipment move with that part, attach it to the part instead."
  elseif not target and #t.bones >= 128 then
    p.problem = "The model has " .. #t.bones .. " bones. The game allows 128, so there is no room for the dummy."
  end
  if p.problem then return p end
  p.no_boot = o.trigger == "cargodoor" and not t.bone.boot

  -- 2. where it hangs
  local dummy = target and t.by[target].kind == "bone" and D.marked(target)
  local first = target or parts[1].id
  p.parent = o.hang == "keep" and t.by[first].parent or t.root
  local up = p.parent
  while up do
    local b = t.real[up]
    if b and b.joint and not p.carried then p.carried = b.name end
    up = t.by[up].parent
  end

  -- 3. how it moves
  local own = L.gta(scene.node(first).world.position)
  local slot = o.motion == "slide" and "place" or "edge"
  local at = o[slot]
  if at == "picked" and not picked then p.problem = "Pick the point in the view first." return p end
  if o.motion == "slide" then
    local w = ways[o.way]
    if o.way == "part" then
      local name, off = D.facing_way(parts[1] and parts[1].id or first)
      w, p.off = ways[name], off
    end
    if not w then p.problem = "Choose which way it slides." return p end
    if not o.cm or o.cm < 1 or o.cm > D.MAX_CM then p.problem = "Give a distance between 1 and " .. D.MAX_CM .. " cm." return p end
    p.way = w
    local m = o.cm / 100
    p.joint = { type = "slide", axis = w.axis, min = w.sign < 0 and -m or 0, max = w.sign > 0 and m or 0 }
  elseif o.motion == "swing" then
    if not D.EDGES[o.axis] then p.problem = "Choose the hinge line." return p end
    if at ~= "keep" and not has(D.EDGES[o.axis], at) then at = D.EDGES[o.axis][1].value end
    if not o.deg or o.deg < 1 or o.deg > D.MAX_DEG then p.problem = "Give an angle between 1 and " .. D.MAX_DEG .. " degrees." return p end
  else
    p.problem = "Choose Slide or Swing."
    return p
  end
  p.at = at
  if at == "own" or at == "keep" then
    p.pivot = own
  elseif at == "picked" then
    p.pivot = L.gta(picked)
  else
    p.pivot = edge_point(at, p.lo, p.hi)
  end
  -- the axis point of a part somebody else made is left alone
  if target and not dummy then p.pivot = own end
  if o.motion == "swing" then
    p.sign = o.turn == "neg" and -1 or 1
    if o.turn == "auto" then
      -- out of the car or up, not into the floor
      local _, i, d = D.turn_words(p, 1)
      if i == 2 and d > 0 or i == 3 and d < 0 then p.sign = -1 end
    end
    local a = o.deg * p.sign
    p.joint = { type = "hinge", axis = o.axis, min = a < 0 and a or 0, max = a > 0 and a or 0 }
  end
  local j = p.joint
  p.motion_text = j.type == "slide" and "slides " .. L.num(o.cm, 1) .. " cm " .. p.way.label:gsub(" %(.*", ""):lower() or "swings " .. L.num(o.deg, 1) .. "° " .. D.turn_words(p, p.sign)

  -- 4. the list
  local where = t.by[p.parent].name
  if not target then
    step("New dummy " .. o.trigger, "under " .. where .. ", axes straight with the car")
  else
    p.move = {}
    for i = 1, 3 do p.move[i] = p.pivot[i] - own[i] end
    p.moved = math.max(math.abs(p.move[1]), math.abs(p.move[2]), math.abs(p.move[3])) > 1e-5
    if t.real[target].name ~= o.trigger then step("Rename " .. t.by[target].name, "to " .. o.trigger) end
    if t.by[target].parent ~= p.parent then step("Move " .. t.by[target].name, "from " .. t.by[t.by[target].parent].name .. " to " .. where .. ", it stays in place") end
    if p.moved then step("Move the axis point of " .. o.trigger, "the equipment stays in place") end
  end
  for _, r in ipairs(parts) do step("Attach " .. r.name, "from " .. t.by[t.by[r.id].parent].name .. " to " .. o.trigger .. ", it stays in place") end
  if o.straighten and #parts > 0 then step("Axes of " .. L.plural(#parts, "part"), "centred and set straight") end
  p.drop = {}
  if o.lods == "contents" then
    local big, size = nil, -1
    for _, r in ipairs(parts) do
      local v = r.size[1] * r.size[2] * r.size[3]
      if v > size and not target then big, size = r.id, v end
    end
    for _, r in ipairs(parts) do
      if r.id ~= big then
        L.each_below(t, r.id, function(k) if k.level and k.level:match("^L[1-4]$") and t.by[k.parent].kind == "compound" then p.drop[#p.drop + 1] = k.id end end)
      end
    end
    if #p.drop > 0 then step("Delete " .. L.plural(#p.drop, "far detail level"), "of the contents; the biggest part keeps its own") end
  end
  p.cols = {}
  if target then for _, k in ipairs(t.kids[target] or {}) do if t.by[k].level == "COL" then p.cols[#p.cols + 1] = k end end end
  p.refit = o.col == "box"
  if o.col == "keep" and p.moved then
    -- a shape cannot be moved by itself, a fitted one is made again
    for _, k in ipairs(p.cols) do
      if scene.prop(k, "upfit.col_generated") then p.refit = true else p.problem = "The drawer has a collision shape made by hand, which would move with the axis point. Keep the axis point, or choose a new fitted box." return p end
    end
  end
  if p.refit then
    step("Collision box", D.size_text(p.lo, p.hi) .. (#p.cols > 0 and ", replaces the old shape" or ""))
  elseif o.col == "none" and #p.cols > 0 then
    step("Delete the collision", "it will not move without one")
  end
  local text = string.format("%s%s,%s,%s", j.type == "slide" and "slide " or "", j.axis, L.num(j.min), L.num(j.max))
  local was = target and L.joint(t.real[target].joint)
  local same = was and was.type == j.type and was.axis == j.axis and math.abs(was.min - j.min) < 5e-4 and math.abs(was.max - j.max) < 5e-4
  if same then p.same_joint = true else step("Joint", p.motion_text .. " (" .. text .. ")") end
  if #p.steps == 0 then p.problem, p.nothing = "This drawer is like that already, there is nothing to change.", true end
  return p
end

-- Doing it --------------------------------------------------------------------------------------

local function straight(id)
  local r = scene.node(id).world.rotation
  if math.abs(r[1]) + math.abs(r[2]) + math.abs(r[3]) > 1e-3 then scene.reset_axis(id) end
end

-- One action of the caller = one undo step. Returns the dummy.
function D.apply(t, p)
  local o, d = p.o, p.target
  if not d then
    d = scene.create_dummy({ name = o.trigger, parent = p.parent, position = L.model(p.pivot) })
    straight(d)
  else
    if t.real[d].name ~= o.trigger then scene.rename(d, o.trigger) end
    if t.by[d].parent ~= p.parent then scene.reparent(d, p.parent) end
    if p.moved then
      local v = L.model(p.move)
      scene.move(d, v)
      for _, k in ipairs(t.kids[d] or {}) do if t.by[k].level ~= "COL" then scene.move(k, { -v[1], -v[2], -v[3] }) end end
    end
    if not p.same_joint then straight(d) end
  end
  for _, r in ipairs(p.parts) do
    scene.set_prop(r.id, D.FROM, L.path(t, t.by[r.id].parent))
    scene.reparent(r.id, d)
    if o.straighten then
      scene.reset_axis(r.id)
      scene.center_axis(r.id)
    end
  end
  if #p.drop > 0 then scene.delete(p.drop) end
  if (p.refit or o.col == "none") and #p.cols > 0 then scene.delete(p.cols) end
  if p.refit then scene.add_collision(d, { shape = "box" }) end
  if not p.same_joint then scene.set_joint(d, p.joint) end
  if not p.target or D.marked(d) then
    local slot = o.motion == "slide" and "place" or "edge"
    -- a picked point has no name to find it by later
    local at = (p.at == "picked" or p.at == "own") and "keep" or p.at
    scene.set_prop(d, D.MARK, "name=" .. p.name:gsub("[;=]", " ") .. ";" .. slot .. "=" .. at)
  end
  scene.select({ d })
  scene.label(p.name)
  return d
end

-- Back to plain parts: every part returns to where it hung, the dummy goes.
function D.remove(t, d)
  if not D.marked(d) then return nil, t.by[d].name .. " was not made by this wizard, so it does not know how the parts were before. Take it apart by hand." end
  local n = 0
  for _, k in ipairs(t.kids[d] or {}) do
    if t.by[k].level ~= "COL" then
      local from = scene.prop(k, D.FROM)
      local to = from and scene.find(from) or t.by[d].parent
      if L.inside(t, to, d) then to = t.by[d].parent end
      scene.reparent(k, to)
      scene.set_prop(k, D.FROM, nil)
      n = n + 1
    end
  end
  scene.delete(d)
  return n
end

return D
