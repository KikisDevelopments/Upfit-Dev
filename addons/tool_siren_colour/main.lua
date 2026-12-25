-- Siren colour sync. The rule (not confirmed yet): the lens texture carries
-- the colour, so carcols follows it; a material tint is only for white lens textures. Both
-- directions can be chosen.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

local RULES = {
  { value = "texture", label = "What the lens texture shows (a white one: its tint)" },
  { value = "tint", label = "Only the material tint (matDiffuseColor)" },
  { value = "none", label = "Only compare, change nothing" },
}
local WAYS = {
  { value = "to_carcols", label = "lens -> carcols" },
  { value = "to_material", label = "carcols -> lens (tint of a white texture)" },
}

M.commands = {
  {
    id = "open", title = "Siren colour sync...", places = { "tools", "node", "modify" },
    help = "Compare and match carcols colours and lens materials.",
    filter = { kinds = { "bone", "mesh", "compound" }, name = "*siren*" },
    keywords = { "siren", "colour", "color", "carcols", "material", "tint", "red", "blue", "amber", "lens" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Siren colour sync: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window: works on the selected sirens, else on all.",
    args = {
      { id = "rule", label = "The lens colour is", type = "enum", options = RULES },
      { id = "way", label = "Copy", type = "enum", options = WAYS },
    },
  },
}

M.panels = { { id = "main", title = "Siren colour sync", kind = "dock" } }

M.checks = {
  {
    id = "tint", title = "Siren lens tint differs from its carcols colour", category = "sirens", severity = "info", fix = true,
    explanation = "The lens material has a colour tint of its own, and carcols gives this siren another colour. The light on the road and the lens would not match. Lenses with a neutral material are not judged: their colour is in the texture.",
    hint = "Fix copies the tint into carcols.",
  },
  {
    id = "texture", title = "Siren lens texture shows another colour than carcols", category = "sirens", severity = "info", fix = true,
    explanation = "The texture under the lens has one colour, and carcols lights this siren in another one. On 119 of 136 measured sirens of the game's own cars the two have the same hue. Compared by kind of colour (red, amber, green, blue ...), not by shade.",
    hint = "Fix writes the lens colour into carcols.",
  },
}

-- A tint is a colour only when it is one: white / grey is neutral, and {2, n, n} is a paint layer.
local function tint_of(material)
  for _, p in ipairs(scene.material(material).params) do
    if p.name:lower() == "matdiffusecolor" then
      local v = p.value
      local hi, lo = math.max(v[1], v[2], v[3]), math.min(v[1], v[2], v[3])
      if hi > 1.001 or hi - lo < 0.05 then return nil end
      local c = 0
      for i = 1, 3 do c = c << 8 | math.floor(v[i] * 255 + 0.5) end
      return c
    end
  end
end

local function grey(c)
  local r, g, b = c >> 16 & 255, c >> 8 & 255, c & 255
  return math.max(r, g, b) - math.min(r, g, b) < 13
end

local function texture_of(material)
  for _, p in ipairs(scene.material(material).params) do
    if p.name == "DiffuseSampler" then return p.value end
  end
end

-- Kinds of colour by hue in degrees, with the clean colour carcols gets. A lens texture is dark and
-- shaded: its average says which colour it is, not how bright the light should be.
local KINDS = {
  { name = "red", from = 330, to = 372, clean = 0xFF0000 },
  { name = "amber", from = 12, to = 50, clean = 0xFF5000 },
  { name = "yellow", from = 50, to = 75 },
  { name = "green", from = 75, to = 170, clean = 0x00FF00 },
  { name = "blue", from = 170, to = 265, clean = 0x0000FF },
  { name = "purple", from = 265, to = 330 },
}

-- kind of an RGB colour, and what carcols should say for it: "dark" and "white" have no hue
local function kind_of(c)
  local r, g, b = c >> 16 & 255, c >> 8 & 255, c & 255
  local hi, lo = math.max(r, g, b), math.min(r, g, b)
  if hi < 20 then return "dark" end
  if (hi - lo) / hi < 0.25 then return hi < 90 and "dark" or "white", 0xFFFFFF end
  local h
  if hi == r then h = (g - b) / (hi - lo) % 6 elseif hi == g then h = (b - r) / (hi - lo) + 2 else h = (r - g) / (hi - lo) + 4 end
  h = h * 60
  for _, k in ipairs(KINDS) do
    if (h >= k.from and h < k.to) or h + 360 < k.to then
      local up = function(x) return math.floor(x * 255 / hi + 0.5) end
      return k.name, k.clean or up(r) << 16 | up(g) << 8 | up(b)
    end
  end
end

-- Colour of the texture under a siren's lens (first detail level): sets r.seen, r.kind, r.clean or
-- r.unread = why not. r.several when its lens materials show different colours.
local function look(r)
  local f = r.faces[1]
  if not f then return end
  if not scene.texture_colors then
    r.unread = "this Upfit cannot read texture colours"
    return
  end
  local lens = {}
  for _, x in ipairs(r.faces) do lens[x.material] = true end
  for _, c in ipairs(scene.texture_colors(f.mesh)) do
    if lens[c.material] then
      if not c.color then
        r.unread = r.unread or c.problem
      else
        local v = tonumber(c.color:sub(2), 16)
        local kind, clean = kind_of(v)
        if not r.seen then
          r.seen, r.kind, r.clean = v, kind, clean
        elseif kind ~= r.kind and c.share > 0.1 then
          r.several = true
        end
      end
    end
  end
end

local COLOURED = { red = true, amber = true, yellow = true, green = true, blue = true, purple = true }

local function plan(rule, way, sel)
  local t = L.tree()
  local sirens, only = L.chosen(t, L.sirens(t), sel)
  local setting = L.setting()
  local p = { rows = {}, changes = 0, only = only, setting = setting, way = way }
  if #sirens == 0 then
    p.problem = "This model has no sirens (parts named siren1, siren2, ...)."
  elseif not setting then
    p.problem = "This project has no siren setting yet. Make one in the Lighting tab first."
  elseif way == "to_carcols" and L.vanilla_id(setting) then
    p.problem = "The siren setting uses id " .. setting.id .. ", which belongs to the game's own cars. Give it a free id first (Preflight has a Fix for it)."
  end
  if p.problem then return p end
  local shaders, tints = L.shaders(), {}
  for _, s in ipairs(sirens) do
    local r = { n = s.n, id = s.id, faces = {}, tints = {} }
    p.rows[#p.rows + 1] = r
    local row = setting.sirens[s.n]
    r.carcols = row and row.color & 0xFFFFFF
    for _, m in ipairs(L.meshes(t, s.id)) do
      for _, x in ipairs(scene.mesh(m.id).submeshes) do
        if L.is_siren_shader(shaders[x.material]) then
          r.faces[#r.faces + 1] = { mesh = m.id, index = x.index, material = x.material }
          if tints[x.material] == nil then tints[x.material] = tint_of(x.material) or false end
          local c = tints[x.material]
          if c and r.tint and c ~= r.tint then r.mixed = true end
          r.tint = r.tint or c or nil
          r.neutral = r.neutral or not c
          r.texture = r.texture or texture_of(x.material)
        end
      end
    end
    look(r)
    if #s.also > 0 then
      r.why = "two parts are called siren" .. s.n
    elseif not row then
      r.why = "the siren setting has no row " .. s.n
    elseif #r.faces == 0 then
      r.why = "no lens"
    elseif way == "to_material" and rule ~= "none" and COLOURED[r.kind] then
      r.why = "its texture is " .. r.kind .. " already: a tint is for white textures"
    elseif way == "to_material" and rule == "texture" and r.kind ~= "white" then
      r.why = r.unread or "its texture is too dark for a tint"
    elseif rule == "texture" and way == "to_carcols" then
      if r.several or r.mixed then
        r.why = "its lens has several colours"
      elseif not r.kind then
        r.why = r.unread or "its texture could not be read"
      elseif r.kind == "dark" then
        r.why = "its texture is too dark to give a colour"
      elseif r.kind == "white" then
        if not r.tint then
          r.white = grey(r.carcols)
          if not r.white then r.why = "a white lens without a tint has no colour to give" end
        elseif r.tint ~= r.carcols then
          r.to, p.changes = r.tint, p.changes + 1
        end
      elseif r.tint then
        r.why = "a coloured texture with a tint on it: check it by eye"
      elseif r.kind == kind_of(r.carcols) then
        r.same = true
      else
        r.to, p.changes = r.clean, p.changes + 1
      end
    elseif rule == "tint" and way == "to_carcols" then
      if r.mixed then
        r.why = "its lens has several tints"
      elseif not r.tint then
        r.why = "no tint: the colour is in the texture"
      elseif r.tint ~= r.carcols then
        r.to, p.changes = r.tint, p.changes + 1
      end
    elseif rule ~= "none" and r.neutral and not r.tint and grey(r.carcols) then
      r.white = true -- a neutral material already is what a white siren needs
    elseif rule ~= "none" and (r.neutral or r.mixed or r.tint ~= r.carcols) then
      r.to, p.changes = r.carcols, p.changes + 1
    end
  end
  return p
end

local function describe(r, way)
  local s = "carcols " .. (r.carcols and L.hex(r.carcols) or "-") .. ", material "
  if #r.faces == 0 then s = s .. "-" else s = s .. (r.mixed and "mixed" or r.tint and L.hex(r.tint) or "neutral" .. (r.texture and ", texture " .. r.texture or "")) end
  if r.seen then s = s .. " (" .. (r.several and "several colours" or r.kind .. " " .. L.hex(r.seen)) .. ")" end
  if r.to then return s .. "  ->  " .. (way == "to_carcols" and "carcols " or "tint ") .. L.hex(r.to) end
  if r.why then return s .. ": no change, " .. r.why end
  return s .. (r.white and ": fits a white siren" or r.same and ": match" or r.tint and r.tint == r.carcols and ": match" or "")
end

local function apply(p)
  if p.changes == 0 then return end
  if p.way == "to_carcols" then
    for _, r in ipairs(p.rows) do
      if r.to then p.setting.sirens[r.n].color = p.setting.sirens[r.n].color & 0xFF000000 | r.to end
    end
    scene.set_siren_setting(p.setting)
  else
    -- every colour gets its own copy of the material, so other lamps on it keep theirs
    local copies, names, at = {}, {}, 1
    while at do
      local page = scene.materials({ offset = at, limit = 1000 })
      for _, m in ipairs(page.items) do names[m.name:lower()] = m.id names[m.id] = m.name end
      at = page.next
    end
    for _, r in ipairs(p.rows) do
      for _, f in ipairs(r.to and r.faces or {}) do
        local base = names[f.material]:gsub(" siren #%x+$", "")
        local name = base .. " siren " .. L.hex(r.to)
        local id = copies[name] or names[name:lower()]
        if not id then
          id = scene.duplicate_material(f.material, name)
          names[id] = name
        end
        if not copies[name] then
          copies[name] = id
          scene.set_param(id, "matDiffuseColor", { (r.to >> 16 & 255) / 255, (r.to >> 8 & 255) / 255, (r.to & 255) / 255 })
        end
        if id ~= f.material then scene.assign_material(f.mesh, id, f.index) end
      end
    end
  end
  scene.label("Match the colour of " .. L.plural(p.changes, "siren"))
end

local function report(p)
  local left = 0
  for _, r in ipairs(p.rows) do if r.why then left = left + 1 end end
  local text = p.changes == 0 and "Nothing was changed." or L.plural(p.changes, "siren") .. (p.way == "to_carcols" and " got the lens colour in carcols." or " got the carcols colour on the lens.")
  if left > 0 then text = text .. " " .. L.plural(left, "siren") .. " left alone." end
  ui.notify(text, left > 0 and "warning" or "info")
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
  local p = plan(args.rule, args.way, scene.selection())
  if p.problem then
    ui.notify(p.problem, "error")
    return
  end
  for _, r in ipairs(p.rows) do upfit.log("siren" .. r.n .. ": " .. describe(r, args.way)) end
  apply(p)
  report(p)
end

function M.panel(panel, state)
  local rule, way = state.rule or "texture", state.way or "to_carcols"
  local p = plan(rule, way, scene.selection())
  if p.problem then return { widgets = { { type = "notice", severity = "warning", text = p.problem }, { type = "button", id = "cancel", text = "Close" } } } end
  local rows = {}
  for i, r in ipairs(p.rows) do rows[i] = { id = r.n, label = "siren" .. r.n, detail = describe(r, way), node = r.id, severity = r.why and "warning" or nil } end
  local w = {
    { type = "dropdown", id = "rule", label = "Lens colour", value = rule, options = RULES },
    { type = "dropdown", id = "way", label = "Copy", value = way, options = WAYS, enabled = rule ~= "none" },
    { type = "list", id = "rows", label = p.only and "Selected sirens" or "All sirens", items = rows },
    { type = "row", children = {
      { type = "button", id = "apply", text = p.changes == 0 and "Nothing to change" or "Match " .. L.plural(p.changes, "siren"), primary = true, enabled = p.changes > 0 },
      { type = "button", id = "cancel", text = "Cancel" },
    } },
  }
  if rule ~= "none" and way == "to_material" then
    w[#w + 1] = { type = "notice", severity = "warning", text = "Not tried in the game. The tint is laid over the texture, so it is only offered for white lens textures: a red texture with a blue tint turns nearly black." }
  end
  w[#w + 1] = { type = "label", style = "dim", text = "On the game's own cars a lens gets its colour from its texture and its material is neutral, so carcols should follow the texture. Compared by kind of colour; carcols gets the clean one (red #FF0000, amber #FF5000, blue #0000FF)." }
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  if ev.id == "apply" then
    local p = plan(state.rule or "texture", state.way or "to_carcols", scene.selection())
    apply(p)
    report(p)
  end
  ui.close()
end

function M.findings()
  local p, out = plan("texture", "to_carcols", {}), {}
  local function add(r, check, what, to)
    out[#out + 1] = {
      check = check, nodes = { r.id },
      message = "siren" .. r.n .. "'s lens " .. what .. ", its carcols colour is " .. L.hex(r.carcols) .. ".",
      fix = { label = "Set the carcols colour of siren" .. r.n .. " to " .. L.hex(to), action = "carcols", args = { n = r.n, rule = check } },
    }
  end
  for _, r in ipairs(p.rows) do
    if r.to and r.kind ~= "white" then
      add(r, "texture", "texture is " .. r.kind .. " (" .. L.hex(r.seen) .. ")", r.to)
    elseif r.carcols and r.tint and not r.mixed and not COLOURED[r.kind] and #r.faces > 0 and r.tint ~= r.carcols then
      add(r, "tint", "material is tinted " .. L.hex(r.tint), r.tint)
    end
  end
  return out
end

function M.fix(action, args)
  local p = plan(args.rule, "to_carcols", {})
  for _, r in ipairs(p.rows) do if r.n ~= args.n then r.to = nil end end
  p.changes = 1
  apply(p)
end

return M
