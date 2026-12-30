-- Aim sirens: carcols `flashiness.delta` from the way a siren faces.
-- The game aims a siren by delta alone and turns the lens by it too, so: delta = the wanted yaw,
-- the bone goes back to straight, and the lens has to be modelled facing the front.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

-- What to do with a siren that has a lens and does not face the front. An add-on cannot see which
-- way a lens is modelled, so the user says it; the default leaves that siren alone.
local LENS = {
  { value = "skip", label = "Not sure: leave this siren alone" },
  { value = "turn", label = "Lens already faces that way: turn it to the front" },
  { value = "front", label = "Lens is modelled facing the front: keep it" },
}

M.commands = {
  {
    id = "open", title = "Aim sirens (carcols delta)...", places = { "tools", "node", "modify" },
    help = "Write carcols delta from the way each siren faces.",
    filter = { kinds = { "bone", "mesh", "compound" }, name = "*siren*" },
    keywords = { "siren", "delta", "facing", "rotate", "direction", "aim", "carcols", "light" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Aim sirens: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window: works on the selected sirens, else on all.",
    args = {
      { id = "aim", label = "Aim", type = "enum", options = L.options({ value = "bone", label = "As each siren's bone faces now" }) },
      { id = "lens", label = "Lens", type = "enum", options = LENS },
    },
  },
}

M.panels = { { id = "main", title = "Aim sirens", kind = "dock" } }

M.checks = {
  {
    id = "turned_bone", title = "Siren bone is turned, but delta aims the light", category = "sirens", severity = "warning", fix = true, replaces = { "siren.facing_delta" },
    explanation = "The game aims a siren by the carcols delta. On vanilla police cars every siren bone is straight. What a turned bone plus a delta does together is not known, so Upfit suggests a straight bone and a delta.",
    hint = "Done with one click for sirens without a lens. With a lens, open Tools > Aim sirens and say how the lens is modelled.",
  },
}

-- The rule -------------------------------------------------------------------------------------

local function same_angle(a, b) return math.abs(L.norm(math.deg(a - b))) < 0.02 end

-- One row per siren: what it is now and what would happen. `lens(n)` = the user's answer.
local function plan(aim, lens, sel, look)
  local t = L.tree()
  local sirens, only = L.chosen(t, L.sirens(t), sel)
  local setting = L.setting()
  if #sirens == 0 then return { rows = {}, problem = "This model has no sirens (parts named siren1, siren2, ...)." } end
  if not setting then return { rows = {}, problem = "This project has no siren setting yet. Make one in the Lighting tab first." } end
  local vanilla = L.vanilla_id(setting)
  if vanilla and not look then
    return { rows = {}, problem = "The siren setting uses id " .. setting.id .. ", which belongs to the game's own cars: a new delta would turn their lights too. Give it a free id first (Preflight has a Fix for it)." }
  end
  local shaders = L.shaders()
  local out = { rows = {}, setting = setting, only = only, changes = 0, asks = 0, vanilla = vanilla }
  for _, s in ipairs(sirens) do
    local r = { n = s.n, id = s.id }
    local f = scene.facing(s.id)
    local yaw = L.norm(math.floor(f.yaw * 100 + 0.5) / 100)
    local straight = math.abs(yaw) < 0.05 and math.abs(f.pitch) < 0.05 and math.abs(f.roll) < 0.05
    local row = setting.sirens[s.n]
    r.yaw, r.straight = yaw, straight
    r.lens = false
    for _, m in ipairs(L.meshes(t, s.id)) do
      for _, x in ipairs(scene.mesh(m.id).submeshes) do r.lens = r.lens or L.is_siren_shader(shaders[x.material]) end
    end
    r.target = L.yaw_of(aim) or yaw
    local w = scene.node(s.id).world.scale
    r.scale = w[1]
    local even = math.abs(w[1] - w[2]) < 1e-3 * math.abs(w[1]) and math.abs(w[1] - w[3]) < 1e-3 * math.abs(w[1])
    if #s.also > 0 then
      r.why = "two parts are called siren" .. s.n .. ": one row cannot aim both"
    elseif not row then
      r.why = "the siren setting has no row " .. s.n
    elseif row.rotate then
      r.why = "a rotator: it spins, delta stays"
    elseif math.abs(f.pitch) > 45 then
      r.why = "it points up or down: delta only turns sideways"
    elseif not even then
      r.why = "its scale is not the same on all axes"
    elseif aim == "bone" and straight then
      r.why = "bone is straight already: delta " .. L.num(row.flashiness.delta) .. " aims it"
      r.fine = true
      r.target = L.norm(math.deg(row.flashiness.delta)) -- shown as what it aims at
    else
      r.delta = row.flashiness.delta
      r.new = math.rad(r.target)
      if same_angle(r.delta, r.new) then r.new = r.delta end
      r.asks = r.lens and math.abs(r.target) > 0.5 and not (straight and r.new == r.delta)
      r.answer = r.asks and lens(s.n) or nil
      if straight and r.new == r.delta then
        r.why, r.fine = "aimed there already", true
      elseif r.answer == "skip" then
        r.why = "has a lens: say below how it is modelled"
      else
        r.change = true
        r.turn = r.answer == "turn"
        out.changes = out.changes + 1
      end
      if r.asks then out.asks = out.asks + 1 end
    end
    out.rows[#out.rows + 1] = r
  end
  return out
end

local function describe(r)
  if not r.change then return "no change: " .. r.why end
  local parts = { "delta " .. L.num(r.delta) .. " -> " .. L.num(r.new) }
  parts[#parts + 1] = r.straight and "bone stays straight" or "bone made straight"
  if r.lens then parts[#parts + 1] = r.turn and "lens turned to the front" or "lens stays" end
  return table.concat(parts, ", ")
end

local function apply(p)
  local count = 0
  local side = scene.info().space == "zmodeler" and 1 or -1
  for _, r in ipairs(p.rows) do
    if r.change then
      -- turning the whole part turns its lens about the bone's own point
      if r.turn then scene.rotate(r.id, "y", side * r.target, "world") end
      local f = scene.facing(r.id)
      if math.abs(f.yaw) > 0.001 or math.abs(f.pitch) > 0.001 or math.abs(f.roll) > 0.001 then
        -- reset_axis also bakes the scale in; the shrunk size has to stay on the siren
        local shrunk = math.abs(r.scale - 1) > 1e-6
        if shrunk then scene.scale(r.id, 1 / r.scale) end
        scene.reset_axis(r.id)
        if shrunk then scene.scale(r.id, r.scale) end
      end
      p.setting.sirens[r.n].flashiness.delta = r.new
      count = count + 1
    end
  end
  if count > 0 then
    scene.set_siren_setting(p.setting)
    scene.label("Aim " .. (count == 1 and "1 siren" or count .. " sirens"))
  end
  return count
end

local function report(p, count)
  local left, asks = 0, 0
  for _, r in ipairs(p.rows) do
    if not r.change and not r.fine then left = left + 1 end
    if r.answer == "skip" then asks = asks + 1 end
  end
  local text = count == 0 and "Nothing was changed." or L.plural(count, "siren") .. " aimed."
  if left > 0 then text = text .. " " .. L.plural(left, "siren") .. " left alone." end
  if asks > 0 then text = text .. " For " .. asks .. " of them, say how the lens is modelled." end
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
  local p = plan(args.aim, function() return args.lens end, scene.selection())
  if p.problem then
    ui.notify(p.problem, "error")
    return
  end
  for _, r in ipairs(p.rows) do upfit.log("siren" .. r.n .. ": " .. L.direction(r.target) .. ", " .. describe(r)) end
  report(p, apply(p))
end

-- Window -----------------------------------------------------------------------------------------

local function from_state(state)
  local all = state.lens or "skip"
  return plan(state.aim or "bone", function(n)
    local own = state["lens_" .. n]
    return own and own ~= "all" and own or all
  end, scene.selection())
end

function M.panel(panel, state)
  local p = from_state(state)
  if p.problem then return { widgets = { { type = "notice", severity = "warning", text = p.problem }, { type = "button", id = "cancel", text = "Close" } } } end
  local rows = {}
  for _, r in ipairs(p.rows) do
    rows[#rows + 1] = { id = r.n, label = "siren" .. r.n .. " " .. L.direction(r.target), detail = describe(r), node = r.id, severity = not r.change and not r.fine and "warning" or nil }
  end
  local w = {
    { type = "dropdown", id = "aim", label = "Aim", value = state.aim or "bone", options = L.options({ value = "bone", label = "As each bone faces now" }) },
    { type = "list", id = "rows", label = "What will change, " .. (p.only and "selected sirens" or "all sirens"), items = rows },
  }
  local buttons = {
    type = "row", children = {
      { type = "button", id = "apply", text = p.changes == 0 and "Nothing to apply" or "Aim " .. L.plural(p.changes, "siren"), primary = true, enabled = p.changes > 0 },
      { type = "button", id = "cancel", text = "Cancel" },
    },
  }
  if p.asks > 0 then
    w[#w + 1] = { type = "dropdown", id = "lens", label = "Lenses", value = state.lens or "skip", options = LENS }
    w[#w + 1] = buttons
    w[#w + 1] = { type = "notice", severity = "warning", text = "Sirens with a lens: the game turns the lens by delta, so it has to be modelled facing the front. Upfit cannot see which way it is modelled. With the wrong answer the lens points the wrong way in the game." }
    if p.asks > 1 then
      local kids = {}
      for _, r in ipairs(p.rows) do
        if r.asks then
          local o = { { value = "all", label = "As chosen above" } }
          for _, x in ipairs(LENS) do o[#o + 1] = x end
          kids[#kids + 1] = { type = "dropdown", id = "lens_" .. r.n, label = "siren" .. r.n, value = state["lens_" .. r.n] or "all", options = o }
        end
      end
      w[#w + 1] = { type = "group", title = "Different answers per siren", collapsed = true, children = kids }
    end
  else
    w[#w + 1] = buttons
  end
  w[#w + 1] = { type = "label", style = "dim", text = "The game aims a siren by its carcols delta and turns the lens with it. This writes delta and makes the siren's bone straight." }
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  if ev.id == "apply" then
    local p = from_state(state)
    report(p, apply(p))
  end
  ui.close()
end

function M.viewport(panel, state)
  local p, o = from_state(state), {}
  for _, r in ipairs(p.rows) do
    if #o < 498 then
      local a = scene.node(r.id).world.position
      local d = math.rad(r.target)
      local x = scene.info().space == "zmodeler" and 1 or -1
      o[#o + 1] = { type = "line", from = { point = a }, to = { point = { a[1] + x * math.sin(d) * 0.35, a[2], a[3] - math.cos(d) * 0.35 } }, color = r.change and "#FF9800" or "#808080" }
      o[#o + 1] = { type = "label", at = { point = a }, text = "siren" .. r.n }
    end
  end
  return { overlays = o }
end

-- Preflight ----------------------------------------------------------------------------------------

function M.findings()
  local p, out = plan("bone", function() return "skip" end, {}, true), {}
  for _, r in ipairs(p.rows) do
    if r.delta and not r.straight then
      out[#out + 1] = {
        check = "turned_bone", nodes = { r.id },
        message = "siren" .. r.n .. "'s bone faces " .. L.direction(r.yaw) .. ", its carcols delta is " .. L.num(r.delta) .. " (" .. L.direction(math.deg(r.delta)) .. ").",
        fix = r.change and not p.vanilla and { label = "Write delta " .. L.num(r.new) .. ", make the bone straight", action = "aim", args = { n = r.n } } or nil,
      }
    end
  end
  return out
end

function M.fix(action, args)
  local p = plan("bone", function() return "skip" end, {})
  for _, r in ipairs(p.rows) do r.change = r.change and r.n == args.n end
  apply(p)
  scene.label("Aim siren" .. args.n)
end

return M
