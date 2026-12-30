-- Fix detail level names: <part>_L0 .. <part>_L4, <part> [COL] (the names in
-- ZModeler files). Only names change.

local scene, ui = upfit.scene, upfit.ui
local L = require("lib")
local M = {}

M.commands = {
  {
    id = "open", title = "Fix detail level names...", places = { "tools", "node", "modify" },
    help = "Name detail levels <part>_L0 to _L4 and collision <part> [COL].",
    filter = { kinds = { "bone", "mesh", "compound" } },
    keywords = { "lod", "rename", "name", "suffix", "_L1", "detail level", "col", "collision" },
  },
  {
    -- the filter matches no part, so this one is only used from the command line
    id = "apply", title = "Fix detail level names: apply", places = { "node" }, filter = { name = "(command line)" },
    help = "The same without the window: works on the selected parts, else on the whole car.",
    args = { { id = "options", label = "Also ZModeler's Options alternatives", type = "bool" } },
  },
}

M.panels = { { id = "main", title = "Fix detail level names", kind = "dock" } }

M.checks = {
  {
    id = "names", title = "Detail level is not named after its part", category = "lods", severity = "info", fix = true,
    explanation = "A detail level or collision has another part's name, usually because the part was copied. Upfit exports it correctly from its place in the part, but in ZModeler and in lists it is easy to mix up.",
    hint = "Renames the entries of that part. Tools > Fix detail level names shows all of them first.",
  },
}

local function base_name(name)
  local s = name:gsub("[%[%]]", ""):gsub("^%s+", ""):gsub("%s+$", ""):gsub("[ _][Ll][0-4]$", ""):gsub("%s+$", "")
  return s
end

local function is_col(name) return name:upper():find("[COL]", 1, true) ~= nil end

