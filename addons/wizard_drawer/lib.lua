-- Reading the model: the tree, which node is a part of its own, and the car's directions.
-- Everything about directions is in GTA axes (+X right, +Y front, +Z up), as joints are.

local scene = upfit.scene
local L = {}

-- The bone name the exporter makes of a node name: no [ ], no detail level ending, lower case.
function L.clean(name)
  local s = name:gsub("[%[%]]", ""):gsub("^%s+", ""):gsub("%s+$", "")
  s = s:gsub("[ _][Ll][0-4]$", ""):gsub("%s+$", "")
  return (s:lower():gsub(" ", "_"))
end

-- by[id], kids[id], order, bone[name] = the exporter's bone, real[id] = that bone by node.
-- What has no bone above it (ZModeler's "Options") is not part of the exported car.
function L.tree()
  local t = { by = {}, kids = {}, order = {}, bone = {}, real = {}, bones = scene.bones() }
  local at = 1
  while at do
    local page = scene.nodes({ offset = at, limit = 1000 })
    for _, n in ipairs(page.items) do
      t.by[n.id] = n
      t.order[#t.order + 1] = n
      if n.parent then
        t.kids[n.parent] = t.kids[n.parent] or {}
        table.insert(t.kids[n.parent], n.id)
      end
    end
    at = page.next
  end
  for _, b in ipairs(t.bones) do
    t.bone[b.name] = b
    if b.id then t.real[b.id] = b end
  end
  t.root = t.bones[1] and t.bones[1].id
  return t
end

function L.exported(t, id)
  while id do
    if t.real[id] then return true end
    id = t.by[id].parent
  end
  return false
end

-- A detail level, a collision shape and a compound's property entry stand for the part above them.
function L.part_of(t, id)
  while t.by[id].parent do
    local n, p = t.by[id], t.by[t.by[id].parent]
    local entry = p.kind == "compound" and n.kind == "bone" and not t.real[id] and not t.kids[id]
    if not (n.level == "COL" or (p.kind == "compound" and n.level) or entry) then break end
    id = n.parent
  end
  return id
end

function L.inside(t, id, top)
  while id do
    if id == top then return true end
    id = t.by[id].parent
  end
  return false
end

function L.each_below(t, id, f)
  f(t.by[id])
  for _, k in ipairs(t.kids[id] or {}) do L.each_below(t, k, f) end
end

function L.path(t, id)
  local names = {}
  while id and #names < 40 do
    table.insert(names, 1, t.by[id].name)
    id = t.by[id].parent
  end
  return table.concat(names, "/")
end

-- Model space (Y up, nose to -Z, mirrored) <-> GTA axes
function L.gta(v) return { -v[1], -v[3], v[2] } end
function L.model(g) return { -g[1], g[3], -g[2] } end

function L.joint(text)
  if not text then return nil end
  local kind, rest = "hinge", text
  if text:sub(1, 6) == "slide " then kind, rest = "slide", text:sub(7) end
  local axis, min, max = rest:match("^(%a),([^,]+),([^,]+)$")
  min, max = tonumber(min or ""), tonumber(max or "")
  if not min or not max then return nil end
  return { type = kind, axis = axis, min = min, max = max }
end

-- Where the bone's axis points: nearest car axis, its sign, degrees between them.
function L.snap(id, axis)
  local m = scene.node(id).world.matrix
  local col = ({ X = { 1, -1 }, Y = { 3, -1 }, Z = { 2, 1 } })[axis]
  local at = (col[1] - 1) * 4
  local g = L.gta({ m[at + 1] * col[2], m[at + 2] * col[2], m[at + 3] * col[2] })
  local len, best = math.sqrt(g[1] ^ 2 + g[2] ^ 2 + g[3] ^ 2), 1
  for i = 2, 3 do if math.abs(g[i]) > math.abs(g[best]) then best = i end end
  if len < 1e-9 then return axis, 1, 0 end
  local off = math.deg(math.acos(math.min(1, math.abs(g[best]) / len)))
  return ({ "X", "Y", "Z" })[best], g[best] < 0 and -1 or 1, off
end

-- Shortest text of a number: 50, 12.5, -0.35
function L.num(x, digits)
  local s = string.format("%." .. (digits or 3) .. "f", x)
  if s:find(".", 1, true) then s = s:gsub("0+$", ""):gsub("%.$", "") end
  return s == "-0" and "0" or s
end

function L.plural(n, one, many) return n .. " " .. (n == 1 and one or many or one .. "s") end

return L
