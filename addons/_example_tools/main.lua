-- "Tidy names": the example of a tool add-on (host API v2). docs/addons.md walks through it.
-- It reads the model with upfit.scene, changes it as one undo step per action, and shows its
-- panel, 3D marks and findings as plain data.

local scene, ui = upfit.scene, upfit.ui
local M = {}

M.commands = {
  {
    id = "tidy", title = "Tidy names", help = "Lower case, no spaces or odd characters.",
    places = { "tools", "node" }, filter = { kinds = { "bone", "mesh", "compound" } },
    args = { { id = "prefix", label = "Put in front", type = "text", max_len = 20 } },
  },
}

M.panels = { { id = "main", title = "Tidy names", kind = "dock" } }

M.checks = {
  {
    id = "untidy", title = "Part name is not tidy", category = "rig", severity = "info", fix = true,
    explanation = "Bone names in the game are lower case with underscores. Names with spaces or capitals are easy to mistype in other files.",
    hint = "Fix renames the part.",
  },
}

-- The rule itself ---------------------------------------------------------------------------

local function tidy(name)
  local base, tail = name:match("^(.-)( %[COL%])$")
  base, tail = base or name, tail or ""
  local level = base:match("_L[0-4]$") or ""
  base = base:sub(1, #base - #level):lower():gsub("^%s+", ""):gsub("%s+$", "")
  base = base:gsub("[^a-z0-9_]+", "_"):gsub("^_+", ""):gsub("_+$", "")
  if base == "" then base = "part" end
  return base .. level .. tail
end

local kinds = { bone = true, mesh = true, compound = true }

-- Every node with a problem. nodes() is paged: `next` is nil on the last page.
local function problems()
  local out, at = {}, 1
  while at do
    local page = scene.nodes({ offset = at, limit = 500 })
    for _, n in ipairs(page.items) do
      if kinds[n.kind] and n.parent and tidy(n.name) ~= n.name then out[#out + 1] = n end
    end
    at = page.next
  end
  return out
end

local function rename(id, name)
  -- two bones with one name would become one bone in the game (detail levels may share it)
  if not scene.node(id).level and scene.name_taken(name, id) then name = scene.unique_name(name) end
  scene.rename(id, name)
  return name
end

-- Commands ------------------------------------------------------------------------------------

function M.command(id, args, node)
  local list = node and { scene.node(node) } or problems()
  local count = 0
  for _, n in ipairs(list) do
    local name = args.prefix .. tidy(n.name)
    if name ~= n.name then
      rename(n.id, name)
      count = count + 1
    end
  end
  ui.notify(count == 0 and "Every name is tidy already." or count .. " renamed.")
end

-- Panel: the script returns what to show, Upfit draws it and reports what the user does ------

local picking = false

local function chosen(state)
  return state.list and state.list[1] and tonumber(state.list[1]) or nil
end

function M.panel(panel, state)
  local rows, seen = {}, false
  for _, n in ipairs(problems()) do
    rows[#rows + 1] = { id = n.id, label = n.name, detail = "-> " .. tidy(n.name), node = n.id }
    seen = seen or n.id == chosen(state)
  end
  local pick = chosen(state)
  if pick and not seen and pick < scene.info().nodes then
    -- a part picked in the view that has no problem can be renamed too
    rows[#rows + 1] = { id = pick, label = scene.node(pick).name, detail = "picked", node = pick }
  end
  return {
    widgets = {
      { type = "list", id = "list", label = "Names to tidy", items = rows, empty = "Every name is tidy." },
      { type = "text", id = "name", label = "New name", enabled = pick ~= nil },
      {
        type = "row", children = {
          { type = "button", id = "rename", text = "Rename", primary = true, enabled = pick ~= nil },
          { type = "button", id = "gather", text = "Move under 'to_check'", enabled = pick ~= nil },
          { type = "button", id = "pick", text = "Pick in the view", enabled = not picking },
        },
      },
    },
  }
end

local function choose(id)
  ui.set("list", { tostring(id) })
  ui.set("name", tidy(scene.node(id).name))
end

function M.event(panel, ev, state)
  if ev.kind == "opened" or ev.kind == "closed" then
    picking = false
  elseif ev.kind == "changed" and ev.id == "list" and ev.value[1] then
    choose(tonumber(ev.value[1]))
  elseif ev.kind == "picked" then
    picking = false
    choose(ev.node)
  elseif ev.kind == "pick_cancelled" then
    picking = false
  elseif ev.kind == "clicked" and ev.id == "pick" then
    picking = true
  elseif ev.kind == "clicked" and ev.id == "rename" then
    local id = chosen(state)
    scene.label("Rename " .. scene.node(id).name)
    rename(id, state.name or "")
    scene.select({ id })
    ui.set("list", nil)
  elseif ev.kind == "clicked" and ev.id == "gather" then
    -- two changes, still one undo step
    local group = scene.find("to_check") or scene.create_dummy({ name = "to_check" })
    scene.reparent(chosen(state), group)
  end
end

-- What the 3D view shows while the panel is open ---------------------------------------------

function M.viewport(panel, state)
  local out, id = { overlays = {} }, chosen(state)
  if picking then
    out.pick = { id = "part", kind = "node", prompt = "Click the part to rename", filter = { kinds = { "bone", "mesh", "compound" } } }
  end
  if id and id < scene.info().nodes then
    out.overlays = {
      { type = "ring", at = { node = id } },
      { type = "label", at = { node = id }, text = scene.node(id).name },
    }
  end
  return out
end

-- Findings and their one-click fix -------------------------------------------------------------

function M.findings()
  local out = {}
  for _, n in ipairs(problems()) do
    if #out == 500 then break end
    out[#out + 1] = {
      check = "untidy", message = "'" .. n.name .. "' would be tidier as '" .. tidy(n.name) .. "'", nodes = { n.id },
      fix = { label = "Rename to " .. tidy(n.name), action = "tidy", args = { node = n.id } },
    }
  end
  return out
end

function M.fix(action, args)
  rename(args.node, tidy(scene.node(args.node).name))
end

return M
