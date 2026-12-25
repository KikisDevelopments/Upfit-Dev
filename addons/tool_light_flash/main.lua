-- Make this light flash: the siren recipe as one action.
-- copy the light part -> keep only its light faces -> clear its light ID -> origin to the centre,
-- axes straight -> lens turned to the front (the game turns it back by delta) ->
-- shrink it -> next free sirenN -> its carcols row with a starter pattern.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

local ALTERNATE = { 2863311530, 1431655765 } -- 1010... and 0101...
local SIZES = {
  { value = "100", label = "1/100, scaleFactor 100 (hidden when off)" },
  { value = "10", label = "1/10, scaleFactor 10" },
  { value = "2", label = "1/2, scaleFactor 2 (bends less when the car is hit)" },
}
local KEEP = {
  { value = "copy", label = "Keep the light, a copy of it flashes" },
  { value = "part", label = "The part itself becomes the siren" },
}
local AIMS = L.options({ value = "auto", label = "Front or back, from its place on the car" })

M.commands = {
  {
    id = "open", title = "Make this light flash...", places = { "tools", "node", "modify" },
    help = "Turn the selected light parts into sirens.",
    filter = { kinds = { "bone", "mesh", "compound" } },
    keywords = { "siren", "flash", "light", "emergency", "strobe", "led", "emissive", "pattern", "carcols" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Make this light flash: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window, on the selected parts.",
    args = {
      { id = "keep", label = "Light", type = "enum", options = KEEP },
      { id = "aim", label = "Faces", type = "enum", options = AIMS },
      { id = "colour", label = "Colour", type = "color", default = "#FF0000" },
      { id = "size", label = "Size when off", type = "enum", options = SIZES },
      { id = "offset", label = "Move outwards (mm)", type = "float", default = 2, min = 0, max = 50 },
    },
  },
}

M.panels = { { id = "main", title = "Make this light flash", kind = "dock" } }

M.checks = {
  {
    id = "no_pattern", title = "Siren never lights", category = "sirens", severity = "warning", fix = true,
    explanation = "This siren has a lens, but its row in the siren setting is missing or has an empty pattern, so it stays dark.",
    hint = "Fix writes a starter pattern (on, off, on, off). Change it in the Siren pattern tab.",
  },
}

-- Siren setting ------------------------------------------------------------------------------------

local function motion(delta, sequencer)
  return { delta = delta, start = 0, speed = 1, sequencer = sequencer, multiples = 1, direction = false, sync_to_bpm = true }
end

local function blank_row()
  return {
    rotation = motion(0, 0), flashiness = motion(0, 0), corona = { intensity = 50, size = 0.8, pull = 0.15, face_camera = false },
    color = 0xFFFF0000, intensity = 1, light_group = 0, rotate = false, scale = true, scale_factor = 2, flash = true,
    light = true, spot_light = true, cast_shadows = false,
  }
end

-- The project's setting, or a dark one with the game's own lamp values and an id Upfit picks (0).
local function setting_or_new()
  local s = L.setting()
  if s then return s, false end
  s = upfit.vanilla_siren(1)
  s.id, s.name, s.sirens = 0, "", {}
  for _, k in ipairs({ "left_head_light", "right_head_light", "left_tail_light", "right_tail_light" }) do s[k] = 0 end
  for i = 1, 20 do s.sirens[i] = blank_row() end
  return s, true
end

local function fill_row(setting, n, delta, colour, factor, step)
  while #setting.sirens < n do setting.sirens[#setting.sirens + 1] = blank_row() end
  local r = blank_row()
  r.flashiness = motion(delta, ALTERNATE[(step - 1) % 2 + 1])
  r.color = 0xFF000000 | tonumber(colour:sub(2), 16)
  r.scale_factor = factor
  setting.sirens[n] = r
end

-- What would happen --------------------------------------------------------------------------------

local function middle(id)
  local b = scene.bounds(id)
  return b and b.center or scene.node(id).world.position
end

local function plan(o, sel)
  local t, shaders = L.tree(), L.shaders()
  if #sel == 0 then return { rows = {}, count = 0, problem = "Select one or more light parts first (for example a lens of the light bar)." } end
  local ctx = scene.context()
  local limit = ctx.siren_setting and ctx.siren_setting.limit or 20
  local setting, new = setting_or_new()
  local out = { rows = {}, count = 0, limit = limit, setting = setting, new = new, shaders = shaders, tree = t }
  if not new and L.vanilla_id(setting) then
    out.problem = "The siren setting uses id " .. setting.id .. ", which belongs to the game's own cars. Give it a free id first (Preflight has a Fix for it)."
    return out
  end
  local used, seen = {}, {}
  for _, s in ipairs(L.sirens(t)) do used[s.n] = true end
  for _, id in ipairs(sel) do
    local part = L.part_of(t, id)
    -- a plain bone with one lens below it stands for that lens
    if t.by[part].kind == "bone" then
      local m = L.meshes(t, part)
      if #m == 1 then part = L.part_of(t, m[1].id) end
    end
    if not seen[part] then
      seen[part] = true
      local n = t.by[part]
      local r = { id = part, name = n.name }
      out.rows[#out.rows + 1] = r
      local lamps, others, found = 0, 0, {}
      for _, m in ipairs(n.kind == "bone" and {} or L.meshes(t, part)) do
        if L.is_slot(t, m.id) and m.parent == part or m.id == part then
          for _, x in ipairs(scene.mesh(m.id).submeshes) do
            local sh = shaders[x.material]
            if L.is_siren_shader(sh) then lamps = lamps + 1 else others = others + 1 end
            found[sh == "" and "no shader" or sh] = true
          end
        end
      end
      local up, inside = n.id, nil
      while up do
        inside = inside or L.siren_number(t.by[up].name)
        up = t.by[up].parent
      end
      if not t.out[part] or not n.parent then
        r.why = "not part of the exported car"
      elseif n.level == "COL" then
        r.why = "collision, not a light"
      elseif inside then
        r.why = "it is siren" .. inside .. " already"
      elseif n.kind == "bone" then
        r.why = "it has no lens of its own: select the lens"
      elseif lamps == 0 then
        local names = {}
        for k in pairs(found) do names[#names + 1] = k end
        table.sort(names)
        r.why = "no light material (" .. (names[1] or "no faces") .. (#names > 1 and ", ..." or "") .. "): use vehicle_lightsemissive"
      else
        local k = 1
        while used[k] or scene.name_taken("siren" .. k) do k = k + 1 end
        if k > limit then
          r.why = "all " .. limit .. " siren numbers of this project are used"
        else
          used[k] = true
          out.count = out.count + 1
          r.n, r.others, r.step = k, others, out.count
          if o.aim == "auto" then
            r.yaw = middle(part)[3] <= 0 and 0 or 180
          else
            r.yaw = L.yaw_of(o.aim)
          end
          local old = setting.sirens[k]
          r.replaces = not new and old ~= nil and (old.flashiness.sequencer ~= 0 or old.rotation.sequencer ~= 0)
        end
      end
    end
  end
  return out
end

local function describe(r)
  if not r.n then return "no change: " .. r.why end
  local s = "-> siren" .. r.n .. ", faces " .. L.direction(r.yaw):lower() .. ", delta " .. L.num(math.rad(r.yaw))
  if r.others > 0 then s = s .. ", only the light faces" end
  if r.replaces then s = s .. ", replaces the pattern of row " .. r.n end
  return s
end

-- Doing it -----------------------------------------------------------------------------------------

-- Keep only the faces on light materials; a detail level without any goes away.
local function only_lamps(mesh_id, shaders)
  local subs, lamps = scene.mesh(mesh_id).submeshes, 0
  for _, x in ipairs(subs) do if L.is_siren_shader(shaders[x.material]) then lamps = lamps + 1 end end
  if lamps == 0 then return false end
  for i = #subs, 1, -1 do
    if not L.is_siren_shader(shaders[subs[i].material]) then scene.delete(scene.detach(mesh_id, i, { name = "upfit_siren_rest" })) end
  end
  return true
end

local function make(r, o, p)
  local name, factor = "siren" .. r.n, tonumber(o.size)
  local zm = scene.info().space == "zmodeler" and 1 or -1
  local yaw = math.rad(r.yaw)
  local id = r.id
  if o.keep == "copy" then
    -- outwards along the way it faces, so that it does not flicker inside the light it came from
    local d = o.offset / 1000
    id = scene.duplicate(r.id, { name = name, offset = { zm * math.sin(yaw) * d, 0, -math.cos(yaw) * d } })
  else
    scene.rename(id, name)
  end
  if scene.node(id).kind == "mesh" then id = scene.make_compound(id) end
  local kept = 0
  for _, k in ipairs(scene.node(id).children) do
    local n = scene.node(k)
    if n.mesh and n.level and n.level ~= "COL" then
      if only_lamps(k, p.shaders) then
        kept = kept + 1
        scene.rename(k, name .. "_" .. n.level)
        -- 0 = no lamp of the car switches these faces
        scene.set_prop(k, "upfit.vertex_ids", scene.mesh(k).vertices .. ":0")
        scene.set_prop(k, "upfit.light_id", nil)
      else
        scene.delete(k)
      end
    elseif o.keep == "copy" then
      scene.delete(k) -- the copied light's own settings and collision
    elseif n.kind == "bone" then
      scene.set_prop(k, "upfit.light_id", nil)
    end
  end
  if kept == 0 then error("no light faces were left on " .. r.name) end
  scene.set_prop(id, "upfit.light_id", nil)
  scene.reset_axis(id)
  scene.center_axis(id)
  if r.yaw ~= 0 then
    scene.rotate(id, "y", zm * r.yaw, "world")
    scene.reset_axis(id)
  end
  scene.scale(id, 1 / factor)
  fill_row(p.setting, r.n, yaw, o.colour, factor, r.step)
  return id
end

local function apply(p, o)
  local made, first = {}, nil
  for _, r in ipairs(p.rows) do
    if r.n then
      made[#made + 1] = make(r, o, p)
      first = first or r.name
    end
  end
  if #made == 0 then
    ui.notify("Nothing was changed: " .. (p.problem or p.rows[1] and p.rows[1].name .. ": " .. p.rows[1].why or "nothing is selected") .. ".", "error")
    return
  end
  scene.set_siren_setting(p.setting)
  scene.select(made)
  scene.label(#made == 1 and "Make " .. first .. " flash" or "Make " .. #made .. " lights flash")
  local left = #p.rows - #made
  ui.notify(L.plural(#made, "siren") .. " made." .. (left > 0 and " " .. L.plural(left, "part") .. " left alone." or "") .. " The pattern is a start: change it in the Siren pattern tab.", left > 0 and "warning" or "info")
end

function M.command(id, args, node)
  if id == "open" then
    if node then
      local mine = false
      for _, x in ipairs(scene.selection()) do mine = mine or x == node end
      if not mine then scene.select({ node }) end
    end
    ui.open("main")
    return
  end
  local p = plan(args, scene.selection())
  for _, r in ipairs(p.rows) do upfit.log(r.name .. ": " .. describe(r)) end
  if p.problem then ui.notify(p.problem, "error") else apply(p, args) end
end

-- Window -------------------------------------------------------------------------------------------

local function options(state)
  return { keep = state.keep or "copy", aim = state.aim or "auto", colour = state.colour or "#FF0000", size = state.size or "100", offset = state.offset or 2 }
end

function M.panel(panel, state)
  local o = options(state)
  local p = plan(o, scene.selection())
  if p.problem then return { widgets = { { type = "notice", severity = "warning", text = p.problem }, { type = "button", id = "cancel", text = "Close" } } } end
  local rows = {}
  for i, r in ipairs(p.rows) do rows[i] = { id = i, label = r.name, detail = describe(r), node = r.id, severity = not r.n and "warning" or nil } end
  local w = {
    { type = "list", id = "rows", label = "Selected parts", items = rows },
    { type = "dropdown", id = "keep", label = "Light", value = o.keep, options = KEEP },
    { type = "dropdown", id = "aim", label = "Faces", value = o.aim, options = AIMS },
    { type = "color", id = "colour", label = "Colour", value = o.colour },
    { type = "dropdown", id = "size", label = "Size when off", value = o.size, options = SIZES },
    { type = "number", id = "offset", label = "Move outwards", value = o.offset, min = 0, max = 50, step = 0.5, unit = "mm", enabled = o.keep == "copy", help = "So that the copy does not flicker inside the light it came from." },
  }
  w[#w + 1] = {
    type = "row", children = {
      { type = "button", id = "apply", text = p.count == 0 and "Nothing to make" or "Make " .. L.plural(p.count, "siren"), primary = true, enabled = p.count > 0 },
      { type = "button", id = "cancel", text = "Cancel" },
    },
  }
  if p.new then w[#w + 1] = { type = "notice", severity = "info", text = "This project has no siren setting yet: one is made, with every other siren dark." } end
  w[#w + 1] = { type = "label", style = "dim", text = "A lens for the back or a side is turned to the front: delta turns it in the game. See it lit in the Lighting tab." }
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  if ev.id == "apply" then
    local o = options(state)
    apply(plan(o, scene.selection()), o)
  end
  ui.close()
end

function M.viewport(panel, state)
  local p, o = plan(options(state), scene.selection()), {}
  for _, r in ipairs(p.rows) do
    if r.n and #o < 498 then
      o[#o + 1] = { type = "ring", at = { node = r.id } }
      o[#o + 1] = { type = "label", at = { node = r.id }, text = "siren" .. r.n }
    end
  end
  return { overlays = o }
end

-- Preflight ----------------------------------------------------------------------------------------

function M.findings()
  local setting = L.setting()
  local t = L.tree()
  local shaders, out = nil, {}
  for _, s in ipairs(L.sirens(t)) do
    local r = setting and setting.sirens[s.n]
    local dark = not r or (r.flash and r.flashiness.sequencer == 0) or (not r.flash and r.rotate and r.rotation.sequencer == 0)
    if dark then
      shaders = shaders or L.shaders()
      local lens = false
      for _, m in ipairs(L.meshes(t, s.id)) do
        for _, x in ipairs(scene.mesh(m.id).submeshes) do lens = lens or L.is_siren_shader(shaders[x.material]) end
      end
      if lens then
        out[#out + 1] = {
          check = "no_pattern", nodes = { s.id }, message = "siren" .. s.n .. (r and " has an empty pattern." or " has no row in the siren setting."),
          fix = { label = "Write a starter pattern for siren" .. s.n, action = "pattern", args = { n = s.n } },
        }
      end
    end
  end
  return out
end

function M.fix(action, args)
  local setting = setting_or_new()
  local r = setting.sirens[args.n]
  if r then
    local m = (r.rotate and not r.flash) and r.rotation or r.flashiness
    m.sequencer = ALTERNATE[(args.n - 1) % 2 + 1]
  else
    local t, factor = L.tree(), 1
    for _, s in ipairs(L.sirens(t)) do
      if s.n == args.n then factor = math.max(1, math.min(255, math.floor(1 / scene.node(s.id).world.scale[1] + 0.5))) end
    end
    fill_row(setting, args.n, 0, "#FF0000", factor, args.n)
  end
  scene.set_siren_setting(setting)
end

return M
