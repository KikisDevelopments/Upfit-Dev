-- Drawer / tray wizard: the `cargodoor` recipe in steps.
-- The bone's NAME says what opens it, the joint says how it moves: two separate questions.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local D = require("drawer")
local M = {}

local WORDS = { "drawer", "tray", "slide", "swing", "cargodoor", "boot", "trunk", "equipment", "roll out" }
local PARTS = { kinds = { "bone", "mesh", "compound" } }

local WAYS = {}
for i, w in ipairs(D.WAYS) do WAYS[i] = { value = w.value, label = w.label } end
WAYS[#WAYS + 1] = { value = "part", label = "The way the part faces" }
local MOTIONS = { { value = "slide", label = "Slide (drawer)" }, { value = "swing", label = "Swing (tray)" } }
local TURNS = { { value = "auto", label = "Out or up" }, { value = "pos", label = "Positive angle" }, { value = "neg", label = "Negative angle" } }
local COLS = { { value = "box", label = "Fitted box (needed to move)" }, { value = "none", label = "None, I make my own" } }
local KEEP_COL = { value = "keep", label = "Keep the collision it has" }
local LODS = { { value = "keep", label = "Keep all as they are" }, { value = "contents", label = "Contents: close-up level only" } }
local HANGS = { { value = "chassis", label = "Under the chassis" }, { value = "keep", label = "Where the equipment is now" } }
local KEEP_AT = { value = "keep", label = "Where it is now" }

local function triggers()
  local out = {}
  for i, x in ipairs(D.TRIGGERS) do out[i] = { value = x.value, label = x.value } end
  return out
end
local function edges()
  local out, seen = {}, {}
  for _, a in ipairs({ "X", "Y", "Z" }) do
    for _, e in ipairs(D.EDGES[a]) do
      if e.value ~= "picked" and not seen[e.value] then out[#out + 1], seen[e.value] = e, true end
    end
  end
  return out
end
local function choice(id, label, options) return { id = id, label = label, type = "enum", options = options } end

M.commands = {
  { id = "open", title = "Drawer / tray wizard...", places = { "tools", "node", "modify" }, filter = PARTS, keywords = WORDS, help = "Make the selected equipment slide or swing out when the boot is opened, or change a finished drawer." },
  { id = "remove", title = "Remove drawer", places = { "tools", "modify" }, keywords = WORDS, help = "Turn the selected drawer back into plain parts." },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Drawer wizard: apply", places = { "node" }, filter = { name = "(command line)" }, help = "The same without the window, on the selected parts.",
    args = {
      choice("trigger", "Opens with", triggers()), choice("hang", "Hangs", HANGS), choice("motion", "Motion", MOTIONS), choice("way", "Slides", WAYS),
      { id = "cm", label = "Distance (cm)", type = "float", default = 50, min = 0, max = D.MAX_CM },
      choice("axis", "Hinge line", D.AXES), choice("edge", "Hinge place", edges()), choice("turn", "Turns", TURNS),
      { id = "deg", label = "Angle (degrees)", type = "float", default = 90, min = 0, max = D.MAX_DEG },
      choice("place", "Dummy place", { D.PLACES[1], D.PLACES[2] }), choice("col", "Collision", COLS), choice("lods", "Detail levels", LODS),
      { id = "straighten", label = "Centre and straighten the parts' axes", type = "bool" },
      { id = "join", label = "Add to the cargodoor the car has", type = "bool" },
    },
  },
}

M.panels = { { id = "main", title = "Drawer / tray wizard", kind = "dock" } }

M.checks = {
  {
    id = "name", title = "Moving part has a name nothing opens", category = "joints", severity = "warning", fix = true,
    explanation = "The name of a moving part tells the game when to move it. Nothing in the game opens a part with this name.",
    hint = "Fix names a drawer of the wizard cargodoor (opens with the boot) when that name is free.",
  },
  {
    id = "axis", title = "Slide is not straight with the car", category = "joints", severity = "warning", fix = true,
    explanation = "The slide points more than 5 degrees away from the car's own directions. The export writes it along the nearest one, so it moves another way than shown.",
    hint = "Fix sets the axes straight, along the direction the export uses. The equipment stays in place.",
  },
  {
    id = "structure", title = "Drawer is not built as the recipe needs it", category = "joints", severity = "warning", fix = true,
    explanation = "A drawer needs a dummy with equipment and a collision shape below it, and must not hang on something that moves itself. Without collision the game does not move it.",
    hint = "Fix adds a fitted collision box, or hangs the drawer on the chassis.",
  },
  {
    id = "travel", title = "Drawer does not move", category = "joints", severity = "warning", fix = false,
    explanation = "This part is a drawer or cargodoor, but it has no slide and no hinge, or one with no travel.",
    hint = "Select it and open the Drawer / tray wizard to give it a distance or an angle.",
  },
}

-- The window's memory ---------------------------------------------------------------------------

local LAST = 5
local W = { page = 1 }

local function options(state)
  local o = D.default()
  for k in pairs(o) do if state[k] ~= nil then o[k] = state[k] end end
  return o
end

local function fill(o)
  for k, v in pairs(o) do if k ~= "name" and k ~= "moves" then ui.set(k, v, "main") end end
end

-- Keep the parts chosen in step 1; clicking elsewhere later does not change them.
local function freeze(t, sel, target)
  local parts, drawer, problem = D.parts(t, sel)
  W.problem = problem
  W.ids, W.names, W.target = {}, {}, target or drawer
  for i, r in ipairs(parts) do W.ids[i] = r.id end
  for _, id in ipairs({ W.target, table.unpack(W.ids) }) do W.names[id] = t.by[id].name end
  local o = W.target and D.read(t, W.target) or D.default()
  if W.target and #W.ids > 0 then o.col = "box" end
  fill(o)
end

local function restart()
  W = { page = 1 }
  local t = L.tree()
  freeze(t, scene.selection())
  if W.target then W.page = 3 end
end

-- The parts of the window: in step 1 what is selected now, later what was chosen.
local function current(t)
  if W.page > 1 then
    for id, name in pairs(W.names) do
      if not t.by[id] or t.by[id].name ~= name then W = { page = 1 } break end
    end
  end
  if W.page == 1 then return D.parts(t, scene.selection()) end
  return D.parts(t, W.ids), W.target
end

local function look(state)
  local t = L.tree()
  local parts, target, problem = current(t)
  if problem then return t, { problem = problem, parts = {}, steps = {}, o = options(state) } end
  local o = options(state)
  if W.page == 1 and target then o = D.read(t, target) end
  return t, D.plan(t, parts, target, o, W.picked)
end

-- Commands ---------------------------------------------------------------------------------------

local function apply(t, p)
  local new = not p.target
  D.apply(t, p)
  ui.notify(p.name .. (new and " is a drawer now: it " or " was changed: it ") .. p.motion_text .. ". One Undo takes it back. Not tested in the game yet, see the README for the test.")
  if p.no_boot then ui.notify("This model has no boot part, so nothing opens " .. p.o.trigger .. ".", "warning") end
end

local function remove(t, d)
  local name = D.read(t, d).name
  local n, why = D.remove(t, d)
  if not n then return ui.notify(why, "error") end
  scene.label("Remove " .. name)
  ui.notify("Drawer removed. " .. L.plural(n, "part") .. " back in place.")
  return true
end

function M.command(id, args, node)
  if id == "open" then
    if node then
      local mine = false
      for _, x in ipairs(scene.selection()) do mine = mine or x == node end
      if not mine then scene.select({ node }) end
    end
    restart()
    return ui.open("main")
  end
  local t = L.tree()
  local parts, target, problem = D.parts(t, scene.selection())
  if id == "remove" then
    if not target then return ui.notify(problem or "Select the drawer first, or a part in it.", "error") end
    remove(t, target)
    return ui.close("main")
  end
  if args.join and not target and t.bone.cargodoor then
    target = t.bone.cargodoor.id
    local o = D.read(t, target)
    for k, v in pairs(o) do args[k] = v end
    args.col = "box"
  end
  if problem then return ui.notify(problem, "error") end
  local p = D.plan(t, parts, target, args)
  for _, s in ipairs(p.steps) do upfit.log(s.what .. ": " .. s.how) end
  if p.problem then ui.notify("Nothing was changed. " .. p.problem, "error") else apply(t, p) end
end

-- Window -----------------------------------------------------------------------------------------

local TITLES = { "What moves?", "What opens it?", "How does it move?", "Details", "Check and apply" }

local function dim(text) return { type = "label", style = "dim", text = text } end
local function drop(id, label, value, opts, help) return { type = "dropdown", id = id, label = label, value = value, options = opts, help = help } end
local function with(list, ...)
  local out = { ... }
  for i, x in ipairs(list) do table.insert(out, i, x) end
  return out
end

local pages = {}

pages[1] = function(t, p, w)
  local rows = {}
  if p.target then rows[1] = { id = "d" .. p.target, label = t.by[p.target].name, detail = "is a drawer already: it will be changed", node = p.target } end
  for _, r in ipairs(p.parts) do
    rows[#rows + 1] = { id = "p" .. r.id, label = r.name, detail = r.why or string.format("%s x %s x %s cm, with everything below it", L.num(r.size[3] * 100, 0), L.num(r.size[1] * 100, 0), L.num(r.size[2] * 100, 0)), node = r.id, severity = r.why and "warning" or nil }
  end
  w[#w + 1] = { type = "list", id = "parts", label = "Selected (length x width x height)", items = rows, empty = "Nothing is selected." }
  w[#w + 1] = dim("Select the drawer or tray in the view or the tree. It has to be a part of its own: if it is still one piece with the car, detach it first (Modify > Detach).")
end

pages[2] = function(t, p, w)
  local opts = {}
  for i, x in ipairs(D.TRIGGERS) do opts[i] = { value = x.value, label = x.label .. (D.taken(t, x.value, p.target) and " - in use" or "") } end
  w[#w + 1] = drop("trigger", "Opens with", p.o.trigger, opts)
  if p.join then w[#w + 1] = { type = "button", id = "join", text = "Add it to that cargodoor", primary = true } end
  local x = D.opens[p.o.trigger]
  if x then w[#w + 1] = dim(x.what) end
  if p.no_boot then w[#w + 1] = { type = "notice", severity = "warning", text = "This model has no boot part, so nothing would open it." } end
end

pages[3] = function(t, p, w)
  local o = p.o
  if o.motion == "slide" then
    w[#w + 1] = { type = "row", children = { drop("motion", "Motion", o.motion, MOTIONS), drop("way", "Slides", o.way, WAYS), { type = "number", id = "cm", label = "Distance", value = o.cm, min = 0, max = D.MAX_CM, step = 1, unit = "cm" } } }
    if o.way == "part" and p.way then w[#w + 1] = dim("The part faces: " .. p.way.label:lower() .. (p.off > 5 and string.format(". It is %.0f° off, but the game slides straight with the car.", p.off) or ".")) end
    w[#w + 1] = dim("Grey box: closed. Blue box: open. The usual way to find the distance: how far the drawer comes out without floating free.")
  else
    local turns = { { value = "auto", label = "Out or up" } }
    if p.pivot then
      if o.turn == "auto" and p.sign then turns[1] = { value = "auto", label = "Out or up: " .. D.turn_words(p, p.sign) } end
      turns[2] = { value = "pos", label = (D.turn_words(p, 1):gsub("^%l", string.upper)) }
      turns[3] = { value = "neg", label = (D.turn_words(p, -1):gsub("^%l", string.upper)) }
    else
      turns = TURNS
    end
    local list = D.EDGES[o.axis] or D.EDGES.X
    if p.target then list = with(list, KEEP_AT) end
    w[#w + 1] = { type = "row", children = { drop("motion", "Motion", o.motion, MOTIONS), drop("axis", "Hinge line", o.axis, D.AXES), { type = "number", id = "deg", label = "Angle", value = o.deg, min = 0, max = D.MAX_DEG, step = 1, unit = "°" } } }
    w[#w + 1] = { type = "row", children = { drop("edge", "Hinge place", p.at or o.edge, list), drop("turn", "It moves", o.turn, turns), { type = "button", id = "pick", text = W.picking and "Click in the view..." or "Pick the hinge point", enabled = not W.picking } } }
    w[#w + 1] = dim("Yellow: the hinge line. Grey box: closed. Blue box: open.")
  end
end

pages[4] = function(t, p, w)
  local o = p.o
  w[#w + 1] = { type = "row", children = { drop("hang", "Dummy hangs", o.hang, HANGS), drop("col", "Collision", o.col, p.target and with(COLS, KEEP_COL) or COLS) } }
  if p.carried then w[#w + 1] = { type = "notice", severity = "warning", text = "It would hang on " .. p.carried .. ", which moves itself, and be carried along. Under the chassis is right for a drawer." } end
  if o.col == "none" then w[#w + 1] = { type = "notice", severity = "warning", text = "Without collision the game does not move it." } end
  if o.motion == "slide" then
    w[#w + 1] = { type = "row", children = { drop("place", "Dummy sits", o.place, p.target and with(D.PLACES, KEEP_AT) or D.PLACES, "Only where the axis point is. It does not change how a slide moves."), { type = "button", id = "pick", text = W.picking and "Click in the view..." or "Pick a point", enabled = not W.picking } } }
  end
  if #p.parts > 0 then
    if #p.parts > 1 or p.target then w[#w + 1] = drop("lods", "Detail levels", o.lods, LODS) end
    w[#w + 1] = { type = "checkbox", id = "straighten", label = "Also centre and straighten the parts' own axes", value = o.straighten }
  end
  w[#w + 1] = dim("Detail levels move along with their part. What is seen from outside needs L1 and L2 like the rest of the car, or it pops in and out; things inside a drawer only need L0.")
end

pages[5] = function(t, p, w)
  local rows = {}
  for i, s in ipairs(p.steps) do rows[i] = { id = i, label = s.what, detail = s.how } end
  w[#w + 1] = { type = "list", id = "steps", label = "What will change (one Undo takes all of it back)", items = rows, empty = "Nothing." }
  w[#w + 1] = dim("A sliding cargodoor has not been tested in the game yet. The README says how to test it.")
end

-- May the user go on from this page?
local function ready(p)
  if W.page == 1 then return #p.steps > 0 or p.target ~= nil or p.join ~= nil end
  -- a finished drawer that is right already can still be looked through
  return not p.problem or p.nothing == true
end

function M.panel(panel, state)
  local t, p = look(state)
  local name = p.name and " - " .. p.name or ""
  local row = { type = "row", children = {} }
  local function button(id, text, enabled, primary) row.children[#row.children + 1] = { type = "button", id = id, text = text, enabled = enabled, primary = primary } end
  button("back", "Back", W.page > 1)
  if W.page < LAST then button("next", "Next", ready(p), true) else button("apply", p.target and "Change the drawer" or "Make the drawer", not p.problem, true) end
  button("cancel", "Cancel", true)
  if p.target and D.marked(p.target) then button("remove", "Remove drawer", true) end
  local w = { { type = "label", style = "strong", text = "Step " .. W.page .. " of " .. LAST .. ": " .. TITLES[W.page] .. name }, row }
  if p.problem and not (W.page == 1 and p.join) and not (p.nothing and W.page < LAST) then w[#w + 1] = { type = "notice", severity = p.nothing and "info" or "warning", text = p.problem } end
  pages[W.page](t, p, w)
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind == "opened" then return restart() end
  if ev.kind == "closed" then W = { page = 1 } return end
  if ev.kind == "pick_cancelled" then W.picking = false return end
  if ev.kind == "picked" then
    W.picking = false
    if ev.point then
      W.picked = ev.point
      ui.set(state.motion == "swing" and "edge" or "place", "picked")
    end
    return
  end
  if ev.kind ~= "clicked" then return end
  if ev.id == "pick" then
    W.picking = true
  elseif ev.id == "back" then
    W.picking, W.page = false, math.max(1, W.page - 1)
  elseif ev.id == "next" then
    W.picking = false
    if W.page == 1 then freeze(L.tree(), scene.selection()) end
    W.page = math.min(LAST, W.page + 1)
  elseif ev.id == "join" then
    local t = L.tree()
    if t.bone.cargodoor then
      freeze(t, W.ids, t.bone.cargodoor.id)
      W.page = 3
    end
  elseif ev.id == "apply" then
    local t, p = look(state)
    if p.problem then return ui.notify("Nothing was changed. " .. p.problem, "error") end
    apply(t, p)
    ui.close()
  elseif ev.id == "remove" then
    if W.target or W.page == 1 then
      local t = L.tree()
      local _, target = current(t)
      if target and remove(t, target) then ui.close() end
    end
  elseif ev.id == "cancel" then
    ui.close()
  end
end

-- Closed and open position, before anything is changed -----------------------------------------------

local CLOSED, OPEN, HINGE = "#B8C0CC", "#4C8DFF", "#FFC24C"
local SIDES = { { 1, 2 }, { 3, 4 }, { 5, 6 }, { 7, 8 }, { 1, 3 }, { 2, 4 }, { 5, 7 }, { 6, 8 }, { 1, 5 }, { 2, 6 }, { 3, 7 }, { 4, 8 } }

function M.viewport(panel, state)
  local t, p = look(state)
  local out = { overlays = {}, display = {} }
  local o = out.overlays
  if W.picking then out.pick = { id = "point", kind = "point", prompt = "Click the point the hinge or dummy sits at" } end
  if not p.lo then
    for _, r in ipairs(p.parts) do if not r.why and #o < 400 then o[#o + 1] = { type = "ring", at = { node = r.id } } end end
    return out
  end
  local function line(a, b, color) o[#o + 1] = { type = "line", from = { point = L.model(a) }, to = { point = L.model(b) }, color = color } end
  local function label(at, text, color) o[#o + 1] = { type = "label", at = { point = L.model(at) }, text = text, color = color } end
  local corners = {}
  for i = 0, 7 do corners[i + 1] = { (i & 1 == 0 and p.lo or p.hi)[1], (i & 2 == 0 and p.lo or p.hi)[2], (i & 4 == 0 and p.lo or p.hi)[3] } end
  local function box(move, color)
    local c = {}
    for i = 1, 8 do c[i] = move(corners[i]) end
    for _, s in ipairs(SIDES) do line(c[s[1]], c[s[2]], color) end
  end
  box(function(c) return c end, CLOSED)
  -- see through the rest of the car, else a drawer in the boot is hidden
  for _, n in ipairs(t.order) do
    if n.triangles and n.level ~= "COL" then
      local mine = p.target and L.inside(t, n.id, p.target)
      for _, r in ipairs(p.parts) do mine = mine or L.inside(t, n.id, r.id) end
      if not mine and #out.display < 4900 then out.display[#out.display + 1] = { node = n.id, ghost = true } end
    end
  end
  if W.page < 3 or not p.joint then
    label({ p.middle[1], p.middle[2], p.hi[3] }, p.name, CLOSED)
    return out
  end
  local j = p.joint
  local far = math.abs(j.min) > math.abs(j.max) and j.min or j.max
  if j.type == "slide" then
    local i = ({ X = 1, Y = 2, Z = 3 })[j.axis]
    local function move(c, k) local q = { c[1], c[2], c[3] } q[i] = q[i] + far * (k or 1) return q end
    box(move, OPEN)
    local tip = move(p.middle)
    line(p.middle, tip, HINGE)
    for _, side in ipairs({ -1, 1 }) do
      local q = move(p.middle, 0.85)
      local across = i == 1 and 2 or 1
      q[across] = q[across] + side * math.abs(far) * 0.08
      line(tip, q, HINGE)
    end
    -- the two labels sit at the two ends of the way, so that they stay apart
    local half = (p.hi[i] - p.lo[i]) / 2 * (far < 0 and -1 or 1)
    local a, b = move(p.middle, 0), move(p.middle)
    a[i], b[i] = a[i] - half, b[i] + half
    label(a, "closed", CLOSED)
    label(b, "open: " .. L.num(p.o.cm, 1) .. " cm", OPEN)
  else
    local i = ({ X = 1, Y = 2, Z = 3 })[j.axis]
    local function move(c, k) return D.turn(c, p.pivot, j.axis, far * (k or 1)) end
    box(move, OPEN)
    local a, b = { p.pivot[1], p.pivot[2], p.pivot[3] }, { p.pivot[1], p.pivot[2], p.pivot[3] }
    a[i], b[i] = p.lo[i] - 0.05, p.hi[i] + 0.05
    line(a, b, HINGE)
    -- the arc of the corner furthest from the hinge
    local best, d = nil, -1
    for _, c in ipairs(corners) do
      local r = 0
      for k = 1, 3 do if k ~= i then r = r + (c[k] - p.pivot[k]) ^ 2 end end
      if r > d + 1e-9 then best, d = c, r end
    end
    for k = 0, 23 do line(move(best, k / 24), move(best, (k + 1) / 24), HINGE) end
    label(move(p.middle), "open: " .. L.num(p.o.deg, 1) .. "°", OPEN)
    -- below the box, so that it does not cover the other label
    label({ p.middle[1], p.middle[2], p.lo[3] - 0.06 }, "closed", CLOSED)
  end
  return out
end

-- Preflight ----------------------------------------------------------------------------------------

-- Names that move in the game's own vehicles; not judged here.
local GAME = { carriage = 1, door_hatch_l = 1, door_hatch_r = 1, f_wing_l = 1, f_wing_r = 1, flaps = 1, light_cover = 1, roof = 1, scoop = 1, tow_arm = 1, forks = 1, frame_2 = 1 }
local function game_moves(name) return D.opens[name] or GAME[name] or name:match("^turret_") or name:match("^gear_") end

function M.findings()
  local t, out = L.tree(), {}
  local function add(check, id, message, fix) if #out < 500 then out[#out + 1] = { check = check, message = message, nodes = { id }, fix = fix } end end
  for _, b in ipairs(t.bones) do
    local id = b.id
    local n = id and t.by[id]
    if n and id ~= t.root then
      local mark, j = D.marked(id), L.joint(b.joint)
      if mark or b.name == "cargodoor" or (j and j.type == "slide") then
        local name = t.by[id].name
        if not game_moves(b.name) then
          local free = mark and not t.bone.cargodoor and not scene.name_taken("cargodoor")
          add("name", id, name .. " moves, but nothing in the game opens a part with that name.", free and { label = "Rename " .. name .. " to cargodoor", action = "name", args = { node = id } } or nil)
        end
        if not j then
          add("travel", id, name .. " has no slide and no hinge, so it stays where it is.")
        elseif math.abs(j.max - j.min) < 1e-4 then
          add("travel", id, name .. (j.type == "slide" and " slides 0 cm" or " turns 0 degrees") .. ", so it stays where it is.")
        end
        if j and j.type == "slide" then
          local _, _, off = L.snap(id, j.axis)
          if off > 5 then add("axis", id, string.format("%s slides %.0f degrees off the car's directions.", name, off), { label = "Set the axes of " .. name .. " straight", action = "axis", args = { node = id } }) end
        end
        local geometry, own, col = false, n.triangles ~= nil, false
        L.each_below(t, id, function(k) if k.triangles and k.level ~= "COL" then geometry = true end end)
        for _, k in ipairs(t.kids[id] or {}) do
          col = col or t.by[k].level == "COL"
          own = own or (n.kind == "compound" and t.by[k].level ~= nil and t.by[k].level ~= "COL")
        end
        if not geometry then
          add("structure", id, name .. " has no equipment below it, so nothing is seen moving.")
        elseif j and not col and not own then
          -- a part with geometry of its own is Upfit's own check "Moving part without collision"
          add("structure", id, name .. " has no collision, so the game does not move it.", { label = "Add a fitted collision box to " .. name, action = "collision", args = { node = id } })
        end
        if mark or b.name == "cargodoor" then
          local up = n.parent
          while up and up ~= t.root do
            local a = t.real[up]
            if a and a.joint then
              add("structure", id, name .. " hangs on " .. a.name .. ", which moves itself, so it is carried along.", { label = "Hang " .. name .. " on the chassis", action = "hang", args = { node = id } })
              break
            end
            up = t.by[up].parent
          end
        end
      end
    end
  end
  return out
end

function M.fix(action, args)
  local id, t = args.node, L.tree()
  local name = t.by[id].name
  if action == "name" then
    scene.rename(id, "cargodoor")
    scene.label("Rename " .. name .. " to cargodoor")
  elseif action == "collision" then
    scene.add_collision(id, { shape = "box" })
    scene.label("Collision box for " .. name)
  elseif action == "hang" then
    scene.reparent(id, t.root)
    scene.label("Hang " .. name .. " on the chassis")
  elseif action == "axis" then
    local j = L.joint(t.real[id].joint)
    local axis, sign = L.snap(id, j.axis)
    scene.reset_axis(id)
    scene.set_joint(id, { type = "slide", axis = axis, min = sign < 0 and -j.max or j.min, max = sign < 0 and -j.min or j.max })
    scene.label("Set the axes of " .. name .. " straight")
  end
end

return M
