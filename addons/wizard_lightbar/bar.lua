-- What the wizard knows about a light bar: its lights, their order, numbers and directions, the roof,
-- and how all of it is written. No panel code here.
--
-- Numbering = the project's own rule (crates/upfit-library/src/siren_numbering.rs):
-- the car's left = driver side = +X in ZModeler space; default order driver side -> passenger side,
-- ties front first, then top first, compared in whole millimetres.

local scene = upfit.scene
local L = require("lib")
local F = require("flash")
local B = {}

B.MARK = "upfit.wizard_lightbar" -- node property: the choices made for a bar; "kept" = a light left as it is
B.ORDERS = {
  { value = "driver", label = "Driver side to passenger side (left to right)" },
  { value = "passenger", label = "Passenger side to driver side (right to left)" },
  { value = "front", label = "Front row, then back row" },
  { value = "back", label = "Back row, then front row" },
  { value = "clockwise", label = "Clockwise from front left (seen from above)" },
}
B.DEFAULTS = { order = "driver", tol = 1, left = "#FF0000", right = "#0000FF", keep = "part", size = "100" }

local function zm() return scene.info().space == "zmodeler" and 1 or -1 end
local function has(list, x) for _, v in ipairs(list) do if v == x then return true end end return false end

-- Marks --------------------------------------------------------------------------------------

function B.write_mark(o)
  return string.format("order=%s;tol=%s;left=%s;right=%s;keep=%s;size=%s", o.order, L.num(o.tol), o.left, o.right, o.keep, o.size)
end

function B.read_mark(text)
  local o = {}
  for k, v in pairs(B.DEFAULTS) do o[k] = v end
  for k, v in (text or ""):gmatch("(%w+)=([^;]*)") do o[k] = v end
  o.tol = tonumber(o.tol) or 1
  return o
end

-- Boxes --------------------------------------------------------------------------------------

local function middle(id)
  local b = scene.bounds(id)
  return b and b.center or scene.node(id).world.position, b
end