-- Every rename as {id, part, from, to}; `why` = refused.
local function plan(sel, options)
  local t = L.tree()
  local rows, only = {}, #sel > 0
  local function wanted(id)
    if not t.out[id] and not options then return false end
    if not only then return true end
    for _, s in ipairs(sel) do if t.by[s] and L.inside(t, id, L.part_of(t, s)) then return true end end
    return false
  end
  local function add(id, part, to)
    if t.by[id].name ~= to and wanted(id) then rows[#rows + 1] = { id = id, part = part, from = t.by[id].name, to = to } end
  end
  for _, n in ipairs(t.order) do
    if n.kind == "compound" and is_col(n.name) then
      -- the collision of a part: the entry and the mesh in it
      local p = n.parent and t.by[n.parent]
      local base = p and (p.kind == "compound" or p.kind == "bone") and base_name(p.name) or base_name((n.name:gsub("%s*%[[Cc][Oo][Ll]%]", "")))
      -- several collisions below one part keep their own names
      local cols = 0
      for _, k in ipairs(p and t.kids[p.id] or {}) do if is_col(t.by[k].name) then cols = cols + 1 end end
      if cols == 1 and p and p.kind ~= "group" and p.kind ~= "layer" and L.clean(p.name) ~= "chassis" then
        add(n.id, p.id, base .. " [COL]")
      else
        base = base_name((n.name:gsub("%s*%[[Cc][Oo][Ll]%]", "")))
      end
      local kids = t.kids[n.id] or {}
      if #kids == 1 and t.by[kids[1]].level == "COL" then add(kids[1], n.id, base .. " [COL]") end
    elseif n.kind == "compound" then
      local base, entries = base_name(n.name), {}
      for _, k in ipairs(t.kids[n.id] or {}) do
        local c = t.by[k]
        if c.kind == "mesh" and c.level and c.level ~= "COL" then
          add(k, n.id, base .. "_" .. c.level)
        elseif L.is_entry(t, k) then
          entries[#entries + 1] = k
        end
      end
      -- the part's property entry carries the part's own name
      if #entries == 1 and t.out[n.id] then add(entries[1], n.id, n.name) end
    elseif n.kind == "mesh" and n.level and n.level ~= "COL" and not L.is_slot(t, n.id) then
      -- a loose mesh: its level is in its name already ("door L1"), only the spelling can be wrong
      add(n.id, n.id, base_name(n.name) .. "_" .. n.level)
    end
  end
  -- a new name that another entry of the same parent keeps, or gets too, is refused
  local moving, target = {}, {}
  for _, r in ipairs(rows) do
    moving[r.id] = true
    local key = tostring(t.by[r.id].parent) .. "/" .. r.to:lower()
    target[key] = (target[key] or 0) + 1
  end
  local taken = {}
  for _, n in ipairs(t.order) do
    if not moving[n.id] then taken[tostring(n.parent) .. "/" .. n.name:lower()] = n end
  end
  local good = 0
  for _, r in ipairs(rows) do
    local key = tostring(t.by[r.id].parent) .. "/" .. r.to:lower()
    local own = taken[key]
    -- the property entry and its part may share a name; two entries of one part may not
    if own then
      r.why = "the name is used by another entry there"
    elseif target[key] > 1 then
      r.why = "two entries would get this name"
    else
      good = good + 1
    end
  end
  return { rows = rows, good = good, only = only, tree = t }
end

local function apply(p)
  if p.good == 0 then return 0 end
  -- a generated detail level remembers the name of the L0 it came from
  local renamed = {}
  for _, r in ipairs(p.rows) do
    local n = p.tree.by[r.id]
    if not r.why and n.level == "L0" then renamed[tostring(n.parent) .. "/" .. r.from] = r end
  end
  for _, r in ipairs(p.rows) do if not r.why then scene.rename(r.id, r.to) end end
  for _, n in ipairs(p.tree.order) do
    local v = n.kind == "mesh" and n.level and n.level ~= "L0" and n.level ~= "COL" and scene.prop(n.id, "upfit.lod.auto")
    if v then
      local src = v:match('"source":"([^"\\]*)"')
      local r = src and renamed[tostring(n.parent) .. "/" .. src]
      if r then
        scene.set_prop(n.id, "upfit.lod.auto", (v:gsub('"source":"[^"\\]*"', function() return '"source":"' .. r.to .. '"' end, 1)))
      end
    end
  end
  scene.label("Fix " .. L.plural(p.good, "name"))
  return p.good
end

local function report(p, count)
  local bad = #p.rows - p.good
  local text = count > 0 and L.plural(count, "name") .. " fixed." or bad > 0 and "Nothing was changed." or "Every detail level is named after its part already."
  if bad > 0 then text = text .. " " .. bad .. " not renamed: the new name is in use." end
  ui.notify(text, bad > 0 and "warning" or "info")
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
  local p = plan(scene.selection(), args.options)
  for _, r in ipairs(p.rows) do upfit.log(r.from .. " -> " .. r.to .. (r.why and " NOT RENAMED: " .. r.why or "")) end
  report(p, apply(p))
end

function M.panel(panel, state)
  local p = plan(state.all and {} or scene.selection(), state.options)
  local rows = {}
  for i, r in ipairs(p.rows) do
    if i > 1000 then break end
    rows[i] = { id = i, label = r.from .. "  ->  " .. r.to, detail = r.why and "not renamed: " .. r.why or (p.tree.by[r.part].name ~= r.from and "in " .. p.tree.by[r.part].name or ""), node = r.id, severity = r.why and "warning" or nil }
  end
  local w = {
    { type = "label", style = "dim", text = "Detail levels get the name of their part: door_dside_f_L0 to _L4, door_dside_f [COL]. Only names change." },
  }
  if #scene.selection() > 0 then w[#w + 1] = { type = "checkbox", id = "all", label = "The whole car, not only the selected parts", value = state.all or false } end
  w[#w + 1] = { type = "checkbox", id = "options", label = "Also ZModeler's \"Options\" alternatives (they are not exported)", value = state.options or false }
  w[#w + 1] = { type = "list", id = "rows", label = L.plural(#p.rows, "name") .. " to fix", items = rows, empty = "Every name is right already." }
  w[#w + 1] = {
    type = "row", children = {
      { type = "button", id = "apply", text = p.good == 0 and "Nothing to rename" or "Rename " .. p.good, primary = true, enabled = p.good > 0 },
      { type = "button", id = "cancel", text = "Cancel" },
    },
  }
  return { widgets = w }
end

function M.event(panel, ev, state)
  if ev.kind ~= "clicked" then return end
  if ev.id == "apply" then
    local p = plan(state.all and {} or scene.selection(), state.options)
    report(p, apply(p))
  end
  ui.close()
end

-- One finding per part, with every entry of it.
function M.findings()
  local p = plan({}, false)
  local out, at = {}, {}
  for _, r in ipairs(p.rows) do
    if not r.why then
      local f = at[r.part]
      if not f then
        if #out == 500 then break end
        f = { check = "names", nodes = {}, message = "", n = 0, first = r }
        at[r.part], out[#out + 1] = f, f
      end
      f.n = f.n + 1
      f.nodes[#f.nodes + 1] = r.id
      f.part = r.part
    end
  end
  for i, f in ipairs(out) do
    out[i] = {
      check = f.check, nodes = f.nodes,
      message = p.tree.by[f.part].name .. ": '" .. f.first.from .. "' should be '" .. f.first.to .. "'" .. (f.n > 1 and " (and " .. (f.n - 1) .. " more)" or "") .. ".",
      fix = { label = "Fix " .. L.plural(f.n, "name") .. " of " .. p.tree.by[f.part].name, action = "part", args = { part = f.part } },
    }
  end
  return out
end

function M.fix(action, args)
  local p = plan({}, false)
  local rows = {}
  for _, r in ipairs(p.rows) do if r.part == args.part and not r.why then rows[#rows + 1] = r end end
  p.rows, p.good = rows, #rows
  apply(p)
  scene.label("Fix " .. L.plural(#rows, "name") .. " of " .. p.tree.by[args.part].name)
end

return M
