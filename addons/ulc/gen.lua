-- ULC add-on: ulc.lua generator, validator, preview states and importer mapping.
-- Our own code; key names follow the ULC docs and the names ULC's loader reads.

local G = {}

-- ------------------------------------------------------------------ helpers ---

local function int(v)
  return math.tointeger(v) or v
end

local function ints(t)
  if type(t) ~= "table" or #t == 0 then return "{}" end
  local p = {}
  for i, v in ipairs(t) do p[i] = tostring(int(v)) end
  return "{" .. table.concat(p, ", ") .. "}"
end

local function strs(t)
  if #t == 0 then return "{}" end
  local p = {}
  for i, v in ipairs(t) do p[i] = upfit.quote(v) end
  return "{" .. table.concat(p, ", ") .. "}"
end

local function num(x)
  local i = math.tointeger(x)
  if i then return tostring(i) end
  if x == math.floor(x) then return string.format("%d", math.floor(x)) end
  return tostring(x)
end

local function b(x) return x and "true" or "false" end

local function split_names(s)
  local out = {}
  for part in string.gmatch(s or "", "[^,%s]+") do out[#out + 1] = part end
  return out
end

local function list(t) if type(t) == "table" then return t end return {} end

local function names_of(ctx, d)
  local n = split_names(d.names)
  if #n == 0 then n = { ctx.model_name } end
  return n
end

local function pair(enable, disable)
  return "{enable = " .. ints(enable) .. ", disable = " .. ints(disable) .. "}"
end

-- ------------------------------------------------------------------- render ---

-- the config table, without `return`
local function block(ctx, d)
  local names = names_of(ctx, d)
  local o = {}
  local function w(s) o[#o + 1] = s end
  w("{")
  w("  names = " .. strs(names) .. ",")
  w("  steadyBurnConfig = {")
  w("    forceOn = " .. b(d.sb_force_on) .. ",")
  w("    useTime = " .. b(d.sb_use_time) .. ",")
  w("    disableWithLights = " .. b(d.sb_disable_with_lights) .. ",")
  w("    sbExtras = " .. ints(d.sb_extras) .. ",")
  w("  },")
  w("  parkConfig = {")
  w("    usePark = " .. b(d.use_park) .. ",")
  w("    useSync = " .. b(d.use_sync) .. ",")
  w("    syncWith = " .. strs(split_names(d.sync_with)) .. ",")
  w("    pExtras = " .. ints(d.park_extras) .. ",")
  w("    dExtras = " .. ints(d.drive_extras) .. ",")
  w("  },")
  w("  hornConfig = {")
  w("    useHorn = " .. b(d.use_horn) .. ",")
  w("    hornExtras = " .. ints(d.horn_extras) .. ",")
  w("    disableExtras = " .. ints(d.horn_disable_extras) .. ",")
  if d.horn_custom_delay then
    w("    hornPressDelay = " .. num(d.horn_press_delay or 0) .. ",")
    w("    hornReleaseDelay = " .. num(d.horn_release_delay or 0) .. ",")
  end
  w("  },")
  w("  brakeConfig = {")
  w("    useBrakes = " .. b(d.use_brakes) .. ",")
  w("    speedThreshold = " .. num(d.brake_speed or 3) .. ",")
  w("    brakeExtras = " .. ints(d.brake_extras) .. ",")
  w("    disableExtras = " .. ints(d.brake_disable_extras) .. ",")
  w("  },")
  w("  reverseConfig = {")
  w("    useReverse = " .. b(d.use_reverse) .. ",")
  w("    reverseExtras = " .. ints(d.reverse_extras) .. ",")
  w("    disableExtras = " .. ints(d.reverse_disable_extras) .. ",")
  w("  },")
  w("  signalConfig = {")
  w("    useSignals = " .. b(d.use_signals) .. ",")
  w("    left = " .. pair(d.left_on, d.left_off) .. ",")
  w("    right = " .. pair(d.right_on, d.right_off) .. ",")
  w("    hazard = " .. pair(d.hazard_on, d.hazard_off) .. ",")
  w("  },")
  w("  doorConfig = {")
  w("    useDoors = " .. b(d.use_doors) .. ",")
  w("    driverSide = " .. pair(d.driver_on, d.driver_off) .. ",")
  w("    passSide = " .. pair(d.pass_on, d.pass_off) .. ",")
  w("    trunk = " .. pair(d.trunk_on, d.trunk_off) .. ",")
  w("  },")
  w("  buttons = {")
  local stage_keys, en_keys, dis_keys = {}, {}, {}
  for i, bt in ipairs(list(d.buttons)) do
    if bt.extra == nil then
      w("    -- button " .. i .. " skipped: no extra chosen")
    else
      local line = "    {label = " .. upfit.quote(bt.label or "") .. ", key = " .. num(bt.key or 1)
        .. ", color = " .. upfit.quote(bt.color or "green") .. ", extra = " .. num(bt.extra)
        .. ", linkedExtras = " .. ints(bt.linked) .. ", oppositeExtras = " .. ints(bt.opposite)
        .. ", offExtras = " .. ints(bt.off)
      if #list(bt.required) > 0 then line = line .. ", requiredExtras = " .. ints(bt.required) end
      if bt.repair then line = line .. ", repair = true" end
      w(line .. "},")
      if bt.stage then stage_keys[#stage_keys + 1] = bt.key end
      if bt.default_on then en_keys[#en_keys + 1] = bt.key end
      if bt.default_off then dis_keys[#dis_keys + 1] = bt.key end
    end
  end
  w("  },")
  w("  stages = {")
  w("    useStages = " .. b(d.use_stages) .. ",")
  w("    stageKeys = " .. ints(stage_keys) .. ",")
  w("  },")
  w("  defaultStages = {")
  w("    useDefaults = " .. b(d.use_defaults) .. ",")
  w("    enableKeys = " .. ints(en_keys) .. ",")
  w("    disableKeys = " .. ints(dis_keys) .. ",")
  w("  },")
  w("}")
  return table.concat(o, "\n")
end

local function file(names, blocks)
  return table.concat({
    "-- ulc.lua for " .. table.concat(names, ", ") .. " - generated by Upfit (ULC add-on). Edit it in Upfit.",
    "-- Format: https://docs.dwnstr.com/ulc/configuration",
    "-- Server owners: add this resource's NAME to ExternalVehResources in ULC's config.lua.",
    "return " .. table.concat(blocks, ", "),
  }, "\n") .. "\n"
end

function G.render(ctx, d)
  return file(names_of(ctx, d), { block(ctx, d) })
end

-- One file for several cars: `return {...}, {...}`, one config per car (ULC loads them all).
function G.render_pack(cars)
  local all, blocks, owner, findings = {}, {}, {}, {}
  for _, c in ipairs(cars) do
    local d = c.data.ulc or {}
    for _, n in ipairs(names_of(c.ctx, d)) do
      local k = string.lower(n)
      if owner[k] and owner[k] ~= c.name then
        findings[#findings + 1] = { severity = "error", code = "ULC/P1", message = "the model name " .. n .. " is in the configs of " .. owner[k] .. " and " .. c.name }
      elseif not owner[k] then
        owner[k] = c.name
        all[#all + 1] = n
      end
    end
    blocks[#blocks + 1] = block(c.ctx, d)
  end
  return file(all, blocks), findings
end

-- ---------------------------------------------------------------- validate ---

-- every extra reference: { extra, where, field, item }
local function references(d)
  local refs = {}
  local function add(t, where, field, item)
    for _, e in ipairs(list(t)) do refs[#refs + 1] = { extra = int(e), where = where, field = field, item = item } end
  end
  for i, bt in ipairs(list(d.buttons)) do
    local tag = "button " .. i .. " (" .. tostring(bt.label or "") .. ")"
    if bt.extra ~= nil then refs[#refs + 1] = { extra = int(bt.extra), where = tag, field = "buttons", item = i - 1, primary = true } end
    add(bt.linked, tag .. " linked", "buttons", i - 1)
    add(bt.off, tag .. " off", "buttons", i - 1)
    add(bt.opposite, tag .. " opposite", "buttons", i - 1)
    add(bt.required, tag .. " required", "buttons", i - 1)
  end
  for _, f in ipairs({ "sb_extras", "park_extras", "drive_extras", "horn_extras", "horn_disable_extras",
                       "brake_extras", "brake_disable_extras", "reverse_extras", "reverse_disable_extras",
                       "left_on", "left_off", "right_on", "right_off", "hazard_on", "hazard_off",
                       "driver_on", "driver_off", "pass_on", "pass_off", "trunk_on", "trunk_off" }) do
    add(d[f], f, f, nil)
  end
  return refs
end

local function managed_set(d)
  local m = {}
  for _, r in ipairs(references(d)) do
    if not (r.where:find(" required$")) then m[r.extra] = true end
  end
  return m
end

local function finding(sev, code, msg, field, item)
  return { severity = sev, code = code, message = msg, form = "ulc", field = field, item = item }
end

local function siren_of(name)
  local n = string.match(string.lower(name), "^siren(%d+)$")
  if n and not n:match("^0") then return math.tointeger(tonumber(n)) end
  return nil
end

function G.validate(ctx, d)
  local out = {}
  local present = {}
  for _, e in ipairs(ctx.extras or {}) do present[e.number] = e end
  local refs = references(d)
  for _, r in ipairs(refs) do
    if not present[r.extra] then
      out[#out + 1] = finding("error", "ULC/E1", "extra " .. r.extra .. " used by " .. r.where .. " does not exist on the model", r.field, r.item)
    end
  end
  local keys, prim = {}, {}
  local buttons = list(d.buttons)
  for i, bt in ipairs(buttons) do
    if bt.key ~= nil then
      if keys[bt.key] then
        out[#out + 1] = finding("error", "ULC/E2", "numpad key " .. num(bt.key) .. " is used by buttons " .. keys[bt.key] .. " and " .. i, "buttons", i - 1)
      else keys[bt.key] = i end
    end
    if bt.extra ~= nil then
      if prim[bt.extra] then
        out[#out + 1] = finding("error", "ULC/E3", "extra " .. num(bt.extra) .. " is the primary extra of buttons " .. prim[bt.extra] .. " and " .. i, "buttons", i - 1)
      else prim[bt.extra] = i end
    else
      out[#out + 1] = finding("error", "ULC/E5", "button " .. i .. " has no extra", "buttons", i - 1)
    end
    local label = bt.label or ""
    local words, long = 0, false
    -- same word rule as ULC's own label check (%w+ words, max 3, max 5 characters each)
    for wd in string.gmatch(label, "%w+") do
      words = words + 1
      if #wd > 5 then long = true end
    end
    if words > 3 or long then
      out[#out + 1] = finding("warning", "ULC/W1", "label '" .. label .. "' exceeds 3 words of 5 characters; ULC warns and the HUD cuts it", "buttons", i - 1)
    end
  end
  local managed = managed_set(d)
  for i, bt in ipairs(buttons) do
    for _, e in ipairs(list(bt.required)) do
      if managed[int(e)] then
        out[#out + 1] = finding("error", "ULC/E4", "button " .. i .. " requires extra " .. num(e) .. ", which ULC itself controls (ULC rejects the config)", "buttons", i - 1)
      end
    end
  end
  local function needs(flag_on, lists, what, field)
    if not flag_on then return end
    for _, l in ipairs(lists) do if #list(l) > 0 then return end end
    out[#out + 1] = finding("warning", "ULC/W2", what .. " is enabled but no extras are set", field)
  end
  needs(d.sb_force_on or d.sb_use_time, { d.sb_extras }, "steady burn", "sb_extras")
  needs(d.use_park, { d.park_extras, d.drive_extras }, "park pattern", "park_extras")
  needs(d.use_brakes, { d.brake_extras }, "brake extras", "brake_extras")
  needs(d.use_horn, { d.horn_extras }, "horn extras", "horn_extras")
  needs(d.use_reverse, { d.reverse_extras }, "reverse extras", "reverse_extras")
  local stages = 0
  for _, bt in ipairs(buttons) do if bt.stage then stages = stages + 1 end end
  if d.use_stages and stages < 2 then
    out[#out + 1] = finding("warning", "ULC/W3", "stages are enabled but " .. stages .. " button(s) are marked as stage (needs 2 or more)", "use_stages")
  end
  if d.use_defaults then
    local any = false
    for _, bt in ipairs(buttons) do if bt.default_on or bt.default_off then any = true end end
    if not any then out[#out + 1] = finding("warning", "ULC/W4", "default stages are enabled but no button is marked default on/off", "use_defaults") end
  end
  if #buttons == 0 then
    out[#out + 1] = finding("warning", "ULC/W7", "no buttons: the ULC HUD stays hidden for this vehicle", "buttons")
  end
  local used = {}
  for _, r in ipairs(refs) do used[r.extra] = true end
  for _, e in ipairs(ctx.extras or {}) do
    if e.has_light and not used[e.number] then
      out[#out + 1] = finding("warning", "ULC/W5", "extra " .. e.number .. " (" .. e.bone .. ") carries lights but no ULC button or trigger uses it", nil)
    end
  end
  -- sirens must hang under an extra for ULC to switch them
  local parent = {}
  for _, n in ipairs(ctx.nodes or {}) do parent[n.name] = n.parent end
  local extra_bone = {}
  for _, e in ipairs(ctx.extras or {}) do extra_bone[e.bone] = true end
  local loose = {}
  for _, s in ipairs(ctx.sirens or {}) do
    if s.has_bone and #buttons > 0 then
      local p, inside, guard = parent["siren" .. s.number], false, 0
      while p and guard < 256 do
        if extra_bone[p] then inside = true break end
        p = parent[p]; guard = guard + 1
      end
      if not inside then loose[#loose + 1] = s.number end
    end
  end
  if #loose > 0 then
    out[#out + 1] = finding("warning", "ULC/W6", "sirens " .. table.concat(loose, ", ") .. " are not parented to an extra; ULC buttons cannot switch them", nil)
  end
  return out
end

-- ----------------------------------------------------------- preview states ---

local function sirens_under(ctx, on)
  local set, out = {}, {}
  for _, e in ipairs(ctx.extras or {}) do
    if on[e.number] then
      for _, c in ipairs(e.children or {}) do
        local s = siren_of(c)
        if s and not set[s] then set[s] = true; out[#out + 1] = s end
      end
    end
  end
  table.sort(out)
  return out
end

local function state(ctx, id, label, on_list, off_list, help)
  local on, on_out, off_out, seen = {}, {}, {}, {}
  for _, e in ipairs(on_list) do
    e = int(e)
    if not on[e] then on[e] = true; on_out[#on_out + 1] = e end
  end
  for _, e in ipairs(off_list) do
    e = int(e)
    if not on[e] and not seen[e] then seen[e] = true; off_out[#off_out + 1] = e end
  end
  return { id = id, label = label, extras_on = on_out, extras_off = off_out,
           sirens_lit = sirens_under(ctx, on), sirens_steady = {}, help = help or "" }
end

local function concat(...)
  local out = {}
  for _, t in ipairs({ ... }) do for _, v in ipairs(list(t)) do out[#out + 1] = v end end
  return out
end

function G.preview_states(ctx, d)
  local out = {}
  local all = {}
  for e in pairs(managed_set(d)) do all[#all + 1] = e end
  table.sort(all)
  out[#out + 1] = state(ctx, "off", "All off", {}, all, "Every ULC-managed extra off")
  for _, bt in ipairs(list(d.buttons)) do
    if bt.extra ~= nil then
      out[#out + 1] = state(ctx, "button_" .. num(bt.key), (bt.label or "") .. " (Num" .. num(bt.key) .. ")",
        concat({ bt.extra }, bt.linked), concat(bt.off, bt.opposite), "Button pressed from all-off")
    end
  end
  local function trig(flag_on, id, label, on, off)
    if flag_on and (#list(on) > 0 or #list(off) > 0) then out[#out + 1] = state(ctx, id, label, list(on), list(off)) end
  end
  trig(d.sb_force_on or d.sb_use_time, "steady", "Steady burn", d.sb_extras, {})
  trig(d.use_park, "park", "Parked", d.park_extras, d.drive_extras)
  trig(d.use_brakes, "brake", "Braking", d.brake_extras, d.brake_disable_extras)
  trig(d.use_horn, "horn", "Horn", d.horn_extras, d.horn_disable_extras)
  trig(d.use_reverse, "reverse", "Reversing", d.reverse_extras, d.reverse_disable_extras)
  trig(d.use_signals, "signal_left", "Left signal", d.left_on, d.left_off)
  trig(d.use_signals, "signal_right", "Right signal", d.right_on, d.right_off)
  trig(d.use_signals, "hazard", "Hazards", d.hazard_on, d.hazard_off)
  trig(d.use_doors, "door_driver", "Driver door open", d.driver_on, d.driver_off)
  trig(d.use_doors, "door_pass", "Passenger door open", d.pass_on, d.pass_off)
  trig(d.use_doors, "door_trunk", "Trunk open", d.trunk_on, d.trunk_off)
  return out
end

-- ------------------------------------------------------------ library parts ---

-- Settings that only make sense together with their extras lists.
local TRIGGERS = {
  { lists = { "sb_extras" }, with = { "sb_force_on", "sb_use_time", "sb_disable_with_lights" } },
  { lists = { "park_extras", "drive_extras" }, with = { "use_park", "use_sync" } },
  { lists = { "horn_extras", "horn_disable_extras" }, with = { "use_horn", "horn_custom_delay", "horn_press_delay", "horn_release_delay" } },
  { lists = { "brake_extras", "brake_disable_extras" }, with = { "use_brakes", "brake_speed" } },
  { lists = { "reverse_extras", "reverse_disable_extras" }, with = { "use_reverse" } },
  { lists = { "left_on", "left_off", "right_on", "right_off", "hazard_on", "hazard_off" }, with = { "use_signals" } },
  { lists = { "driver_on", "driver_off", "pass_on", "pass_off", "trunk_on", "trunk_off" }, with = { "use_doors" } },
}

-- What of the config belongs to a part: buttons of its extras, triggers that use them. The host
-- removes extras of other parts from the lists.
function G.part_data(d, part)
  local own = {}
  for _, e in ipairs(part.extras) do own[e] = true end
  local out, any = { buttons = {} }, false
  for _, bt in ipairs(list(d.buttons)) do
    if bt.extra and own[int(bt.extra)] then
      out.buttons[#out.buttons + 1], any = bt, true
      if bt.stage then out.use_stages = d.use_stages end
      if bt.default_on or bt.default_off then out.use_defaults = d.use_defaults end
    end
  end
  for _, t in ipairs(TRIGGERS) do
    local hit = false
    for _, l in ipairs(t.lists) do
      for _, e in ipairs(list(d[l])) do hit = hit or own[int(e)] end
    end
    if hit then
      any = true
      for _, l in ipairs(t.lists) do out[l] = d[l] end
      for _, f in ipairs(t.with) do out[f] = d[f] end
    end
  end
  return any and { ulc = out } or nil
end

function G.merge_part(form, mine, theirs)
  local r = upfit.merge_form(form, mine, theirs, { skip = { "buttons" } })
  local out = { data = { ulc = r.data }, filled = r.filled, conflicts = r.conflicts, skipped = {} }
  local function note(to, m) to[#to + 1] = { field = "buttons", message = m } end
  local rows, keys, extras = {}, {}, {}
  for i, bt in ipairs(list(mine.buttons)) do
    rows[i] = bt
    if bt.key then keys[int(bt.key)] = true end
    if bt.extra then extras[int(bt.extra)] = bt end
  end
  for _, bt in ipairs(list(theirs.buttons)) do
    local name = "Button '" .. tostring(bt.label or "") .. "'"
    local free = nil
    for k = 9, 1, -1 do if not keys[k] then free = k end end
    if not bt.extra then
      note(out.skipped, name .. ": its extra has no number in this project")
    elseif extras[int(bt.extra)] then
      note(out.conflicts, name .. ": kept your button '" .. tostring(extras[int(bt.extra)].label or "") .. "' for extra " .. num(bt.extra))
    elseif #rows >= 9 or not free then
      note(out.skipped, name .. " (extra " .. num(bt.extra) .. "): all 9 buttons are used")
    else
      local want, how = int(bt.key), ""
      if not want or keys[want] then
        bt.key = free
        if want then how = " instead of " .. num(want) .. ", which you use" end
      end
      keys[int(bt.key)], extras[int(bt.extra)] = true, bt
      rows[#rows + 1] = bt
      note(out.filled, name .. ": extra " .. num(bt.extra) .. ", key " .. num(bt.key) .. how)
    end
  end
  r.data.buttons = rows
  return out
end

-- ------------------------------------------------------------------ import ---

local function copy_ints(t)
  local out = {}
  for _, v in ipairs(list(t)) do out[#out + 1] = int(v) end
  return out
end

local function contains(t, v)
  for _, x in ipairs(list(t)) do if x == v then return true end end
  return false
end

function G.from_config(c)
  local d = {}
  local names = list(c.names)
  if type(c.name) == "string" and #names == 0 then names = { c.name } end -- deprecated single name
  d.names = table.concat(names, ", ")
  d.location = "root"
  local sb = list(c.steadyBurnConfig)
  d.sb_force_on = sb.forceOn == true
  d.sb_use_time = sb.useTime == true
  d.sb_disable_with_lights = sb.disableWithLights == true
  d.sb_extras = copy_ints(sb.sbExtras)
  local pk = list(c.parkConfig)
  d.use_park = pk.usePark == true
  d.use_sync = pk.useSync == true
  d.sync_with = table.concat(list(pk.syncWith), ", ")
  d.park_extras = copy_ints(pk.pExtras)
  d.drive_extras = copy_ints(pk.dExtras)
  local hn = list(c.hornConfig)
  d.use_horn = hn.useHorn == true
  d.horn_extras = copy_ints(hn.hornExtras)
  d.horn_disable_extras = copy_ints(hn.disableExtras)
  d.horn_custom_delay = hn.hornPressDelay ~= nil or hn.hornReleaseDelay ~= nil
  d.horn_press_delay = int(hn.hornPressDelay or 0)
  d.horn_release_delay = int(hn.hornReleaseDelay or 0)
  local br = list(c.brakeConfig)
  d.use_brakes = br.useBrakes == true
  d.brake_speed = br.speedThreshold or 3
  d.brake_extras = copy_ints(br.brakeExtras)
  d.brake_disable_extras = copy_ints(br.disableExtras)
  local rv = list(c.reverseConfig)
  d.use_reverse = rv.useReverse == true
  d.reverse_extras = copy_ints(rv.reverseExtras)
  d.reverse_disable_extras = copy_ints(rv.disableExtras)
  local sg = list(c.signalConfig)
  d.use_signals = sg.useSignals == true
  for _, k in ipairs({ "left", "right", "hazard" }) do
    local p = list(sg[k])
    d[k .. "_on"] = copy_ints(p.enable)
    d[k .. "_off"] = copy_ints(p.disable)
  end
  local dr = list(c.doorConfig)
  d.use_doors = dr.useDoors == true
  -- ULC's loader reads driverSide; the docs page spells it driveSide: accept both
  local drv = list(dr.driverSide or dr.driveSide)
  d.driver_on, d.driver_off = copy_ints(drv.enable), copy_ints(drv.disable)
  local ps = list(dr.passSide)
  d.pass_on, d.pass_off = copy_ints(ps.enable), copy_ints(ps.disable)
  local tr = list(dr.trunk)
  d.trunk_on, d.trunk_off = copy_ints(tr.enable), copy_ints(tr.disable)
  local st = list(c.stages)
  d.use_stages = st.useStages == true
  -- loader reads stageKeys; the Stages docs page shows stagesKeys: accept both
  local stage_keys = st.stageKeys or st.stagesKeys or {}
  local ds = list(c.defaultStages)
  d.use_defaults = ds.useDefaults == true
  d.buttons = {}
  for _, bt in ipairs(list(c.buttons)) do
    local key = int(bt.key)
    d.buttons[#d.buttons + 1] = {
      label = bt.label or "", key = key, extra = bt.extra and int(bt.extra) or nil, color = bt.color or "green",
      linked = copy_ints(bt.linkedExtras), off = copy_ints(bt.offExtras), opposite = copy_ints(bt.oppositeExtras),
      required = copy_ints(bt.requiredExtras), repair = bt.repair == true,
      stage = contains(stage_keys, key), default_on = contains(ds.enableKeys, key), default_off = contains(ds.disableKeys, key),
    }
  end
  return d
end

return G