-- Box around the centres of the faces `any(min, max)` accepts, found by halving: scripts cannot read
-- vertex positions. Good to half a millimetre.
local function halve(any, b)
  local lo, hi = { b.min[1] - 0.001, b.min[2] - 0.001, b.min[3] - 0.001 }, { b.max[1] + 0.001, b.max[2] + 0.001, b.max[3] + 0.001 }
  for a = 1, 3 do
    local function edge(from, to, low)
      while math.abs(to - from) > 0.0005 do -- from: outside, to: inside
        local m = (from + to) / 2
        local x = low and { hi[1], hi[2], hi[3] } or { lo[1], lo[2], lo[3] }
        x[a] = m
        if any(low and lo or x, low and x or hi) then to = m else from = m end
      end
      return from -- the outer side: a flat lens must stay inside while the next axis is searched
    end
    local l, h = edge(lo[a], hi[a], true), edge(hi[a], lo[a], false)
    lo[a], hi[a] = l, h
  end
  return { min = lo, max = hi, center = { (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2, (lo[3] + hi[3]) / 2 } }
end

local cache = {}
function B.forget() cache = {} end

-- Lights ------------------------------------------------------------------------------------

-- The full-detail mesh of a part.
local function top_mesh(t, part)
  if t.by[part].triangles then return part end
  for _, k in ipairs(t.kids[part] or {}) do
    if t.by[k].triangles and t.by[k].level == "L0" then return k end
  end
end

local function lamp_subs(mesh, shaders)
  local out, others = {}, 0
  for _, x in ipairs(scene.mesh(mesh).submeshes) do
    if L.is_siren_shader(shaders[x.material]) then out[#out + 1] = x.index else others = others + 1 end
  end
  return out, others
end

local function lamp_faces(mesh, shaders)
  local out = {}
  for _, i in ipairs(lamp_subs(mesh, shaders)) do
    for _, f in ipairs(scene.faces(mesh, { submesh = i })) do out[#out + 1] = f end
  end
  return out
end

-- Light faces of one split group: picked faces, or everything connected to the picked one.
local function group_faces(mesh, g, lamps)
  local ok, out = {}, {}
  for _, f in ipairs(g.faces or scene.faces(mesh, { linked_to = g.seed })) do ok[f] = true end
  for _, f in ipairs(lamps) do if ok[f] then out[#out + 1] = f end end
  return out
end

local function set_of(list) local s = {} for _, f in ipairs(list) do s[f] = true end return s end

-- Lights and sirens of the bar. A unit = {key, id, name, siren = n?, part, mesh, others, group?, rest?,
-- center, box}. `splits[part]` = list of {seed =} / {faces =}. `quick` leaves out the boxes of lights.
function B.units(t, bar, splits, quick)
  local shaders, numbers, out, seen = L.shaders(), {}, {}, {}
  for _, s in ipairs(L.sirens(t)) do numbers[s.id] = s end
  local function lights(part)
    local mesh = top_mesh(t, part)
    if not mesh or scene.prop(part, B.MARK) == "kept" then return end
    local subs, others = lamp_subs(mesh, shaders)
    if #subs == 0 then return end
    local base = { id = part, part = part, mesh = mesh, name = t.by[part].name, others = others }
    local groups = splits and splits[part]
    if quick or not groups and others == 0 then
      local m = scene.mesh(mesh)
      base.key, base.box, base.center = tostring(part), m.bounds, m.bounds.center
      out[#out + 1] = base
      return
    end
    local lamps, all = lamp_faces(mesh, shaders), scene.mesh(mesh).bounds
    local function add(key, faces, extra)
      if #faces == 0 then return end
      local u = {}
      for k, v in pairs(base) do u[k] = v end
      for k, v in pairs(extra) do u[k] = v end
      u.key = part .. key
      local id = table.concat({ u.key, u.name, #lamps, #faces, faces[1], L.num(all.center[1]), L.num(all.center[2]), L.num(all.center[3]), L.num(all.size[3]) }, "|")
      if not cache[id] then
        local s = set_of(faces)
        cache[id] = halve(function(lo, hi)
          for _, f in ipairs(scene.faces(mesh, { min = lo, max = hi })) do if s[f] then return true end end
          return false
        end, all)
      end
      u.box, u.center = cache[id], cache[id].center
      out[#out + 1] = u
    end
    if not groups then return add("", lamps, {}) end
    local used = {}
    for i, g in ipairs(groups) do
      local f = group_faces(mesh, g, lamps)
      for _, x in ipairs(f) do used[x] = true end
      add("/" .. i, f, { group = g, name = base.name .. " lens " .. i })
    end
    local rest = {}
    for _, f in ipairs(lamps) do if not used[f] then rest[#rest + 1] = f end end
    add("/rest", rest, { rest = true, name = base.name .. " (rest)" })
  end
  local function walk(id, in_siren)
    local n = t.by[id]
    if not t.out[id] or n.level == "COL" then return end
    local s = numbers[id]
    if s then
      local c, b = middle(id)
      out[#out + 1] = { key = "s" .. id, id = id, name = n.name, siren = s.n, also = s.also, center = c, box = b or { min = c, max = c, center = c } }
    elseif not in_siren and n.triangles and (n.level == nil or n.level == "L0") then
      local part = L.part_of(t, id)
      if not seen[part] then
        seen[part] = true
        lights(part)
      end
    end
    for _, k in ipairs(t.kids[id] or {}) do walk(k, in_siren or s ~= nil) end
  end
  walk(bar, false)
  return out
end

-- Separate pieces of every light mesh with more than one. Error text when a mesh has too many.
function B.auto_split(t, bar, only)
  local shaders, splits, why = L.shaders(), {}, nil
  for _, u in ipairs(B.units(t, bar, nil, true)) do
    if not u.siren and (not only or u.part == only) then
      local lamps, done, groups = lamp_faces(u.mesh, shaders), {}, {}
      for _, f in ipairs(lamps) do
        if not done[f] then
          if #groups == 32 then
            why = u.name .. " has more than 32 separate pieces. Click its lenses one by one instead."
            groups = {}
            break
          end
          groups[#groups + 1] = { seed = f }
          for _, x in ipairs(scene.faces(u.mesh, { linked_to = f })) do done[x] = true end
        end
      end
      if #groups > 1 then splits[u.part] = groups end
    end
  end
  return splits, why
end

-- The light face at a picked point: adds a group to `splits`. Returns the part, or nil and why not.
function B.split_at(t, bar, splits, node, point)
  local part = L.part_of(t, node)
  if not L.inside(t, part, bar) then return nil, "That is not on the light bar." end
  local mesh, shaders = top_mesh(t, part), L.shaders()
  if not mesh then return nil, "That part has no lens." end
  local face, lamps = scene.face_at(mesh, point), lamp_faces(mesh, shaders)
  if not has(lamps, face) then return nil, "That face is not on a light material. Click a lens." end
  local groups = splits[part] or {}
  for _, g in ipairs(groups) do
    if has(group_faces(mesh, g, lamps), face) then return nil, "That lens is split off already." end
  end
  groups[#groups + 1] = { seed = face }
  splits[part] = groups
  return part
end

-- Order and direction --------------------------------------------------------------------------

local function mm(x) return math.floor(x * 1000 + 0.5) end

-- left (+ = driver side), front, up of a world point, in millimetres
local function veh(p, side) return mm(side * p[1]), mm(-p[3]), mm(p[2]) end

local function key_of(u, order, side, cl, cf)
  local l, f, h = veh(u.center, side)
  if order == "passenger" then return { l, -f, -h } end
  if order == "front" then return { -f, -l, -h } end
  if order == "back" then return { f, -l, -h } end
  if order == "clockwise" then
    local x, y = -(l - cl), f - cf
    local a = (math.abs(x) < 0.5 and math.abs(y) < 0.5) and 0 or (135 - math.deg(math.atan(y, x))) % 360
    return { math.floor(a * 100 + 0.5) % 36000, -h, 0 }
  end
  return { -l, -f, -h }
end

local function keys(units, order)
  local side, cl, cf, k = zm(), 0, 0, {}
  for _, u in ipairs(units) do
    local l, f = veh(u.center, side)
    cl, cf = cl + l / #units, cf + f / #units
  end
  for i, u in ipairs(units) do k[u] = key_of(u, order, side, cl, cf); k[u][4] = i end
  return k
end

function B.sort(units, order)
  local k = keys(units, order)
  table.sort(units, function(a, b)
    for i = 1, 4 do if k[a][i] ~= k[b][i] then return k[a][i] < k[b][i] end end
    return false
  end)
end

-- Are the numbers in this order? One centimetre (one degree) of slack, so that a tie is never a fault.
function B.in_order(units, order)
  local list = {}
  for _, u in ipairs(units) do if u.siren then list[#list + 1] = u end end
  local k = keys(list, order)
  table.sort(list, function(a, b) return a.siren < b.siren end)
  local slack = order == "clockwise" and 100 or 10
  for i = 2, #list do if k[list[i - 1]][1] - k[list[i]][1] > slack then return false, list[i - 1], list[i] end end
  return true
end

-- The side of the bar a lens sits on: the closest one. Two sides equally close (a corner): the way the
-- lens is thin. Front and back equally close (a lens as deep as the bar): the half it is in.
function B.side_of(u, bar)
  local side, lo, hi = zm(), u.box.min, u.box.max
  local function lat(b) local a, c = side * b.min[1], side * b.max[1]; return math.min(a, c), math.max(a, c) end
  local ul, uh = lat(u.box)
  local bl, bh = lat(bar)
  local z = math.min(math.abs(lo[3] - bar.min[3]), math.abs(bar.max[3] - hi[3]))
  local x = math.min(math.abs(ul - bl), math.abs(bh - uh))
  local along = z <= x
  if math.abs(z - x) < 0.015 then along = hi[3] - lo[3] <= uh - ul end
  if along then return (lo[3] + hi[3]) / 2 <= (bar.min[3] + bar.max[3]) / 2 + 0.001 and 0 or 180 end
  return (ul + uh) / 2 >= (bl + bh) / 2 and 90 or -90
end

-- Numbers ------------------------------------------------------------------------------------

-- Free siren numbers for this bar: its own count as free. -> set of used ones, limit, free count
function B.numbers(t, units)
  local ctx, own, used, free = scene.context(), {}, {}, 0
  local limit = ctx.siren_setting and ctx.siren_setting.limit or 20
  for _, u in ipairs(units or {}) do if u.siren then own[u.siren] = true end end
  for _, s in ipairs(L.sirens(t)) do if not own[s.n] then used[s.n] = true end end
  for k = 1, limit do
    if not used[k] and not own[k] and scene.name_taken("siren" .. k) then used[k] = true end
    if not used[k] then free = free + 1 end
  end
  return used, limit, free
end

-- Order, number and aim every light. o = {order, custom = {keys}?, aim = {key = yaw}, out = {key = true},
-- renumber, left, right}. -> {rows, count, free, limit, problem?}
function B.plan(t, bar, units, o)
  local p = { rows = {}, count = 0, new = 0, setting_new = L.setting() == nil }
  local box = scene.bounds(bar)
  if not box then p.problem = "This part has no geometry." return p end
  B.sort(units, o.order == "custom" and "driver" or o.order)
  if o.custom then
    local place = {}
    for i, k in ipairs(o.custom) do place[k] = i end
    for i, u in ipairs(units) do u.place = place[u.key] or 1000 + i end
    table.sort(units, function(a, b) return a.place < b.place end)
  end
  local keep = {}
  for _, u in ipairs(units) do
    if u.siren and (o.renumber == false) then keep[u.siren] = true end
    if u.also and #u.also > 0 then p.problem = "Two parts of the car are named siren" .. u.siren .. ". Rename one first." end
  end
  local used, limit, free = B.numbers(t, units)
  p.limit, p.free = limit, free
  local side, setting = zm(), L.setting()
  local k, step = 0, 0
  for _, u in ipairs(units) do
    p.rows[#p.rows + 1] = u
    if not (o.out and o.out[u.key]) or u.siren then
      step = step + 1
      u.step = step
      p.count = p.count + 1
      if keep[u.siren or 0] then
        u.n = u.siren
      else
        repeat k = k + 1 until not used[k] and not keep[k]
        u.n = k
      end
      if u.siren then
        local r = setting and setting.sirens[u.siren]
        u.yaw = r and L.norm(math.deg((r.flash or not r.rotate) and r.flashiness.delta or r.rotation.delta)) or 0
        u.dark = F.dark(r)
      else
        p.new = p.new + 1
        u.yaw = o.aim and o.aim[u.key] or B.side_of(u, box)
        u.colour = side * (u.center[1] - box.center[1]) >= -0.01 and o.left or o.right
      end
    end
  end
  if p.count > free then
    p.problem = string.format("This bar needs %d siren numbers, only %d of the %d are free. Nothing can be made. Leave lights out, free some numbers, or set the project's siren limit to 32 (needs the SirenSetting Limit Adjuster in the game).", p.count, free, limit)
  elseif setting and L.vanilla_id(setting) then
    p.problem = "The siren setting uses id " .. setting.id .. ", which belongs to the game's own cars. Give it a free id first (Preflight has a Fix for it)."
  end
  return p
end

-- Places ------------------------------------------------------------------------------------

function B.center_line()
  local c = scene.find("chassis")
  return c and scene.node(c).world.position[1] or 0
end

-- Meshes of the car body at full detail, without wheels and without the bar: list of {id, bounds}.
local function body(t, bar)
  local out = {}
  for _, n in ipairs(t.order) do
    if n.triangles and n.triangles > 0 and t.out[n.id] and (n.level == nil or n.level == "L0") and not (bar and L.inside(t, n.id, bar)) then
      local up, wheel = n.id, false
      while up do
        wheel = wheel or t.by[up].name:lower():find("wheel_", 1, true) ~= nil or t.by[up].level == "COL"
        up = t.by[up].parent
      end
      if not wheel then out[#out + 1] = { id = n.id, name = n.name, b = scene.mesh(n.id).bounds } end
    end
  end
  return out
end

-- Highest surface below (x, z): walk down by the distance to the closest face until it is touched.
local function drop(list, x, z)
  local near, y, low = {}, -math.huge, math.huge
  for _, m in ipairs(list) do
    local b = m.b
    if x >= b.min[1] and x <= b.max[1] and z >= b.min[3] and z <= b.max[3] then
      near[#near + 1] = m
      y, low = math.max(y, b.max[2] + 0.1), math.min(low, b.min[2])
    end
  end
  for _ = 1, 200 do
    if y < low or #near == 0 then return nil end
    local best, hit
    for _, m in ipairs(near) do
      if m.b.max[2] + 1e-4 >= (best and y - best or low) then
        local _, d = scene.face_at(m.id, { x, y, z })
        if d and (not best or d < best) then best, hit = d, m.name end
      end
    end
    if not best then return nil end
    if best < 5e-5 then return y, hit end
    y = y - best
  end
end

-- Where the bar goes. place = "roof" (centre of the roof), "pick" (o.pick = {x, y, z, node}) or "stay".
-- -> {x, z = middle of the bar, y = its underside, on = what it stands on}, or nil and why.
function B.target(t, bar, o)
  local side, line = zm(), B.center_line()
  if o.place == "stay" then
    local b = bar and scene.bounds(bar)
    if not b then return nil, "Pick the bar first." end
    return { x = b.center[1], y = b.min[2], z = b.center[3], stay = true }
  end
  local x, z, y, on
  if o.place == "pick" then
    if not o.pick then return nil, "Click the roof in the 3D view." end
    x, y, z, on = o.line and line or o.pick[1], o.pick[2], o.pick[3], o.pick.name
  end
  local id = table.concat({ "at", o.place, #t.order, tostring(bar), x and L.num(x) or "", z and L.num(z) or "", tostring(o.pick and o.pick.node) }, "|")
  if not cache[id] then
    local list = body(t, bar)
    if o.place == "roof" then
      local lo, hi = math.huge, -math.huge
      for _, m in ipairs(list) do lo, hi = math.min(lo, m.b.min[3]), math.max(hi, m.b.max[3]) end
      x, z = line, (lo + hi) / 2
    else
      -- the clicked part only, at the place the bar really gets
      local one = {}
      for _, m in ipairs(list) do if m.id == o.pick.node then one[1] = m end end
      list = one
    end
    local h, name = drop(list, x, z)
    cache[id] = { x = x, z = z, y = h or y, on = name or on }
  end
  local c = cache[id]
  if not c.y then return nil, "No roof was found above the middle of the car. Click the roof in the 3D view instead." end
  return {
    x = c.x + side * (o.side or 0) / 100, z = c.z - (o.front or 0) / 100, y = c.y + ((o.gap or 0) + (o.up or 0)) / 100,
    on = c.on, surface = c.y,
  }
end

-- Move the bar so that its box stands on the target.
function B.put(bar, to, flip)
  if flip then scene.rotate(bar, "y", 180, "world") end
  local b = scene.bounds(bar)
  if to.stay and not flip then return b end
  scene.move(bar, { to.x - b.center[1], to.y - b.min[2], to.z - b.center[3] }, "world")
  return scene.bounds(bar)
end

-- Lights of a bar turned around by 180 degrees about `c`, for the preview.
function B.turn(units, c)
  local function p(v) return { 2 * c[1] - v[1], v[2], 2 * c[3] - v[3] } end
  for _, u in ipairs(units) do
    local a, z = p(u.box.min), p(u.box.max)
    u.center = p(u.center)
    u.box = { min = { z[1], a[2], z[3] }, max = { a[1], z[2], a[3] }, center = u.center }
  end
end

-- The bar was turned around with the sirens it had: a siren stays straight and turns by delta.
function B.turn_sirens(t, bar)
  local setting, changed = L.setting(), false
  for _, s in ipairs(L.sirens(t)) do
    if L.inside(t, s.id, bar) then
      scene.rotate(s.id, "y", 180, "world")
      local r = setting and setting.sirens[s.n]
      if r then
        local m = (r.rotate and not r.flash) and r.rotation or r.flashiness
        m.delta = math.rad(L.norm(math.deg(m.delta) + 180))
        changed = true
      end
    end
  end
  if changed then scene.set_siren_setting(setting) end
end

function B.has_collision(t, bar)
  for _, n in ipairs(t.order) do
    if n.level == "COL" and L.inside(t, n.id, bar) then
      local up, siren = n.parent, false
      while up and up ~= bar do
        siren = siren or L.clean(t.by[up].name):find("^siren") ~= nil
        up = t.by[up].parent
      end
      if not siren then return true end
    end
  end
  return false
end

-- Doing it -----------------------------------------------------------------------------------

-- Give the bar's own sirens their new numbers. Everything that goes by the number moves along: the
-- detail level names, the siren glass, the rows of the siren setting.
local function renumber(t, rows, setting)
  local map, back, jobs = {}, {}, {}
  for _, u in ipairs(rows) do
    if u.siren and u.n ~= u.siren then map[u.siren], back[u.n] = u.n, u.siren end
  end
  if next(map) == nil then return 0 end
  for _, n in ipairs(t.order) do
    if t.out[n.id] then
      local pre, num, tail = n.name:match("^(%[?[Ss][Ii][Rr][Ee][Nn]_?[Gg][Ll][Aa][Ss][Ss]_?)(%d+)(.*)$")
      if not pre then pre, num, tail = n.name:match("^(%[?[Ss][Ii][Rr][Ee][Nn])(%d+)(.*)$") end
      local to = num and map[tonumber(num)]
      if to and (tail == "" or tail:find("^[%] _]")) then jobs[#jobs + 1] = { n.id, pre .. to .. tail } end
    end
  end
  for i, j in ipairs(jobs) do scene.rename(j[1], "upfit_number_" .. i) end
  for _, j in ipairs(jobs) do scene.rename(j[1], j[2]) end
  local old, spare, moved = {}, {}, 0
  for i, r in ipairs(setting.sirens) do old[i] = r end
  for n in pairs(back) do if not map[n] then spare[#spare + 1] = n end end
  table.sort(spare)
  local free = {}
  for n in pairs(map) do moved = moved + 1; if not back[n] then free[#free + 1] = n end end
  table.sort(free)
  for to, from in pairs(back) do
    if old[from] then
      while #setting.sirens < to do F.fill_row(setting, #setting.sirens + 1, 0, "#FF0000", 2, 1); setting.sirens[#setting.sirens].flashiness.sequencer = 0 end
      setting.sirens[to] = old[from]
    end
  end
  for i, n in ipairs(free) do if old[spare[i]] and setting.sirens[n] then setting.sirens[n] = old[spare[i]] end end
  return moved
end

local function levels(id)
  local n, out = scene.node(id), {}
  if n.mesh then return { { id = id, level = "L0" } } end
  for _, k in ipairs(n.children) do
    local c = scene.node(k)
    if c.mesh and c.level and c.level ~= "COL" then out[#out + 1] = { id = k, level = c.level } end
  end
  return out
end

local function near(b)
  local e = 0.015
  return { b.min[1] - e, b.min[2] - e, b.min[3] - e }, { b.max[1] + e, b.max[2] + e, b.max[3] + e }
end

-- Light faces of `u` in one detail level. Lower levels have other faces: those in the lens's box.
local function wanted(u, mesh, level, shaders, groups)
  local lamps = lamp_faces(mesh, shaders)
  if not (u.group or u.rest) then return lamps end
  local function of(g, box)
    if level == "L0" then return group_faces(mesh, g, lamps) end
    local lo, hi = near(box)
    local s, out = set_of(scene.faces(mesh, { min = lo, max = hi })), {}
    for _, f in ipairs(lamps) do if s[f] then out[#out + 1] = f end end
    return out
  end
  if u.group then return of(u.group, u.box) end
  local used, out = {}, {}
  for _, g in ipairs(groups) do for _, f in ipairs(of(g.group, g.box)) do used[f] = true end end
  for _, f in ipairs(lamps) do if not used[f] then out[#out + 1] = f end end
  return out
end

-- Take `faces` out of a mesh. false = that was all of it.
local function take(mesh, faces)
  if #faces == 0 then return true end
  if #faces == scene.mesh(mesh).triangles then return false end
  scene.delete(scene.detach(mesh, faces, { name = "upfit_siren_rest" }))
  return true
end

local function other_faces(mesh, keep)
  local s, out = set_of(keep), {}
  for _, f in ipairs(scene.faces(mesh)) do if not s[f] then out[#out + 1] = f end end
  return out
end

local function make(t, bar, rows, o, setting)
  local shaders, factor, zmx = L.shaders(), tonumber(o.size), zm()
  local parts, order, made = {}, {}, {}
  for _, u in ipairs(rows) do
    if not u.siren then
      if not parts[u.part] then parts[u.part] = { units = {}, all = {} }; order[#order + 1] = u.part end
      table.insert(parts[u.part].all, u)
      if u.n then table.insert(parts[u.part].units, u) end
    end
  end
  for _, part in ipairs(order) do
    local p, groups, gone = parts[part], {}, {}
    for _, u in ipairs(p.all) do if u.group then groups[#groups + 1] = u end end
    local whole = #p.all == 1 and p.all[1].others == 0 and part ~= bar and o.keep == "part" and not p.all[1].group
    for _, u in ipairs(p.units) do
      local id, name, yaw = part, "siren" .. u.n, math.rad(u.yaw)
      if whole then
        scene.rename(id, name)
      else
        local d = o.keep == "copy" and 0.002 or 0 -- outwards, so that the copy does not flicker in the light
        id = scene.duplicate(part, { name = name, children = false, offset = { zmx * math.sin(yaw) * d, 0, -math.cos(yaw) * d } })
      end
      if part == bar then scene.reparent(id, bar) end
      if scene.node(id).kind == "mesh" then id = scene.make_compound(id) end
      local kept, slot = 0, {}
      local from = levels(part)
      for i, k in ipairs(levels(id)) do
        slot[k.id] = true
        local keep = wanted(u, k.id, k.level, shaders, groups)
        if not whole and from[i] then
          gone[from[i].id] = gone[from[i].id] or {}
          for _, f in ipairs(keep) do gone[from[i].id][f] = true end
        end
        if #keep == 0 then
          scene.delete(k.id)
        else
          kept = kept + 1
          take(k.id, other_faces(k.id, keep))
        end
      end
      if kept == 0 then error("no light faces were left on " .. u.name) end
      if not whole then
        for _, k in ipairs(scene.node(id).children) do if not slot[k] then scene.delete(k) end end
      end
      F.finish(id, u.n, u.yaw, factor)
      F.fill_row(setting, u.n, yaw, u.colour, factor, u.step)
      made[#made + 1] = id
    end
    if #p.units == 0 or o.keep == "copy" then
      scene.set_prop(part, B.MARK, part ~= bar and "kept" or nil)
    elseif not whole then
      -- the lenses are sirens now: the housing keeps the rest
      local left = 0
      for _, k in ipairs(levels(part)) do
        local f = {}
        for x in pairs(gone[k.id] or {}) do f[#f + 1] = x end
        table.sort(f)
        if take(k.id, f) then left = left + 1 elseif k.id ~= part then scene.delete(k.id) end
      end
      local more = false
      for _, k in ipairs(t.kids[part] or {}) do more = more or not L.is_slot(t, k) and not L.is_entry(t, k) end
      if left == 0 and part ~= bar and not more then
        scene.delete(part)
      elseif #p.units < #p.all and part ~= bar then
        scene.set_prop(part, B.MARK, "kept")
      end
    end
  end
  return made
end

-- Number and make the lights of `plan`. -> made, renumbered
function B.lights(t, bar, plan, o)
  local setting = F.setting_or_new()
  local before, moved = L.setting(), renumber(t, plan.rows, setting)
  local touched = moved > 0 and before ~= nil
  for _, u in ipairs(plan.rows) do
    if u.siren and u.dark then
      local r = setting.sirens[u.n]
      if r and before then
        local m = (r.rotate and not r.flash) and r.rotation or r.flashiness
        m.sequencer = F.ALTERNATE[(u.step - 1) % 2 + 1]
      else
        local f = math.max(1, math.min(255, math.floor(1 / scene.node(u.id).world.scale[1] + 0.5)))
        F.fill_row(setting, u.n, 0, o.left, f, u.step)
      end
      touched = true
    end
  end
  -- the project's limit is checked by Upfit here: over it, the whole action is refused
  local top = 0
  for _, u in ipairs(plan.rows) do if u.n and not u.siren then top = math.max(top, u.n) end end
  if top > plan.limit then
    while #setting.sirens < top do F.fill_row(setting, #setting.sirens + 1, 0, o.left, 2, 1) end
    scene.set_siren_setting(setting)
  end
  local made = make(t, bar, plan.rows, o, setting)
  if #made > 0 or touched then scene.set_siren_setting(setting) end
  return made, moved
end

-- Bars of this car: marked by the wizard, or named like one. list of {id, name, mark?}
function B.bars(t)
  local out = {}
  for _, n in ipairs(t.order) do
    if t.out[n.id] and n.level == nil and n.kind ~= "layer" and n.kind ~= "group" and not L.is_entry(t, n.id) then
      local mark = scene.prop(n.id, B.MARK)
      if mark == "kept" then mark = nil end
      local inside = false
      for _, b in ipairs(out) do inside = inside or L.inside(t, n.id, b.id) end
      if not inside and (mark or L.clean(n.name):find("light_?bar")) then out[#out + 1] = { id = n.id, name = n.name, mark = mark } end
    end
  end
  return out
end

-- How far the bar's middle is from the centre line, in metres (+ = driver side). Sirens do not count:
-- they are shrunk.
function B.off_center(t, bar)
  local lo, hi = math.huge, -math.huge
  for _, m in ipairs(L.meshes(t, bar)) do
    local b = scene.mesh(m.id).bounds
    lo, hi = math.min(lo, b.min[1]), math.max(hi, b.max[1])
  end
  if lo > hi then
    local b = scene.bounds(bar)
    if not b then return 0 end
    lo, hi = b.min[1], b.max[1]
  end
  return zm() * ((lo + hi) / 2 - B.center_line())
end

return B
