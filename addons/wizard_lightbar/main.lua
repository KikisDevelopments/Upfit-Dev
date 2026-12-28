-- Light-bar install wizard: pick a bar (from the library or on the car), place it, number and aim its
-- lights, give it collision, apply everything as one undo step. The rules are in bar.lua.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local F = require("flash")
local B = require("bar")
local M = {}

local PLACES = {
  { value = "roof", label = "Centre of the roof" },
  { value = "pick", label = "Where I click" },
  { value = "stay", label = "Leave it where it is" },
}
local KEEP = {
  { value = "part", label = "The light itself becomes the siren" },
  { value = "copy", label = "Keep the light, a copy of it flashes" },
}
local STEPS = { "Bar", "Place", "Lights", "Collision", "Check" }
local TITLES = { "Which light bar?", "Where does it go?", "Its lights", "Collision", "Everything that will change" }
local SPLIT = { { value = "none", label = "One siren per light part" }, { value = "auto", label = "One siren per separate lens" } }

M.commands = {
  {
    id = "open", title = "Light-bar install wizard...", places = { "tools", "node", "modify" },
    help = "Put a light bar on the car and turn its lights into sirens, step by step.",
    filter = { kinds = { "bone", "mesh", "compound" } },
    keywords = { "light bar", "lightbar", "siren", "roof", "beacon", "library", "install", "police", "emergency", "wizard" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Light-bar install wizard: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window: a library part (asset), else the selected bar.",
    args = {
      { id = "asset", label = "Library part (id or name)", type = "text" },
      { id = "place", label = "Place", type = "enum", options = PLACES },
      { id = "x", label = "Clicked point, x", type = "float", default = 0 },
      { id = "y", label = "Clicked point, y", type = "float", default = 0 },
      { id = "z", label = "Clicked point, z", type = "float", default = 0 },
      { id = "line", label = "On the centre line", type = "bool", default = true },
      { id = "gap", label = "Gap to the roof (cm)", type = "float", default = 0.1 },
      { id = "side", label = "To the driver side (cm)", type = "float", default = 0 },
      { id = "front", label = "To the front (cm)", type = "float", default = 0 },
      { id = "up", label = "Up (cm)", type = "float", default = 0 },
      { id = "flip", label = "Turn it around", type = "bool" },
      { id = "tol", label = "Off-centre note from (cm)", type = "float", default = 1, min = 0 },
      { id = "order", label = "Numbers", type = "enum", options = B.ORDERS },
      { id = "split", label = "Lenses", type = "enum", options = SPLIT },
      { id = "keep", label = "Light", type = "enum", options = KEEP },
      { id = "left", label = "Driver side colour", type = "color", default = "#FF0000" },
      { id = "right", label = "Passenger side colour", type = "color", default = "#0000FF" },
      { id = "size", label = "Size when off", type = "enum", options = F.SIZES },
      { id = "renumber", label = "Also number the bar's own sirens", type = "bool", default = true },
      { id = "lights", label = "Make sirens", type = "bool", default = true },
      { id = "collision", label = "Collision box", type = "bool", default = true },
    },
  },
}

M.panels = { { id = "main", title = "Light-bar install wizard", kind = "dock" } }

M.checks = {
  {
    id = "not_siren", title = "Light of a light bar is not a siren", category = "sirens", severity = "warning", fix = true,
    explanation = "This part of a light bar has a light material but is not a siren, so it never flashes.",
    hint = "Fix turns it into a siren with the next free number. If it should stay a plain light, use the wizard and leave it out there.",
  },
  {
    id = "order", title = "Sirens of a light bar are out of order", category = "sirens", severity = "info", fix = true,
    explanation = "The siren numbers of the bar do not follow the order chosen for it. The pattern then runs across the bar in a mixed-up way.",
    hint = "Fix numbers them again. Colour, pattern and direction stay on the same lens.",
  },
  {
    id = "off_center", title = "Light bar is not in the middle", category = "rig", severity = "info", fix = true,
    explanation = "The middle of the bar is further from the car's centre line than the distance set in the wizard.",
    hint = "Fix moves the bar sideways onto the centre line. If the bar belongs off centre, allow a larger distance in the wizard.",
  },
  {
    id = "no_collision", title = "Light bar has no collision", category = "collision", severity = "info", fix = true,
    explanation = "Without a collision shape, shots and objects go through the bar.",
    hint = "Fix adds a box fitted to the bar.",
  },
}

-- What the user chose --------------------------------------------------------------------------

local W, START

local function fresh()
  B.forget()
  return {
    step = 1, splits = {}, aim = {}, out = {},
    v = { source = "library", filter = "", all = false, place = "roof", line = true, gap = 0.1, side = 0, front = 0, up = 0, flip = false,
      tol = 1, order = "driver", keep = "part", left = "#FF0000", right = "#0000FF", size = "100", split = "none", renumber = true, lights = true, collision = true },
  }
end
W = fresh()

local function options(w)
  local o = {}
  for k, v in pairs(w.v) do o[k] = v end
  o.pick, o.aim, o.out, o.custom = w.pick, w.aim, w.out, w.custom
  if w.custom then o.order = "custom" end
  if o.source == "scene" and not w.placed then o.place = "stay" end
  return o
end

local function assets(w)
  local ok, r = pcall(upfit.library.list, { text = w.v.filter, limit = 1000 })
  if not ok then return nil, "The Asset Library cannot be read: " .. tostring(r):gsub("^runtime error: ", ""):gsub("\n.*", "") end
  local out, hidden = {}, 0
  for _, a in ipairs(r.items) do
    if a.section ~= "base" then
      if w.v.all or a.category:lower():find("light", 1, true) or a.name:lower():find("light ?bar") then out[#out + 1] = a else hidden = hidden + 1 end
    end
  end
  return out, nil, hidden
end

local function asset(key)
  local ok, r = pcall(upfit.library.list, { limit = 1000 })
  if not ok then return nil end
  for _, a in ipairs(r.items) do if a.id == key or a.name == key then return a end end
end

local function bar_problem(t, id)
  local n = t.by[id]
  if not t.out[id] then return n.name .. " is not part of the exported car." end
  if n.level == "COL" then return n.name .. " is collision, not a light bar." end
  local c = scene.find("chassis")
  if c and L.inside(t, c, id) then return n.name .. " holds the whole car. Pick the bar itself." end
  if L.siren_number(n.name) then return n.name .. " is one siren. Pick the bar that holds it." end
end

-- Everything the panel and the 3D view show. Only reads.
local function look(w)
  local t, o = L.tree(), options(w)
  local c = { t = t, o = o, lib = w.v.source == "library" }
  if c.lib then
    c.asset = w.asset and asset(w.asset)
    c.name = c.asset and c.asset.name
    local used, limit, free = B.numbers(t)
    c.free, c.limit = free, limit
    if not c.asset then
      c.stop = "Pick a light bar first."
    elseif #c.asset.sirens > free and o.lights then
      c.stop = string.format("%s has %d sirens, only %d of the %d siren numbers are free. Nothing can be made. Free some numbers, or set the project's siren limit to 32.", c.name, #c.asset.sirens, free, limit)
    elseif #c.asset.sirens > free then
      c.stop = string.format("%s has %d sirens, only %d of the %d siren numbers are free.", c.name, #c.asset.sirens, free, limit)
    elseif free == 0 and o.lights then
      c.stop = "All " .. limit .. " siren numbers of this project are used, 0 are free. Free some numbers, or switch the sirens off in step 3."
    elseif L.setting() and L.vanilla_id(L.setting()) and o.lights then
      c.stop = "The siren setting uses id " .. L.setting().id .. ", which belongs to the game's own cars. Give it a free id first (Preflight has a Fix for it)."
    end
    c.to, c.to_why = B.target(t, nil, o)
    if c.asset and c.asset.size then c.size = c.asset.size end
  else
    -- after "Apply" on a library bar the new bar is the selection
    local new = w.adopt and scene.selection()[1]
    if new and scene.prop(new, B.MARK) then w.bar, w.bar_name, w.adopt = new, t.by[new].name, nil end
    if w.bar and (not t.by[w.bar] or t.by[w.bar].name ~= w.bar_name) then w.bar = nil end
    c.bar = w.bar and L.part_of(t, w.bar)
    if not c.bar then
      c.stop = "Pick the bar first."
      return c
    end
    c.name = t.by[c.bar].name
    c.stop = bar_problem(t, c.bar)
    c.box = scene.bounds(c.bar)
    if not c.stop and not c.box then c.stop = c.name .. " has no geometry." end
    if c.stop then return c end
    c.size = c.box.size
    c.units = B.units(t, c.bar, w.splits)
    if o.flip then B.turn(c.units, c.box.center) end
    c.plan = B.plan(t, c.bar, c.units, o)
    c.free, c.limit = c.plan.free, c.plan.limit
    c.stop = o.lights and c.plan.problem or nil
    c.to, c.to_why = B.target(t, c.bar, o)
    c.col = B.has_collision(t, c.bar)
  end
  c.stop = c.stop or not c.to and c.to_why or nil
  return c
end

local function cm(x) return L.num(math.floor(x * 1000 + 0.5) / 10) .. " cm" end
local function size_text(s) return s and string.format("%.2f x %.2f x %.2f m", s[1], s[3], s[2]) or "size unknown" end

local function label_of(list, value)
  for _, x in ipairs(list) do if x.value == value then return x.label end end
  return "my own"
end

local function row_text(u)
  if not u.n then return "stays a plain light" end
  if u.siren then
    return "faces " .. L.direction(u.yaw):lower() .. ", " .. (u.n == u.siren and "keeps its number" or "was siren" .. u.siren) .. " and its colour" .. (u.dark and ", gets a starter pattern" or " and pattern")
  end
  return "faces " .. L.direction(u.yaw):lower() .. ", delta " .. L.num(math.rad(u.yaw)) .. ", " .. u.colour
end

-- Every change as one line of text
local function changes(c)
  local o, out = c.o, {}
  local function add(s) out[#out + 1] = s end
  if c.lib then add("Put in " .. (c.name or "?") .. " from the library, below " .. ((c.asset.attach_bone or "") ~= "" and c.asset.attach_bone ~= "roof" and c.asset.attach_bone or "chassis") .. ". Its credits are kept.") end
  if c.to and not c.to.stay then
    add(string.format("Place it on %s: middle %s from the centre line, underside %s above the surface.", c.to.on or "the roof", cm(math.abs(c.to.x - B.center_line())), cm(c.to.y - c.to.surface)))
  end
  if o.flip then add("Turn it around by 180 degrees.") end
  if o.lights then
    if c.lib then
      add("Turn its lights into sirens: " .. label_of(B.ORDERS, o.order):lower() .. ".")
      add("Free siren numbers: " .. c.free .. " of " .. c.limit .. ". If the bar has more lights than that, nothing is changed.")
    else
      for _, u in ipairs(c.plan.rows) do
        if u.n and (not u.siren or u.n ~= u.siren or u.dark) then add("siren" .. u.n .. ": " .. u.name .. ", " .. row_text(u)) end
      end
      if c.plan.setting_new and c.plan.count > 0 then add("Make a siren setting for the project, every other siren dark.") end
    end
  end
  if o.collision and not c.col then add("Add a collision box fitted to the bar.") end
  return out
end

-- Doing it --------------------------------------------------------------------------------------

-- The bar became a compound part with another id: the choices for its own lenses move along.
local function rekey(splits, o, from, to)
  local function key(k) return (tostring(k):gsub("^" .. from .. "%f[/\0]", tostring(to))) end
  local s, aim, out, custom = {}, {}, {}, o.custom and {}
  for k, v in pairs(splits) do s[k == from and to or k] = v end
  for k, v in pairs(o.aim) do aim[key(k)] = v end
  for k, v in pairs(o.out) do out[key(k)] = v end
  for i, k in ipairs(o.custom or {}) do custom[i] = key(k) end
  o.aim, o.out, o.custom = aim, out, custom
  return s
end

-- One action = one undo step. Library lights are only known once the bar is in.
local function apply(w)
  local c = look(w)
  local o = c.o
  if c.stop then ui.notify("Nothing was changed: " .. c.stop, "error") return false end
  local bar, name, notes = c.bar, c.name, {}
  if c.lib then
    local id, r = upfit.library.insert(c.asset.id)
    bar = id
    if #r.roots > 1 then
      local p = scene.node(id).parent
      bar = scene.create_dummy({ name = scene.unique_name("lightbar"), parent = p, position = scene.bounds(id).center })
      for _, x in ipairs(r.roots) do scene.reparent(x, bar) end
    end
    -- an insert leaves a part at the top level: the bar goes under the bone it is made for
    local stored = c.asset.attach_bone
    local bone = stored and stored ~= "" and scene.find(stored) or scene.find("chassis")
    if bone and scene.node(bar).parent ~= bone then scene.reparent(bar, bone) end
    for _, x in ipairs(r.warnings) do if not x:find("is virtual") then notes[#notes + 1] = x end end
  else
    local chassis = scene.find("chassis")
    if chassis and not L.inside(c.t, bar, chassis) then scene.reparent(bar, chassis) end
  end
  if scene.node(bar).kind == "mesh" then bar = scene.make_compound(bar) end
  local moved = not c.to.stay or o.flip
  local b = moved and B.put(bar, c.to, o.flip) or scene.bounds(bar)
  if c.lib and c.size then
    for i = 1, 3 do
      if math.abs(b.size[i] - c.size[i]) > 0.001 then
        notes[#notes + 1] = "The bar is " .. size_text(b.size) .. " on the car, not " .. size_text(c.size) .. " as the library says: its attach point turns it."
        break
      end
    end
  end
  local t = L.tree()
  if o.flip then B.turn_sirens(t, bar) end
  local boxed = o.collision and not B.has_collision(t, bar)
  if boxed then
    scene.add_collision(bar)
    t = L.tree()
  end
  local made, renumbered, plan = {}, 0, c.plan
  if o.lights then
    local splits = w.splits
    if o.split == "auto" then
      local why
      splits, why = B.auto_split(t, bar)
      if why then notes[#notes + 1] = why end
    end
    -- ids of the parts are the same as in the preview; the bar may be a compound part now
    if c.bar and c.bar ~= bar then splits = rekey(splits, o, c.bar, bar) end
    if c.lib or moved or c.bar ~= bar or o.split == "auto" then plan = B.plan(t, bar, B.units(t, bar, splits), o) end
    for _, u in ipairs(plan.rows) do if u.n then upfit.log("siren" .. u.n .. " = " .. u.name .. ": " .. row_text(u)) end end
    if plan.count > 0 then made, renumbered = B.lights(t, bar, plan, o) end
  end
  local mark = B.write_mark(o)
  local changed = c.lib or moved or boxed or #made > 0 or renumbered > 0
  for _, u in ipairs(plan and plan.rows or {}) do changed = changed or u.dark or (not u.siren and not u.n) end
  if not changed and scene.prop(bar, B.MARK) == mark then
    ui.notify("Nothing was changed: the bar is already like this.")
    return false
  end
  scene.set_prop(bar, B.MARK, mark)
  scene.select({ bar })
  scene.label(name)
  local s = name .. (c.lib and " is on the car" or " is done") .. ": " .. L.plural(#made, "siren") .. " made"
  if renumbered > 0 then s = s .. ", " .. renumbered .. " renumbered (settings of other add-ons that name sirens by number are not changed)" end
  if boxed then s = s .. ", collision added" end
  ui.notify(s .. "." .. (#made > 0 and " The pattern is a start: change it in the Siren pattern tab." or ""))
  if c.lib and o.lights and plan.count == 0 then notes[#notes + 1] = "No lights were found on it: a lens needs the material shader vehicle_lightsemissive." end
  for _, n in ipairs(notes) do ui.notify(n, "warning") end
  return true
end

function M.command(id, a, node)
  if id == "open" then
    START = node
    ui.open("main")
    return
  end
  local w = fresh()
  for k, v in pairs(a) do w.v[k] = v end
  if (a.asset or "") ~= "" then
    w.v.source, w.asset = "library", (asset(a.asset) or {}).id
    if not w.asset then ui.notify("Nothing was changed: the library has no part \"" .. a.asset .. "\".", "error") return end
  else
    w.v.source, w.bar, w.placed = "scene", scene.selection()[1], true
    w.bar_name = w.bar and scene.node(w.bar).name
  end
  if a.place == "pick" then
    local t, best = L.tree(), nil
    for _, n in ipairs(t.order) do
      if n.triangles and n.triangles > 0 and t.out[n.id] and n.level ~= "COL" and (n.level == nil or n.level == "L0") then
        local _, d = scene.face_at(n.id, { a.x, a.y, a.z })
        if d and (not best or d < best) then best, w.pick = d, { a.x, a.y, a.z, node = n.id, name = n.name } end
      end
    end
  end
  apply(w)
end

-- Panel ------------------------------------------------------------------------------------------

local function field(type, id, label, more)
  local w = { type = type, id = id, label = label, value = W.v[id] }
  for k, v in pairs(more or {}) do w[k] = v end
  return w
end
local function row(...) return { type = "row", children = { ... } } end
local function button(id, text, more)
  local w = { type = "button", id = id, text = text }
  for k, v in pairs(more or {}) do w[k] = v end
  return w
end
local function dim(text) return { type = "label", style = "dim", text = text } end
local function notice(text, severity) return { type = "notice", text = text, severity = severity or "info" } end

local function page_bar(c, add)
  add(field("dropdown", "source", "Take it from", { options = { { value = "library", label = "The Asset Library" }, { value = "scene", label = "Parts already on the car" } } }))
  if c.lib then
    local list, why, hidden = assets(W)
    if not list then return add(notice(why, "warning")) end
    add(row(field("text", "filter", "Search", { placeholder = "name, tag, author" }), field("checkbox", "all", "Show all parts, not only light bars")))
    local items = {}
    for i, a in ipairs(list) do
      items[i] = { id = a.id, label = a.name, detail = size_text(a.size) .. ", " .. (#a.sirens > 0 and L.plural(#a.sirens, "siren") or "no sirens yet") .. ", " .. (a.credit_line ~= "" and a.credit_line or a.author ~= "" and "by " .. a.author or "no credit written down") }
    end
    add({ type = "list", id = "assets", label = L.plural(#items, "light bar") .. (hidden > 0 and ", " .. hidden .. " other parts hidden" or ""), items = items, value = W.asset and { W.asset } or {}, empty = "No light bar found. Save one with Library > Save selection as part, category lightbar." })
  else
    add({ type = "node_picker", id = "bar", label = "Light bar", value = c.bar, filter = { kinds = { "bone", "mesh", "compound" } }, help = "The part that holds the whole bar." })
    if c.bar and c.box then add(dim(c.name .. ": " .. size_text(c.size) .. ", " .. #c.units .. " lights and sirens found.")) end
    if c.stop and c.bar then add(notice(c.stop, "warning")) end
  end
end

local function page_place(c, add)
  local places = c.lib and { PLACES[1], PLACES[2] } or PLACES
  add(row({ type = "dropdown", id = "place", label = "Place", value = c.o.place, options = places }, button("pick_roof", W.picking == "roof" and "Click the roof now..." or "Click the roof", { help = "Then click the roof in the 3D view." })))
  if c.o.place ~= "stay" then
    add(row(
      field("number", "gap", "Gap to the roof", { unit = "cm", min = -20, max = 50, step = 0.1 }),
      field("checkbox", "line", "On the car's centre line", { help = "Off: exactly where you click." })
    ))
    add(row(
      field("number", "side", "To driver side", { unit = "cm", step = 0.1, min = -200, max = 200 }),
      field("number", "front", "To the front", { unit = "cm", step = 0.1, min = -400, max = 400 }),
      field("number", "up", "Up", { unit = "cm", step = 0.1, min = -100, max = 200 })
    ))
  end
  add(row(
    field("checkbox", "flip", "Turn it around", { help = "Use this when the front of the bar points backwards." }),
    field("number", "tol", "Tell me in Preflight when off centre by more than", { unit = "cm", step = 0.1, min = 0, max = 200 })
  ))
  if c.to and not c.to.stay then
    add(dim("Stands on " .. (c.to.on or "?") .. ", " .. cm(math.abs(c.to.x - B.center_line())) .. " from the centre line. The green outline shows the bar, FRONT its front."))
  elseif c.to_why then
    add(notice(c.to_why, "warning"))
  end
  if not c.size then add(notice("The library does not know this part's size, so there is no outline.", "warning")) end
end

local function aim_value(key)
  for _, d in ipairs(L.compass) do if d.yaw == W.aim[key] then return d.value end end
  return "auto"
end

local function page_lights(c, add)
  local orders = B.ORDERS
  if W.custom then
    orders = { { value = "custom", label = "My own order" } }
    for _, x in ipairs(B.ORDERS) do orders[#orders + 1] = x end
  end
  local order = row({ type = "dropdown", id = "order", label = "Order", value = W.custom and "custom" or W.v.order, options = orders }, field("dropdown", "keep", "Light", { options = KEEP }))
  if c.lib then
    add(field("checkbox", "lights", "Turn its lights into sirens"))
    add(notice("The lights of a library bar can only be read once it is on the car. After Apply this page opens again with the numbers, and you can change them there. " .. L.plural(c.free, "siren number") .. " of " .. c.limit .. " free: if the bar has more lights than that, Apply stops and changes nothing."))
    add(order)
  elseif c.plan then
    local p = c.plan
    if p.problem then add(notice(p.problem, "error")) end
    local items = {}
    for i, u in ipairs(p.rows) do
      items[i] = { id = u.key, label = (u.n and "siren" .. u.n or "no siren") .. "  " .. u.name, detail = row_text(u), node = u.id, severity = not u.n and "warning" or nil }
    end
    local at, cur
    for i, u in ipairs(p.rows) do if u.key == W.row then at, cur = i, u end end
    add(order)
    add(row(
      button("up", "Move up", { enabled = at ~= nil and at > 1 }), button("down", "Move down", { enabled = at ~= nil and at < #p.rows }),
      button("skip", cur and not cur.n and "Make it a siren" or "Leave it out", { enabled = cur ~= nil and not cur.siren }),
      button("split_pick", W.picking == "lens" and "Click a lens now..." or "Split: click a lens", { help = "For one part with several lenses. Click every lens that should flash on its own." }),
      button("split_auto", "Split all lenses", { help = "Every separate piece of the light parts becomes a siren of its own.", enabled = p.new > 0 }),
      next(W.splits) and button("split_undo", "Undo split") or nil
    ))
    add({ type = "list", id = "rows", label = #items .. " lights, " .. p.free .. " of " .. p.limit .. " siren numbers free for them. Click one to change it.", items = items, value = W.row and cur and { W.row } or {}, empty = "No lights found: a lens needs the material shader vehicle_lightsemissive." })
    if cur and cur.n and not cur.siren then
      add({ type = "dropdown", id = "aim", label = "This light faces", value = aim_value(cur.key), options = L.options({ value = "auto", label = "From its place on the bar" }) })
    end
  end
  add(row(field("color", "left", "Driver side"), field("color", "right", "Passenger side")))
  if c.lib then add(field("dropdown", "split", "Lenses", { options = SPLIT })) end
  add(field("dropdown", "size", "Size when off", { options = F.SIZES }))
  add(field("checkbox", "renumber", "Also put the sirens the bar already has in this order"))
end

local function page_collision(c, add)
  if c.col then
    add(notice("This bar has collision already. It stays as it is."))
  else
    add(field("checkbox", "collision", "Add a box fitted to the bar"))
    add(dim("On by default: the light-bar tutorials make this box by hand, and without it shots and objects go through the bar. The surface is the one the game's own cars use for such a part."))
  end
end

local function page_check(c, add)
  if c.stop then return add(notice(c.stop, "error")) end
  local items = {}
  for i, s in ipairs(changes(c)) do items[i] = { id = tostring(i), label = s } end
  add({ type = "list", id = "changes", label = "One Undo takes all of it back.", items = items, value = {}, empty = "Nothing to change." })
end

function M.panel()
  local c, w = look(W), {}
  local function add(x) w[#w + 1] = x end
  local steps = {}
  for i, s in ipairs(STEPS) do steps[i] = button("step" .. i, i .. "  " .. s, { primary = i == W.step }) end
  add({ type = "row", children = steps })
  add(row(
    button("back", "Back", { enabled = W.step > 1 }),
    W.step < 5 and button("next", "Next", { primary = true, enabled = W.step ~= 1 or c.name ~= nil }) or button("apply", "Apply", { primary = true, enabled = c.stop == nil }),
    { type = "label", style = "strong", text = TITLES[W.step] .. (W.step > 1 and c.name and "  " .. c.name or "") }
  ))
  if W.say then add(notice(W.say, "warning")) end
  local pages = { page_bar, page_place, page_lights, page_collision, page_check }
  pages[W.step](c, add)
  return { widgets = w }
end

-- Events -------------------------------------------------------------------------------------------

local function reset_lights() W.splits, W.aim, W.out, W.custom, W.row = {}, {}, {}, nil, nil end

local function set_bar(id)
  W.bar, W.bar_name = id, id and scene.node(id).name
  reset_lights()
  if id then
    local t = L.tree()
    local part = L.part_of(t, id)
    W.bar, W.bar_name = part, t.by[part].name
    local text = scene.prop(part, B.MARK)
    if text and text ~= "kept" then
      local m = B.read_mark(text)
      for _, k in ipairs({ "tol", "left", "right", "keep", "size" }) do W.v[k] = m[k] end
      if m.order ~= "custom" then W.v.order = m.order end
      if m.order == "custom" then
        -- the numbers as they are now are the user's own order
        local list = B.units(t, part, nil, true)
        table.sort(list, function(a, b) return (a.siren or 1000 + a.id) < (b.siren or 1000 + b.id) end)
        W.custom = {}
        for i, u in ipairs(list) do W.custom[i] = u.key end
      end
    end
  end
end

local function changed(id, value)
  if id == "assets" then W.asset = value[1]
  elseif id == "rows" then W.row = value[1]
  elseif id == "changes" then return
  elseif id == "bar" then set_bar(value)
  elseif id == "place" then W.v.place, W.placed = value, true
  elseif id == "aim" then W.aim[W.row] = value ~= "auto" and L.yaw_of(value) or nil
  elseif id == "order" then if value ~= "custom" then W.v.order, W.custom = value, nil end
  else
    W.v[id] = value
    if id == "source" then
      reset_lights()
      if value == "scene" and not W.bar then set_bar(scene.selection()[1]) end
      if value == "library" and W.v.place == "stay" then W.v.place = "roof" end
    end
  end
end

local function shift(by)
  local rows, at = look(W).plan.rows, nil
  local list = {}
  for i, u in ipairs(rows) do list[i] = u.key; if u.key == W.row then at = i end end
  if not at or not list[at + by] then return end
  list[at], list[at + by] = list[at + by], list[at]
  W.custom = list
end

local function clicked(id)
  local step = id:match("^step(%d)$")
  if step then W.step = tonumber(step)
  elseif id == "back" then W.step = math.max(1, W.step - 1)
  elseif id == "next" then W.step = math.min(5, W.step + 1)
  elseif id == "pick_roof" then W.picking = "roof"
  elseif id == "split_pick" then W.picking = "lens"
  elseif id == "split_undo" then reset_lights()
  elseif id == "split_auto" then
    local t = L.tree()
    local s, why = B.auto_split(t, W.bar)
    reset_lights()
    W.splits, W.say = s, why or next(s) == nil and "Every light part is one piece already." or nil
  elseif id == "up" then shift(-1)
  elseif id == "down" then shift(1)
  elseif id == "skip" then W.out[W.row] = not W.out[W.row] or nil
  elseif id == "apply" then
    local lib = W.v.source == "library"
    if not apply(W) then return end
    if not lib or not W.v.lights then
      ui.close()
      return
    end
    -- a library bar: go on with it as a part of the car, to show its numbers
    local v = W.v
    W = fresh()
    W.v, W.step, W.adopt = v, 3, true
    W.v.source, W.v.flip, W.v.split, W.v.place = "scene", false, "none", "roof"
  end
end

function M.event(panel, ev)
  if ev.kind == "opened" then
    W = fresh()
    local at = START
    START = nil
    if at then
      W.v.source = "scene"
      set_bar(at)
    end
    return
  end
  if ev.kind == "closed" then return end
  W.say = nil
  if ev.kind == "changed" then
    changed(ev.id, ev.value)
  elseif ev.kind == "clicked" then
    if ev.id ~= "pick_roof" and ev.id ~= "split_pick" then W.picking = nil end
    clicked(ev.id)
  elseif ev.kind == "pick_cancelled" then
    W.picking = nil
  elseif ev.kind == "picked" and ev.id == "roof" then
    local p = ev.point
    W.pick = { p[1], p[2], p[3], node = ev.node, name = ev.node and scene.node(ev.node).name }
    W.v.place, W.placed, W.picking = "pick", true, nil
  elseif ev.kind == "picked" then
    -- keeps asking, so that several lenses can be clicked; Esc ends it
    local part, why = B.split_at(L.tree(), W.bar, W.splits, ev.node, ev.point)
    W.say = why
    if part then W.aim, W.out, W.custom, W.row = {}, {}, nil, nil end
  end
end

-- 3D view -------------------------------------------------------------------------------------------

local GREEN, BLUE, YELLOW = "#4CD07D", "#4C8DFF", "#FFD24C"

-- W with the numbers the panel holds right now: one of them may still be dragged, and W gets it when the drag ends.
local function dragged(state)
  local v = {}
  for k, x in pairs(W.v) do v[k] = x end
  for _, k in ipairs({ "gap", "side", "front", "up" }) do if type(state[k]) == "number" then v[k] = state[k] end end
  return setmetatable({ v = v }, { __index = W, __newindex = W })
end

function M.viewport(panel, state)
  local c, o = look(dragged(state)), {}
  local function line(a, b, color) o[#o + 1] = { type = "line", from = { point = a }, to = { point = b }, color = color } end
  local function label(p, text, color) o[#o + 1] = { type = "label", at = { point = p }, text = text, color = color } end
  local pick
  if W.picking == "roof" then pick = { id = "roof", kind = "point", prompt = "Click the roof where the middle of the light bar goes" } end
  if W.picking == "lens" and c.bar then pick = { id = "lens", kind = "point", prompt = "Click a lens that should flash on its own. Esc when done" } end
  local zm = scene.info().space == "zmodeler" and 1 or -1
  if c.to and c.size and W.step >= 2 then
    local s, to = c.size, c.to
    local x0, x1, z0, z1, y0, y1 = to.x - s[1] / 2, to.x + s[1] / 2, to.z - s[3] / 2, to.z + s[3] / 2, to.y, to.y + s[2]
    for _, y in ipairs({ y0, y1 }) do
      line({ x0, y, z0 }, { x1, y, z0 }, GREEN)
      line({ x1, y, z0 }, { x1, y, z1 }, GREEN)
      line({ x1, y, z1 }, { x0, y, z1 }, GREEN)
      line({ x0, y, z1 }, { x0, y, z0 }, GREEN)
    end
    for _, x in ipairs({ x0, x1 }) do for _, z in ipairs({ z0, z1 }) do line({ x, y0, z }, { x, y1, z }, GREEN) end end
    if W.step == 2 then
      local m = B.center_line()
      line({ m, y0, to.z - 1.2 }, { m, y0, to.z + 1.2 }, BLUE)
      label({ m, y0, to.z + 1.2 }, "centre line", BLUE)
      line({ to.x, y1, z0 }, { to.x, y1, z0 - 0.25 }, GREEN)
      label({ to.x, y1, z0 - 0.25 }, "FRONT", GREEN)
    end
  end
  if c.plan and W.step >= 3 and W.v.lights then
    -- the lights where they will be
    local b = c.box.center
    local d = c.to and not c.to.stay and { c.to.x - b[1], c.to.y - c.box.min[2], c.to.z - b[3] } or { 0, 0, 0 }
    for _, u in ipairs(c.plan.rows) do
      if #o > 490 then break end
      local p = { u.center[1] + d[1], u.center[2] + d[2], u.center[3] + d[3] }
      local color = u.key == W.row and "#FFFFFF" or u.n and YELLOW or "#9AA0A6"
      if u.n then
        local a = math.rad(u.yaw)
        line(p, { p[1] + zm * math.sin(a) * 0.12, p[2], p[3] - math.cos(a) * 0.12 }, color)
      end
      label(p, u.n and tostring(u.n) or "-", color)
    end
  end
  return { pick = pick, overlays = o }
end

-- Preflight ----------------------------------------------------------------------------------------

function M.findings()
  local t, out = L.tree(), {}
  for _, b in ipairs(B.bars(t)) do
    local units = B.units(t, b.id, nil, true)
    if #units > 0 then
      local o, sirens = B.read_mark(b.mark), 0
      for _, u in ipairs(units) do
        if u.siren then sirens = sirens + 1 else
          out[#out + 1] = {
            check = "not_siren", nodes = { u.id }, message = u.name .. " on " .. b.name .. " has a light material but is not a siren.",
            fix = { label = "Turn " .. u.name .. " into a siren", action = "light", args = { bar = b.id, id = u.id } },
          }
        end
      end
      if o.order ~= "custom" and sirens > 1 then
        local ok, x, y = B.in_order(units, o.order)
        -- a bar the wizard did not make may use any order, as long as it is one
        if not ok and not b.mark then for _, k in ipairs(B.ORDERS) do ok = ok or B.in_order(units, k.value) end end
        if not ok then
          out[#out + 1] = {
            check = "order", nodes = { y.id }, message = "The sirens of " .. b.name .. " are out of order: siren" .. x.siren .. " and siren" .. y.siren .. ".",
            fix = { label = "Number the sirens of " .. b.name .. " again", action = "order", args = { bar = b.id } },
          }
        end
      end
      local off = B.off_center(t, b.id)
      if math.abs(off) * 100 > o.tol + 0.01 then
        out[#out + 1] = {
          check = "off_center", nodes = { b.id }, message = b.name .. " is " .. cm(math.abs(off)) .. " off the centre line, to the " .. (off > 0 and "driver" or "passenger") .. " side.",
          fix = { label = "Centre " .. b.name, action = "center", args = { bar = b.id } },
        }
      end
      if not B.has_collision(t, b.id) then
        out[#out + 1] = {
          check = "no_collision", nodes = { b.id }, message = b.name .. " has no collision.",
          fix = { label = "Add a collision box to " .. b.name, action = "collision", args = { bar = b.id } },
        }
      end
    end
  end
  return out
end

function M.fix(action, a)
  local t = L.tree()
  if action == "center" then
    local zm = scene.info().space == "zmodeler" and 1 or -1
    scene.move(a.bar, { -zm * B.off_center(t, a.bar), 0, 0 }, "world")
    return
  end
  if action == "collision" then
    scene.add_collision(a.bar)
    return
  end
  local o = B.read_mark(scene.prop(a.bar, B.MARK))
  local units = B.units(t, a.bar, nil, false)
  o.renumber = action == "order"
  if action == "light" then
    o.out = {}
    for _, u in ipairs(units) do if u.id ~= a.id then o.out[u.key] = true end end
    if o.order == "custom" then o.order = "driver" end
  else
    local list = {}
    for _, u in ipairs(units) do if u.siren then list[#list + 1] = u end end
    units = list
  end
  local p = B.plan(t, a.bar, units, o)
  if p.problem then ui.notify("Nothing was changed: " .. p.problem, "error") return end
  if action == "light" then
    -- the others are not touched, not even marked
    local list = {}
    for _, u in ipairs(p.rows) do if u.siren or u.n then list[#list + 1] = u end end
    p.rows = list
  end
  B.lights(t, a.bar, p, o)
end

return M
