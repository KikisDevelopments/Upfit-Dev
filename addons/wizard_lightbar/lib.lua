-- Copied unchanged from addons/tool_light_flash/lib.lua: an add-on cannot call another one yet.
-- A test keeps the copy equal to the source.
-- Shared by the siren and part tools (every tool folder that needs it carries the same copy; the test
-- `the_shared_file_is_the_same_everywhere` keeps the copies equal). Reading only.

local scene = upfit.scene
local L = {}

-- Shaders whose light the game switches: the ones a siren lens may use.
local SIREN_SHADERS = { vehicle_lightsemissive = true, vehicle_lightsemissive_siren = true, vehicle_track_siren = true }

function L.is_siren_shader(name) return name ~= nil and SIREN_SHADERS[name:lower()] == true end
function L.is_glass(name) return name ~= nil and name:lower():find("vehglass", 1, true) ~= nil end

-- The bone name the exporter makes of a node name: no [ ], no detail level ending, lower case.
function L.clean(name)
  local s = name:gsub("[%[%]]", ""):gsub("^%s+", ""):gsub("%s+$", "")
  s = s:gsub("[ _][Ll][0-4]$", ""):gsub("%s+$", "")
  return (s:lower():gsub(" ", "_"))
end

-- The whole tree once: by[id], kids[id], and `out[id]` = this node is part of the exported car
-- (ZModeler's "Options" alternatives are not).
function L.tree()
  local t = { by = {}, kids = {}, out = {}, order = {}, real = {} }
  local roots, at = {}, 1
  while at do
    local page = scene.nodes({ offset = at, limit = 1000 })
    for _, n in ipairs(page.items) do
      t.by[n.id] = n
      t.order[#t.order + 1] = n
      if n.parent then
        t.kids[n.parent] = t.kids[n.parent] or {}
        table.insert(t.kids[n.parent], n.id)
      else
        roots[#roots + 1] = n.id
      end
    end
    at = page.next
  end
  local function walk(id, ok)
    ok = ok and L.clean(t.by[id].name) ~= "options"
    t.out[id] = ok
    for _, k in ipairs(t.kids[id] or {}) do walk(k, ok) end
  end
  for _, r in ipairs(roots) do walk(r, true) end
  for _, b in ipairs(scene.bones()) do if b.id then t.real[b.id] = true end end
  return t
end

-- A compound part keeps a property entry, often named like the part (or like the one it was copied
-- from); it sits at the part's own point and is not a bone of its own.
function L.is_entry(t, id)
  local n = t.by[id]
  local p = n.parent and t.by[n.parent]
  if not p or p.kind ~= "compound" or n.kind ~= "bone" or n.level ~= nil or t.real[id] or t.kids[id] then return false end
  for i = 1, 3 do if math.abs(n.position[i] - p.position[i]) > 1e-4 then return false end end
  return true
end

-- Is `id` a detail level or the collision of a compound part?
function L.is_slot(t, id)
  local n = t.by[id]
  local p = n.parent and t.by[n.parent]
  return p ~= nil and p.kind == "compound" and n.level ~= nil
end

-- The part a picked node belongs to: a detail level stands for its part.
function L.part_of(t, id)
  while t.by[id].parent and (L.is_slot(t, id) or t.by[id].level == "COL" or L.is_entry(t, id)) do id = t.by[id].parent end
  return id
end

function L.inside(t, id, top)
  while id do
    if id == top then return true end
    id = t.by[id].parent
  end
  return false
end

function L.siren_number(name)
  local n = L.clean(name):match("^siren(%d+)$")
  n = n and tonumber(n)
  return n and n >= 1 and n <= 255 and n or nil
end

-- Every siren of the exported car: list of {n =, id =, also = {other parts with the same name}}.
function L.sirens(t)
  local found, list = {}, {}
  for pass = 1, 2 do
    for _, x in ipairs(t.order) do
      local n = t.out[x.id] and L.siren_number(x.name)
      if n and x.kind ~= "group" and x.kind ~= "layer" then
        local p = x.parent and t.by[x.parent]
        local first = x.level == nil and not L.is_entry(t, x.id)
        local loose = pass == 2 and x.level == "L0" and not (p and p.kind == "compound") and not found[n]
        if (pass == 1 and first) or loose then
          if found[n] then
            table.insert(found[n].also, x.id)
          else
            found[n] = { n = n, id = x.id, also = {} }
            list[#list + 1] = found[n]
          end
        end
      end
    end
  end
  table.sort(list, function(a, b) return a.n < b.n end)
  return list
end

-- Sirens the user means: those selected (or holding / inside the selection), else all of them.
function L.chosen(t, sirens, sel)
  if #sel == 0 then return sirens, false end
  local out = {}
  for _, s in ipairs(sirens) do
    for _, id in ipairs(sel) do
      if t.by[id] and (L.inside(t, id, s.id) or (L.inside(t, s.id, id) and t.by[id].kind ~= "layer")) then
        out[#out + 1] = s
        break
      end
    end
  end
  if #out == 0 then return sirens, false end
  return out, true
end

-- shader of every material by id
function L.shaders()
  local out, at = {}, 1
  while at do
    local page = scene.materials({ offset = at, limit = 1000 })
    for _, m in ipairs(page.items) do out[m.id] = m.shader or "" end
    at = page.next
  end
  return out
end

-- Drawn meshes of a part (all detail levels, no collision), not those of another siren inside it.
function L.meshes(t, id)
  local out = {}
  local function walk(x)
    local n = t.by[x]
    if n.level == "COL" or not t.out[x] then return end
    if x ~= id and n.level == nil and L.siren_number(n.name) and L.siren_number(n.name) ~= L.siren_number(t.by[id].name) then return end
    if n.triangles then out[#out + 1] = n end
    for _, k in ipairs(t.kids[x] or {}) do walk(k) end
  end
  walk(id)
  return out
end

function L.setting() return scene.context().siren_setting_full end

-- A setting with one of the game's own ids belongs to vanilla cars (0 = Upfit picks a free one).
function L.vanilla_id(setting)
  if setting.id == 0 then return false end
  for _, v in ipairs(upfit.vanilla_sirens()) do if v.id == setting.id then return true end end
  return false
end

-- Directions -------------------------------------------------------------------------------

function L.norm(deg)
  deg = deg % 360
  if deg > 180 then deg = deg - 360 end
  return deg
end

L.compass = {
  { value = "front", label = "Front", yaw = 0 },
  { value = "front_left", label = "Front left", yaw = 45 },
  { value = "left", label = "Left (driver side)", yaw = 90 },
  { value = "back_left", label = "Back left", yaw = 135 },
  { value = "back", label = "Back", yaw = 180 },
  { value = "back_right", label = "Back right", yaw = -135 },
  { value = "right", label = "Right (passenger side)", yaw = -90 },
  { value = "front_right", label = "Front right", yaw = -45 },
}

function L.yaw_of(value)
  for _, c in ipairs(L.compass) do if c.value == value then return c.yaw end end
end

-- "Back", or "12 deg" when it is none of the eight
function L.direction(deg)
  deg = L.norm(deg)
  for _, c in ipairs(L.compass) do
    if math.abs(L.norm(c.yaw - deg)) < 0.5 then return (c.label:gsub(" %(.*", "")) end
  end
  return string.format("%.0f°", deg)
end

function L.options(first)
  local out = {}
  if first then out[1] = first end
  for _, c in ipairs(L.compass) do out[#out + 1] = { value = c.value, label = c.label } end
  return out
end

-- Shortest text of a number: 3.1416, 100, 0.01
function L.num(x)
  local s = string.format("%.4f", x):gsub("0+$", ""):gsub("%.$", "")
  return s == "-0" and "0" or s
end

function L.hex(argb) return string.format("#%06X", argb & 0xFFFFFF) end

function L.plural(n, one, many) return n .. " " .. (n == 1 and one or many or one .. "s") end

return L
