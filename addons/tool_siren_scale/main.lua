-- Siren flash size: one number N. The siren is N times smaller while it is off, and carcols
-- scaleFactor N makes it full size when it lights: scale x scaleFactor = 1.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

M.commands = {
  {
    id = "open", title = "Siren flash size...", places = { "tools", "node", "modify" },
    help = "Set a siren's size when off and its scaleFactor together.",
    filter = { kinds = { "bone", "mesh", "compound" }, name = "*siren*" },
    keywords = { "siren", "scale", "scalefactor", "size", "flash", "shrink", "carcols" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Siren flash size: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window: works on the selected sirens, else on all.",
    args = { { id = "times", label = "Times smaller when off", type = "int", default = 100, min = 1, max = 255 } },
  },
}

M.panels = { { id = "main", title = "Siren flash size", kind = "dock" } }

M.checks = {
  {
    id = "mismatch", title = "Siren size and scaleFactor do not match", category = "sirens", severity = "warning", fix = true, replaces = { "siren.scale_factor" },
    explanation = "A siren that is shrunk in the model has to grow back by the same factor when it lights: scale x scaleFactor = 1. Otherwise it flashes too small or far too big. This is the community's rule, taken from tutorials.",
    hint = "Fix sets scaleFactor to match the model. The model is not changed.",
  },
}

-- The nodes that carry a siren's shrink: the siren itself, or the lenses below an unscaled dummy.
local function carriers(t, id)
  local own = scene.node(id)
  local s = own.world.scale
  if own.kind == "bone" and math.abs(s[1] - 1) < 1e-3 then
    local kids = {}
    for _, k in ipairs(t.kids[id] or {}) do
      local n = t.by[k]
      if (n.kind == "mesh" or n.kind == "compound") and n.level ~= "COL" and not L.siren_number(n.name) and #L.meshes(t, k) > 0 then
        kids[#kids + 1] = scene.node(k)
      end
    end
    if #kids > 0 then return kids end
  end
  return { own }
end

local function plan(times, sel, look)
  local t = L.tree()
  local sirens, only = L.chosen(t, L.sirens(t), sel)
  local setting = L.setting()
  local p = { rows = {}, changes = 0, only = only, setting = setting, times = times }
  if #sirens == 0 then
    p.problem = "This model has no sirens (parts named siren1, siren2, ...)."
  elseif not setting then
    p.problem = "This project has no siren setting yet. Make one in the Lighting tab first."
  elseif not look and L.vanilla_id(setting) then
    p.problem = "The siren setting uses id " .. setting.id .. ", which belongs to the game's own cars. Give it a free id first (Preflight has a Fix for it)."
  end
  if p.problem then return p end
  for _, s in ipairs(sirens) do
    local r = { n = s.n, id = s.id, nodes = carriers(t, s.id) }
    p.rows[#p.rows + 1] = r
    local row = setting.sirens[s.n]
    local first = r.nodes[1].world
    r.scale = first.scale[1]
    r.factor = row and row.scale_factor
    r.on = row and row.scale
    local even, together = true, true
    for _, n in ipairs(r.nodes) do
      local w = n.world
      for i = 1, 3 do
        even = even and math.abs(w.scale[i] - r.scale) <= 1e-3 * math.abs(r.scale)
        together = together and math.abs(w.position[i] - scene.node(s.id).world.position[i]) < 1e-3
      end
    end
    local meshes = L.meshes(t, s.id)
    local b = #meshes > 0 and scene.bounds(s.id)
    r.lit = b and math.max(b.size[1], b.size[2], b.size[3]) / math.abs(r.scale)
    if #s.also > 0 then
      r.why = "two parts are called siren" .. s.n
    elseif not row then
      r.why = "the siren setting has no row " .. s.n
    elseif row.rotate and not row.scale then
      r.why = "a rotator that does not change size"
    elseif not b then
      r.why = "no lens: only a light, nothing to size"
    elseif not even then
      r.why = "its scale is not the same on all axes"
    elseif not together then
      r.why = "the lens has its own axis point: centre it on the siren first"
    elseif r.lit < 0.005 then
      r.why = "the lens is only " .. L.num(r.lit * 1000) .. " mm big at full size: its shrink was baked in, scale it up first"
    else
      r.matches = r.on and math.abs(r.scale * r.factor - 1) < 0.02
      r.change = not (r.matches and r.factor == times)
      if r.change then p.changes = p.changes + 1 end
    end
  end
  return p
end

local function describe(r, times)
  local now = "scale " .. L.num(r.scale) .. ", scaleFactor " .. (r.factor or "-") .. (r.factor and not r.on and " (off)" or "")
  if r.why then return now .. ": no change, " .. r.why end
  if not r.change then return now .. ": right already" end
  return now .. "  ->  " .. L.num(1 / times) .. ", " .. times
end

local function apply(p)
  if p.changes == 0 then return end
  for _, r in ipairs(p.rows) do
    if r.change then
      for _, n in ipairs(r.nodes) do scene.scale(n.id, 1 / p.times / r.scale) end
      local row = p.setting.sirens[r.n]
      row.scale, row.scale_factor = true, p.times
    end
  end
  scene.set_siren_setting(p.setting)
  scene.label("Set " .. L.plural(p.changes, "siren") .. " to 1/" .. p.times .. ", scaleFactor " .. p.times)
end

local function report(p)
  local left = 0
  for _, r in ipairs(p.rows) do if r.why then left = left + 1 end end
  local text = p.changes == 0 and "Nothing was changed." or L.plural(p.changes, "siren") .. ": scale " .. L.num(1 / p.times) .. ", scaleFactor " .. p.times .. "."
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
  local p = plan(args.times, scene.selection())
  if p.problem then
    ui.notify(p.problem, "error")
    return
  end
  for _, r in ipairs(p.rows) do upfit.log("siren" .. r.n .. ": " .. describe(r, args.times)) end
  apply(p)
  report(p)
end

local function current(state)
  if state.times then return math.floor(state.times + 0.5) end
  local p = plan(100, scene.selection())
  for _, r in ipairs(p.rows) do if r.matches then return r.factor end end
  return 100
end

function M.panel(panel, state)
  local times = current(state)
  local p = plan(times, scene.selection())
  if p.problem then return { widgets = { { type = "notice", severity = "warning", text = p.problem }, { type = "button", id = "cancel", text = "Close" } } } end
  local rows = {}
  for i, r in ipairs(p.rows) do rows[i] = { id = r.n, label = "siren" .. r.n, detail = describe(r, times), node = r.id, severity = r.why and "warning" or nil } end
  return { widgets = {
    { type = "row", children = {
      { type = "number", id = "times", label = "Times smaller when off", value = times, min = 1, max = 255, integer = true },
      { type = "button", id = "t100", text = "100" }, { type = "button", id = "t10", text = "10" }, { type = "button", id = "t2", text = "2" },
    } },
    { type = "label", style = "strong", text = "Size in the model " .. L.num(1 / times) .. "   scaleFactor in carcols " .. times },
    { type = "list", id = "rows", label = p.only and "Selected sirens" or "All sirens", items = rows },
    { type = "row", children = {
      { type = "button", id = "apply", text = p.changes == 0 and "Nothing to change" or "Set " .. L.plural(p.changes, "siren"), primary = true, enabled = p.changes > 0 },
      { type = "button", id = "cancel", text = "Cancel" },
    } },
    { type = "label", style = "dim", text = "A siren is tiny while it is off and grows to its full size when it lights. 100 hides it best. A low number bends less when the car is hit." },
  } }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  local quick = ev.id:match("^t(%d+)$")
  if quick then
    ui.set("times", tonumber(quick))
    return
  end
  if ev.id == "apply" then
    local p = plan(current(state), scene.selection())
    apply(p)
    report(p)
  end
  ui.close()
end

-- Only sirens that are shrunk: an unshrunk one is the way the game's own cars do it.
function M.findings()
  local p, out = plan(100, {}, true), {}
  local vanilla = p.setting and L.vanilla_id(p.setting)
  for _, r in ipairs(p.rows) do
    if not r.why and not r.matches and r.scale < 0.9 then
      local want = math.floor(1 / r.scale + 0.5)
      out[#out + 1] = {
        check = "mismatch", nodes = { r.id },
        message = "siren" .. r.n .. " is " .. L.num(1 / r.scale) .. " times smaller in the model, but its scaleFactor is " .. r.factor .. (r.on and "" or " and scaling is off") .. ".",
        fix = want <= 255 and not vanilla and { label = "Set scaleFactor of siren" .. r.n .. " to " .. want, action = "factor", args = { n = r.n, factor = want } } or nil,
      }
    end
  end
  return out
end

function M.fix(action, args)
  local s = L.setting()
  s.sirens[args.n].scale, s.sirens[args.n].scale_factor = true, args.factor
  scene.set_siren_setting(s)
end

return M
