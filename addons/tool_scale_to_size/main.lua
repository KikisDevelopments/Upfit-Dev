-- Scale to size: type a real-world size, the selected part is scaled evenly about its own pivot.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

local AXES = {
  { value = "longest", label = "Longest side" },
  { value = "length", label = "Length (front to back)" },
  { value = "width", label = "Width (left to right)" },
  { value = "height", label = "Height" },
}
local UNITS = { { value = "cm", label = "cm" }, { value = "m", label = "m" } }
local AXIS = { width = 1, height = 2, length = 3 }

M.commands = {
  {
    id = "open", title = "Scale to size...", places = { "tools", "node", "modify" },
    help = "Scale a part to a real size in cm or m.",
    filter = { kinds = { "bone", "mesh", "compound" } },
    keywords = { "scale", "size", "resize", "cm", "metre", "meter", "length", "width", "height", "dimensions", "real" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Scale to size: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window, on the selected part.",
    args = {
      { id = "size", label = "Size", type = "float", min = 0 },
      { id = "unit", label = "Unit", type = "enum", options = UNITS },
      { id = "axis", label = "Which side", type = "enum", options = AXES },
      { id = "children", label = "With the parts attached to it", type = "bool", default = true },
    },
  },
}

M.panels = { { id = "main", title = "Scale to size", kind = "dock" } }

local function grow(b, x)
  if not x then return b end
  if not b then return { min = { x.min[1], x.min[2], x.min[3] }, max = { x.max[1], x.max[2], x.max[3] } } end
  for i = 1, 3 do
    b.min[i], b.max[i] = math.min(b.min[i], x.min[i]), math.max(b.max[i], x.max[i])
  end
  return b
end

-- The part without the parts attached to it: its own geometry and detail levels.
local function measure(t, id, children)
  if children then
    local b = scene.bounds(id)
    return b and b.size
  end
  local own = scene.mesh(id)
  local b = own and grow(nil, own.bounds)
  for _, k in ipairs(t.kids[id] or {}) do
    if L.is_slot(t, k) and t.by[k].level ~= "COL" then
      local m = scene.mesh(k)
      b = m and grow(b, m.bounds) or b
    end
  end
  return b and { b.max[1] - b.min[1], b.max[2] - b.min[2], b.max[3] - b.min[3] }
end

local function size_text(s)
  return string.format("%.1f x %.1f x %.1f cm", s[3] * 100, s[1] * 100, s[2] * 100)
end

local function plan(o, sel)
  if #sel ~= 1 then return { problem = #sel == 0 and "Select the part to scale first." or "Select one part: " .. #sel .. " are selected." } end
  local t = L.tree()
  local id = L.part_of(t, sel[1])
  local n = t.by[id]
  local p = { id = id, name = n.name, tree = t, children = o.children, attached = 0 }
  if n.kind == "layer" or n.kind == "group" then
    p.problem = "Select a part, not a layer."
    return p
  end
  if n.level == "COL" then
    p.problem = "Select the part itself, not its collision."
    return p
  end
  local number = L.siren_number(n.name)
  if number and math.abs(scene.node(id).world.scale[1]) < 0.9 then
    p.problem = "siren" .. number .. " is shrunk on purpose (it grows when it lights). Use Siren flash size for it."
    return p
  end
  for _, k in ipairs(t.kids[id] or {}) do
    if not L.is_slot(t, k) and not L.is_entry(t, k) and t.by[k].level ~= "COL" and not t.by[k].name:upper():find("[COL]", 1, true) then p.attached = p.attached + 1 end
  end
  p.now = measure(t, id, o.children)
  local biggest = p.now and math.max(p.now[1], p.now[2], p.now[3])
  if not p.now or biggest < 1e-5 then
    p.now, p.problem = nil, n.name .. " has no geometry to measure" .. ((not o.children and p.attached > 0) and " of its own." or ".")
    return p
  end
  local side = o.axis == "longest" and biggest or p.now[AXIS[o.axis]]
  p.side = side
  if side < 1e-5 then
    p.problem = n.name .. " is flat in that direction: pick another side."
    return p
  end
  if not o.size or o.size <= 0 then
    p.wait = true
    return p
  end
  local want = o.unit == "m" and o.size or o.size / 100
  p.factor = want / side
  if p.factor < 0.001 or p.factor > 1000 then
    p.problem = "That would scale the part by " .. string.format("%.6g", p.factor) .. ". Is the unit right?"
    return p
  end
  p.after = { p.now[1] * p.factor, p.now[2] * p.factor, p.now[3] * p.factor }
  p.same = math.abs(p.factor - 1) < 1e-5
  -- what else is affected
  p.auto, p.col = 0, 0
  for _, x in ipairs(t.order) do
    if L.inside(t, x.id, id) then
      if x.kind == "mesh" and x.level == "COL" then p.col = p.col + 1 end
      if x.kind == "mesh" and x.level ~= "COL" and scene.prop(x.id, "upfit.lod.auto") then p.auto = p.auto + 1 end
    end
  end
  p.pivot = scene.node(id).world.position
  return p
end

local function warnings(p)
  local w = {}
  if L.clean(p.name) == "chassis" then w[#w + 1] = "This is the chassis: the whole car changes size." end
  if p.col > 0 then w[#w + 1] = "Its collision is scaled with it: look at the collision before you export." end
  if p.auto > 0 then w[#w + 1] = L.plural(p.auto, "generated detail level") .. " scaled with it. The LODs tab will call them out of date: generate them again." end
  return w
end

local function apply(p)
  local keep = {}
  if not p.children then
    for _, k in ipairs(p.tree.kids[p.id] or {}) do
      if not L.is_slot(p.tree, k) and not L.is_entry(p.tree, k) and not p.tree.by[k].name:upper():find("[COL]", 1, true) then keep[#keep + 1] = k end
    end
  end
  scene.scale(p.id, p.factor)
  -- attached parts stay where and how they were: undo the scale in their own place
  for _, k in ipairs(keep) do
    local m = scene.node(k)["local"].matrix
    for i = 1, 16 do if i % 4 ~= 0 then m[i] = m[i] / p.factor end end
    scene.set_transform(k, { matrix = m })
  end
  scene.label("Scale " .. p.name .. " to " .. size_text(p.after))
  local text = p.name .. ": " .. size_text(p.now) .. " -> " .. size_text(p.after) .. " (length x width x height)."
  local w = warnings(p)
  ui.notify(#w > 0 and text .. " " .. table.concat(w, " ") or text, #w > 0 and "warning" or "info")
end

function M.command(id, args, node)
  if id == "open" then
    if node then scene.select({ node }) end
    ui.open("main")
    return
  end
  local p = plan(args, scene.selection())
  if p.problem or p.wait then
    ui.notify("Nothing was changed. " .. (p.problem or "Give a size above 0."), "error")
  elseif p.same then
    ui.notify(p.name .. " has that size already.")
  else
    upfit.log(p.name .. ": " .. size_text(p.now) .. " -> " .. size_text(p.after) .. ", factor " .. string.format("%.6g", p.factor))
    apply(p)
  end
end

local function options(state)
  local children = state.children
  if children == nil then children = true end
  return { size = state.size, unit = state.unit or "cm", axis = state.axis or "longest", children = children }
end

function M.panel(panel, state)
  local o = options(state)
  local p = plan(o, scene.selection())
  if not p.now then return { widgets = { { type = "notice", severity = "warning", text = p.problem }, { type = "button", id = "cancel", text = "Close" } } } end
  local w = {
    { type = "label", style = "strong", text = p.name },
    {
      type = "row", children = {
        { type = "number", id = "size", label = "Real size", value = o.size or nil, min = 0, max = 100000, step = 0.1 },
        { type = "dropdown", id = "unit", value = o.unit, options = UNITS },
      },
    },
    { type = "dropdown", id = "axis", label = "Which side", value = o.axis, options = AXES },
  }
  if p.attached > 0 then w[#w + 1] = { type = "checkbox", id = "children", label = "With the " .. L.plural(p.attached, "part") .. " attached to it", value = o.children } end
  local ready = p.after ~= nil and not p.problem and not p.same
  w[#w + 1] = {
    type = "list", id = "rows", label = "Length x width x height", items = {
      { id = "now", label = "Now", detail = size_text(p.now) },
      { id = "after", label = "After", detail = ready and size_text(p.after) .. "  (x " .. string.format("%.4g", p.factor) .. ")" or p.same and "the same" or "type a size" },
    },
  }
  w[#w + 1] = {
    type = "row", children = {
      { type = "button", id = "apply", text = "Scale", primary = true, enabled = ready },
      { type = "button", id = "cancel", text = "Cancel" },
    },
  }
  if p.problem then w[#w + 1] = { type = "notice", severity = "warning", text = p.problem } end
  for _, x in ipairs(ready and warnings(p) or {}) do w[#w + 1] = { type = "notice", severity = "warning", text = x } end
  w[#w + 1] = { type = "label", style = "dim", text = "The part grows or shrinks around its own axis point, evenly on all sides." }
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  if ev.id == "apply" then
    local p = plan(options(state), scene.selection())
    if p.after and not p.problem and not p.same then apply(p) end
  end
  ui.close()
end

function M.viewport(panel, state)
  local p = plan(options(state), scene.selection())
  if not p.now then return nil end
  return { overlays = {
    { type = "marker", at = { point = scene.node(p.id).world.position } },
    { type = "label", at = { node = p.id }, text = p.name },
  } }
end

return M
