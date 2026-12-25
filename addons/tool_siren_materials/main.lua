-- Siren materials to top. See-through materials are drawn in list order, so a light material below
-- the glass in front of it can be hidden by that glass.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

local WHICH = {
  { value = "lights", label = "Sirens first, then every other light material" },
  { value = "sirens", label = "Only materials used by sirenN parts" },
}

M.commands = {
  {
    id = "open", title = "Siren materials to top...", places = { "tools", "node", "modify" },
    help = "Put light materials first in the material list.",
    filter = { kinds = { "bone", "mesh", "compound" }, name = "*siren*" },
    keywords = { "siren", "material", "order", "emissive", "top", "glass", "transparent", "sort" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Siren materials to top: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window.",
    args = { { id = "which", label = "Which", type = "enum", options = WHICH } },
  },
}

M.panels = { { id = "main", title = "Siren materials to top", kind = "dock" } }

M.checks = {
  {
    id = "below_glass", title = "Siren material is below a glass material", category = "materials", severity = "info", fix = true,
    explanation = "See-through materials are drawn in the order of the material list. When glass comes first, it can hide a siren behind it. Tutorials put the light material at the top; the exact draw order in the game is not confirmed.",
    hint = "Fix moves the materials of the sirens to the top.",
  },
}

local function materials()
  local out, at = {}, 1
  while at do
    local page = scene.materials({ offset = at, limit = 1000 })
    for _, m in ipairs(page.items) do out[#out + 1] = m end
    at = page.next
  end
  return out
end

-- The new order: ZModeler's Default Material keeps its place, then siren lenses, then other lights.
local function plan(which)
  local list, shaders = materials(), L.shaders()
  local t = L.tree()
  local siren = {}
  for _, s in ipairs(L.sirens(t)) do
    for _, m in ipairs(L.meshes(t, s.id)) do
      for _, x in ipairs(scene.mesh(m.id).submeshes) do
        if L.is_siren_shader(shaders[x.material]) then siren[x.material] = true end
      end
    end
  end
  local first = 0
  if list[1] and (list[1].shader or "") == "" and list[1].name:lower():find("^default") then first = 1 end
  local lead, second, rest = {}, {}, {}
  for i, m in ipairs(list) do
    if i > first then
      local into = siren[m.id] and lead or (which ~= "sirens" and L.is_siren_shader(m.shader)) and second or rest
      into[#into + 1] = m
    end
  end
  local order = {}
  for i = 1, first do order[i] = list[i] end
  for _, g in ipairs({ lead, second, rest }) do for _, m in ipairs(g) do order[#order + 1] = m end end
  local p = { rows = {}, moved = 0, order = order, lights = #lead + #second, first = first }
  for i = first + 1, first + p.lights do
    local m = order[i]
    local r = { id = m.id, name = m.name, from = m.id + 1, to = i, siren = siren[m.id] }
    if r.from ~= r.to then p.moved = p.moved + 1 end
    p.rows[#p.rows + 1] = r
  end
  -- glass that is drawn before a siren now
  p.under = {}
  local glass
  for _, m in ipairs(list) do
    if L.is_glass(m.shader) then
      glass = glass or m
    elseif siren[m.id] and glass then
      p.under[#p.under + 1] = { id = m.id, name = m.name, glass = glass }
    end
  end
  return p
end

local function apply(p)
  if p.moved == 0 then return 0 end
  -- take each light material out of its place and put it where it belongs; the ones it passes
  -- move down by one, so places of materials not moved yet are looked up as we go
  local now = {}
  for i, m in ipairs(p.order) do now[m.id + 1] = m.id end
  for i = p.first + 1, p.first + p.lights do
    local want = p.order[i].id
    for k = i, #now do
      if now[k] == want then
        if k ~= i then
          scene.move_material(k - 1, i - 1)
          table.insert(now, i, table.remove(now, k))
        end
        break
      end
    end
  end
  scene.label("Move " .. L.plural(p.lights, "light material") .. " to the top")
  return p.moved
end

local function report(p, count)
  if p.lights == 0 then
    ui.notify("There are no light materials (vehicle_lightsemissive) to move.", "warning")
  else
    ui.notify(count == 0 and "The light materials are at the top already." or L.plural(count, "light material") .. " moved to the top.")
  end
end

function M.command(id, args, node)
  if id == "open" then
    ui.open("main")
    return
  end
  local p = plan(args.which)
  for _, r in ipairs(p.rows) do upfit.log(r.from .. " -> " .. r.to .. "  " .. r.name) end
  report(p, apply(p))
end

function M.panel(panel, state)
  local p = plan(state.which or "lights")
  local rows = {}
  for i, r in ipairs(p.rows) do
    rows[i] = { id = i, label = r.name, detail = (r.siren and "siren, " or "") .. (r.from == r.to and "stays at " .. r.to or "place " .. r.from .. " -> " .. r.to) }
  end
  local w = {
    { type = "dropdown", id = "which", label = "Move", value = state.which or "lights", options = WHICH },
    { type = "list", id = "rows", label = "New order at the top of the list", items = rows, empty = "There are no light materials to move." },
    { type = "row", children = {
      { type = "button", id = "apply", text = p.moved == 0 and "Nothing to move" or "Move " .. L.plural(p.moved, "material"), primary = true, enabled = p.moved > 0 },
      { type = "button", id = "cancel", text = "Cancel" },
    } },
    { type = "label", style = "dim", text = "See-through materials are drawn in list order. Light materials at the top are drawn before the glass, so the glass does not hide the flash. All other materials keep their order below them." .. (p.first == 1 and " ZModeler's Default Material stays first." or "") },
  }
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  if ev.id == "apply" then
    local p = plan(state.which or "lights")
    report(p, apply(p))
  end
  ui.close()
end

function M.findings()
  local p, out = plan("sirens"), {}
  for i, u in ipairs(p.under) do
    if i > 500 then break end
    out[i] = {
      check = "below_glass", materials = { u.id, u.glass.id },
      message = "The siren material '" .. u.name .. "' is below the glass material '" .. u.glass.name .. "' in the material list.",
      fix = { label = "Move the siren materials to the top", action = "top" },
    }
  end
  return out
end

function M.fix(action, args) apply(plan("sirens")) end

return M
