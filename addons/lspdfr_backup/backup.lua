-- Writers and checks. One writer serves both plugins; what differs is in PLUGINS.
-- A form becomes a list of units (B.units); every writer works on units.

local guide = require("guide")

local B = {}

-- ------------------------------------------------------------------ name tables --

local AREAS = {
  { id = "los_santos_city", name = "LosSantosCity" },
  { id = "los_santos_county", name = "LosSantosCounty" },
  { id = "blaine_county", name = "BlaineCounty" },
  { id = "north_yankton", name = "NorthYankton" },
  { id = "cayo_perico", name = "CayoPerico" },
}

-- Unit types. group = stock agency they go into; ub / pr = element name in the plugin's files;
-- duties = extra duties are possible (a dog takes the prisoner's seat: no transport for K9);
-- row_name = name of a unit from the list; crew = usual extra officers (nil = the form's numbers); role = AI of a plugin special unit
-- (nil = none is written).
local TYPES = {
  ["local"] = { group = "patrol", loadout = "Patrol Unit", ub = "LocalPatrol", pr = "LocalPatrol", officers = "police", role = "cop", duties = true, old = true },
  sheriff = { row_name = "Sheriff Unit", group = "patrol", loadout = "Patrol Unit", ub = "LocalPatrol", pr = "LocalPatrol", officers = "sheriff", role = "cop", duties = true, old = true },
  state = { row_name = "State Patrol Unit", group = "state", loadout = "Patrol Unit", ub = "StatePatrol", pr = "StatePatrol", officers = "highway", role = "cop", duties = true, old = true },
  female = { group = "patrol", loadout = "Female Patrol Unit", ub = "FemaleLocalPatrol", pr = "LocalFemalePatrol", officers = "police_f", role = "cop", duties = true, female = true },
  female_state = { group = "state", loadout = "Female Patrol Unit", ub = "FemaleStatePatrol", pr = "StateFemalePatrol", officers = "ranger_f", role = "cop", duties = true, female = true },
  k9 = { group = "patrol", loadout = "K9 Unit (no dog)", ub = "K9LocalPatrol", pr = "LocalK9Patrol", officers = "police", role = "cop", duties = true, k9 = true, crew = 0 },
  k9_state = { group = "state", loadout = "K9 Unit (no dog)", ub = "K9StatePatrol", pr = "StateK9Patrol", officers = "highway", role = "cop", duties = true, k9 = true, crew = 0 },
  swat = { group = "swat", loadout = "SWAT Unit", ub = "LocalSWAT", pr = "LocalSWAT", officers = "swat", role = "swat", swat = true, crew = 3 },
  noose = { row_name = "NOOSE Unit", group = "noose", loadout = "SWAT Unit", ub = "NooseSWAT", pr = "NooseSWAT", officers = "swat", role = "swat", swat = true, crew = 3 },
  air = { group = "air", loadout = "Air Unit", ub = "LocalAir", pr = "LocalAir", officers = "pilot", role = "cop", air = true, code3 = true, crew = 1 },
  noose_air = { row_name = "NOOSE Air Unit", group = "noose_air", loadout = "Air Unit", ub = "NooseAir", pr = "NooseAir", officers = "swat", role = "cop", air = true, code3 = true, crew = 3 },
  ems = { group = "ems", loadout = "Rescue Ambulance", ub = "Ambulance", pr = "Ambulance", officers = "medic", role = "medic", rescue = true, code3 = true, crew = 1 },
  fire = { group = "fire", loadout = "Fire Truck", ub = "FireTruck", pr = "FireDepartment", officers = "fire", role = "fire", rescue = true, code3 = true, crew = 1 },
  transport = { group = "patrol", loadout = "Transport Unit", ub = "PoliceTransport", pr = "PoliceTransport", officers = "police", transport = true, crew = 0 },
}

-- Stock agencies: one per backup type, as LSPDFR's own file has them. calls = element in backup.xml
local GROUPS = {
  patrol = { calls = "LocalPatrol", title = "Patrol", inventory = "default", ped_inventory = "patrol" },
  state = { calls = "StatePatrol", title = "State Patrol", inventory = "default", ped_inventory = "patrol" },
  swat = { calls = "LocalSWAT", title = "SWAT", inventory = "swat" },
  noose = { calls = "NooseSWAT", title = "NOOSE", inventory = "swat" },
  air = { calls = "LocalAir", title = "Air Support", inventory = "default" },
  noose_air = { calls = "NooseAir", title = "NOOSE Air Support", inventory = "default" },
  ems = { calls = "Ambulance", title = "EMS" },   -- LSPDFR's own EMS agency has no inventory
  fire = { calls = "Firetruck", title = "Fire" }, -- its fire agency names one that does not exist
}

local PLUGINS = {
  {
    id = "ub", key = "UltimateBackup", title = "Ultimate Backup", finding = "BAK/I1",
    folder = "plugins/LSPDFR/UltimateBackup", root = "UltimateBackup", set = "VehicleSet",
    set_attrs = {}, tail = {}, regions_tail = {}, lone_chance = nil,
    weapons = { "NonLethals", "HandGuns", "LongGuns" },
    roles = { cop = "cop", swat = "cop", medic = "medic", fire = "fireman" },
    yes = "True", no = "False", -- every flag is written
    flags = { code2 = "code2", code3 = "code3", pursuit = "pursuit", traffic_stop = "traffic_stop", felony_stop = "felony_stop" },
    cayo = false, indent = "\t", custom_path = { "VehicleSet" },
  },
  {
    id = "pr", key = "PolicingRedefined", title = "Policing Redefined", finding = "BAK/I2",
    folder = "plugins/LSPDFR/PolicingRedefined/Backup", root = "PolicingRedefined", set = "VehicleDivision",
    set_attrs = { { "spawn_distance", "250" }, { "chance", "100" } },
    -- every shipped division has all five lists; empty weapon lists = the plugin's defaults
    peds_first = true, lone_chance = 100, -- written even when there is nothing to choose from
    tail = { "LongGuns", "HandGuns", "NonLethals" }, regions_tail = { "CustomRegions" },
    weapons = { "LongGuns", "HandGuns", "NonLethals" },
    roles = { cop = "cop", swat = "swat", medic = "medic", fire = "firefighter" },
    yes = "true", no = nil, -- only the flags that are on are written
    flags = { code2 = "code_2", code3 = "code_3", pursuit = "pursuit", traffic_stop = "traffic_stop", felony_stop = "felony_stop" },
    cayo = true, indent = "  ", custom_path = { "VehicleDivisions", "VehicleDivision" },
    k9_flag = "has_k9",  -- its special units can have a dog
    no_air_special = true, -- its documentation rules out helicopters as special units
  },
}
local FLAG_ORDER = { "code2", "code3", "pursuit", "traffic_stop", "felony_stop" }

local OFFICERS = {
  police = { "s_m_y_cop_01", "s_f_y_cop_01" },
  sheriff = { "s_m_y_sheriff_01", "s_f_y_sheriff_01" },
  highway = { "s_m_y_hwaycop_01" },
  ranger = { "s_m_y_ranger_01", "s_f_y_ranger_01" },
  snow = { "s_m_m_snowcop_01" },
  police_f = { "s_f_y_cop_01" },
  sheriff_f = { "s_f_y_sheriff_01" },
  ranger_f = { "s_f_y_ranger_01" },
  swat = { "s_m_y_swat_01" },
  pilot = { "s_m_y_pilot_01" },
  medic = { "s_m_m_paramedic_01" },
  fire = { "s_m_y_fireman_01" },
}
local OLD_OFFICERS = { auto = true, police = true, sheriff = true, highway = true, ranger = true, snow = true, custom = true }
local FREEMODE = { mp_m_freemode_01 = true, mp_f_freemode_01 = true }
local KNOWN = { mp_m_freemode_01 = true, mp_f_freemode_01 = true, s_m_m_ciasec_01 = true, s_m_m_fibsec_01 = true, s_m_m_prisguard_01 = true, s_m_y_blackops_01 = true }
for _, l in pairs(OFFICERS) do for _, p in ipairs(l) do KNOWN[p] = true end end

-- Gear of the ready-made crews (vest, helmet). Stock counts from 0, the plugins from 1.
local GEAR = {
  s_m_y_swat_01 = { stock = { { "comp_tex_decl", "1" }, { "prop_head", "0" } }, plugin = { { "comp_decals", "1" }, { "tex_decals", "1" }, { "prop_hats", "1" } } },
  s_m_y_pilot_01 = { stock = { { "comp_accs", "1" }, { "comp_decl", "0" }, { "helmet", "true" } }, plugin = { { "comp_tasks", "2" }, { "prop_hats", "1" } } },
  s_m_m_paramedic_01 = { stock = { { "randomizeProps", "true" } }, plugin = {} },
  s_m_y_fireman_01 = { stock = { { "comp_uppr", "0" }, { "comp_lowr", "0" }, { "comp_accs", "0" }, { "randomizeProps", "true" } },
                       plugin = { { "comp_shirt", "2" }, { "comp_accessories", "3" }, { "prop_hats", "1" }, { "tex_hats", "1" } } },
}

local SWAT_WEAPONS = {
  NonLethals = { { "NonLethal", "WEAPON_STUNGUN" }, { "NonLethal", "WEAPON_NIGHTSTICK" } },
  HandGuns = { { "HandGun", "WEAPON_COMBATPISTOL", 100 } },
  LongGuns = { { "LongGun", "WEAPON_CARBINERIFLE", 75 }, { "LongGun", "WEAPON_PUMPSHOTGUN", 25 } },
}

-- Clothing slots: number = component / prop id of the game and of LSPDFR's outfits.xml, then the
-- plugins' name and EUP Menu's name. EUP's "Accessories" is not the plugins' comp_accessories.
local COMPS = {
  { 0, "face" }, { 1, "beard", "mask" }, { 2, "hair" }, { 3, "shirt", "upperskin" }, { 4, "pants", "pants" }, { 5, "hands", "parachute" },
  { 6, "shoes", "shoes" }, { 7, "eyes", "accessories" }, { 8, "accessories", "undercoat" }, { 9, "tasks", "armor" }, { 10, "decals", "decal" }, { 11, "shirtoverlay", "top" },
}
local PROPS = { { 0, "hats", "hat" }, { 1, "glasses", "glasses" }, { 2, "ears", "ear" }, { 6, "watches", "watch" } }
local SLOT = {} -- lower-case name -> { kind, table row }
for kind, list in pairs({ comp = COMPS, prop = PROPS }) do
  for _, s in ipairs(list) do
    SLOT[kind .. "_" .. s[2]] = { kind, s }
    if s[3] then SLOT[s[3]] = { kind, s } end
  end
end
-- wardrobe.ini and Ped settings that are no clothing
local IGNORED = { gender = true, category = true, category2 = true, category3 = true, chance = true, random_props = true, rain_outfit = true, snow_outfit = true }

-- ------------------------------------------------------------------ reading the form --

-- one line, without characters XML does not allow
local function clean(s)
  s = tostring(s or ""):gsub("%c+", " "):gsub("\239\191[\190\191]", "")
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function display_name(ctx, d)
  local n = clean(d.display_name)
  if n ~= "" then return n end
  local t = clean(ctx.package and ctx.package.title)
  return "Upfit - " .. (t ~= "" and t or ctx.model_name)
end

local function officers(d)
  local out, bad = {}, {}
  if d.officers ~= "custom" then
    local t = TYPES[d.unit_type] or TYPES["local"]
    return OFFICERS[d.officers] or OFFICERS[t.officers], bad
  end
  local seen = {}
  for w in tostring(d.officer_models or ""):gmatch("[^,;]+") do
    w = clean(w):lower()
    if w ~= "" and not seen[w] then
      seen[w] = true
      if w:match("^[%w_%-]+$") then out[#out + 1] = w else bad[#bad + 1] = w end
    end
  end
  return out, bad
end

local function areas(d, with_cayo)
  local out = {}
  for _, a in ipairs(AREAS) do
    if d[a.id] and (with_cayo or a.id ~= "cayo_perico") then out[#out + 1] = a.name end
  end
  return out
end

local function targets(d)
  local out = {}
  for _, p in ipairs(PLUGINS) do if d[p.id] then out[#out + 1] = p end end
  return out
end

local function valid_model(m)
  return type(m) == "string" and #m <= 64 and m:match("^[%w_][%w_%-]*$") ~= nil and not m:find("--", 1, true)
end

-- Clothing text -> { comp = { [slot name] = { n, texture } }, prop = ... }, count of parts, problem.
-- Reads EUP Menu lines (Top=49:1) and Ultimate Backup settings (comp_shirt="15" tex_shirt="2").
local function clothes(text)
  local out, tex, parts = { comp = {}, prop = {} }, {}, 0
  local twice
  -- section names of an .ini and the tags around Ultimate Backup's settings
  text = tostring(text or ""):gsub("%[[^%]\r\n]*%]", " "):gsub("<%s*[Pp]ed%s", " "):gsub(">[^<]*</%s*[Pp]ed%s*>", " ")
  local rest = text:gsub("([%a_][%w_]*)[ \t]*=[ \t]*([^%s,;>]+)", function(key, value)
    local k, v = key:lower(), value:gsub('["\']', "")
    if IGNORED[k] then
      if k == "gender" then out.gender = v:lower() end
      return " "
    end
    local n, t = v:match("^(%d+):(%d+)$")
    n = n or v:match("^(%d+)$")
    n, t = tonumber(n), tonumber(t)
    if not n or n > 9999 or (t or 0) > 999 then return " \1" .. key .. "=" .. value .. "\1 " end
    local slot = k:match("^tex_(.+)$")
    if slot and (SLOT["comp_" .. slot] or SLOT["prop_" .. slot]) then tex[slot] = n; return " " end
    local s = SLOT[k]
    if not s then return " \1" .. key .. "=" .. value .. "\1 " end
    twice = twice or (out[s[1]][s[2][2]] and key .. " (written twice: paste one outfit per row)")
    out[s[1]][s[2][2]] = { n, t or 1 }
    if s[1] == "comp" and n > 0 then parts = parts + 1 end
    return " "
  end)
  for slot, t in pairs(tex) do
    local e = out.comp[slot] or out.prop[slot]
    if e then e[2] = t end
  end
  local bad = rest:match("\1([^\1]+)\1") or clean(rest:gsub("[,;]", " "))
  return out, parts, bad ~= "" and bad:sub(1, 40) or twice or nil
end

local function uniforms(d)
  local out = {}
  for i, r in ipairs(d.uniforms or {}) do
    local c, parts, bad = clothes(r.clothes)
    out[i] = { index = i, name = clean(r.name), gender = r.gender or "male", weather = r.weather or "any", weight = math.max(1, math.tointeger(r.weight) or 50),
               clothes = c, parts = parts, bad = bad, outfit = clean(r.outfit) }
  end
  return out
end

-- Every unit of the form: { type, t, officers, name (LSPDFR) / title (plugins), cars = { { model, own, livery } }, pax, pax_chance }.
-- The first one is the form's own; list rows of the type "same" only add a car to it.
local function units(ctx, d)
  local t = TYPES[d.unit_type] or TYPES["local"]
  local usual = t.crew and d.usual_crew ~= false
  local first = { index = 1, type = d.unit_type, t = t, officers = d.officers, name = t.loadout, title = t.k9 and "K9 Unit" or t.loadout,
                  cars = { { model = ctx.model_name, own = true, livery = d.livery } },
                  pax = usual and t.crew or d.pax, pax_chance = usual and 100 or d.pax_chance }
  local out = { first }
  for i, r in ipairs(d.units or {}) do
    local m = clean(r.model):lower()
    local car = { model = m ~= "" and m or ctx.model_name, own = m == "" or m == ctx.model_name, livery = r.livery or 0, row = i }
    if car.own and car.livery == 0 then car.livery = d.livery end
    if (r.unit_type or "same") == "same" then
      first.cars[#first.cars + 1] = car
    else
      local rt = TYPES[r.unit_type] or TYPES["local"]
      local u = { index = #out + 1, row = i, type = r.unit_type, t = rt, officers = r.officers or "auto", cars = { car } }
      u.name = clean(r.name)
      u.title = u.name
      if u.name == "" then u.name, u.title = rt.row_name or rt.loadout, rt.k9 and "K9 Unit" or rt.row_name or rt.loadout end
      for _, o in ipairs(out) do
        if o.name == u.name then u.name, u.title = u.name .. " " .. u.index, u.title .. " " .. u.index; break end
      end
      local crew = r.crew or 0
      if crew > 0 then u.pax, u.pax_chance = crew - 1, 100
      elseif rt.crew then u.pax, u.pax_chance = rt.crew, 100
      else u.pax, u.pax_chance = d.pax, d.pax_chance end
      out[#out + 1] = u
    end
  end
  return out
end

-- Nothing of version 0.2 is used: files and README stay as 0.1 wrote them.
local function old_form(d)
  local t = TYPES[d.unit_type]
  return t ~= nil and t.old and OLD_OFFICERS[d.officers] and #(d.units or {}) == 0 and not d.transport and not d.ambient
end

local function carries_prisoners(u, d) return u.t.transport or (d.transport and u.t.duties and not u.t.k9) or false end

local function uses_uniforms(list)
  for _, u in ipairs(list) do if u.officers == "eup" then return true end end
  return false
end

-- ------------------------------------------------------------------ checks --

-- Problems that stop the export. `ranges`: also the number ranges, which the host reports itself
-- in the form.
local function errors(ctx, d, ranges)
  local out = {}
  local function add(code, field, msg, item) out[#out + 1] = { severity = "error", code = code, message = msg, form = "backup", field = field, item = item } end
  if not valid_model(ctx.model_name) then
    add("BAK/E1", nil, string.format("The model name \"%s\" cannot be used: set modelName in the Meta tab (letters, digits and _ only).", clean(ctx.model_name)))
  end
  local plugins = targets(d)
  if (#plugins > 0 or (d.stock and d.normal_calls)) and #areas(d, true) == 0 then
    add("BAK/E2", "los_santos_city", "Tick at least one area.")
  elseif d.ub and #areas(d, false) == 0 then
    add("BAK/E2", "los_santos_city", "Ultimate Backup has no Cayo Perico area: tick another area for it.")
  end
  if #plugins > 0 or d.stock then
    local list, bad = officers(d)
    if #bad > 0 then
      add("BAK/E3", "officer_models", string.format("\"%s\" is not a ped model name (letters, digits and _ only, separated by commas).", bad[1]))
    elseif #list == 0 then
      add("BAK/E3", "officer_models", "Own list is chosen but it has no officer model.")
    end
    local all = units(ctx, d)
    for _, u in ipairs(all) do
      local seen = {}
      for _, c in ipairs(u.cars) do
        if c.row and not valid_model(c.model) then
          add("BAK/E6", "units", string.format("\"%s\" is not a car model name (letters, digits and _ only, one per row).", c.model), c.row - 1)
        elseif c.row and seen[c.model] then
          add("BAK/E6", "units", string.format("%s is in the same unit twice: remove this row or choose another unit for it.", c.model), c.row - 1)
        end
        seen[c.model] = true
      end
    end
    if uses_uniforms(all) then
      local stock, plugin = 0, 0
      for _, r in ipairs(uniforms(d)) do
        if r.bad then
          add("BAK/E7", "uniforms", string.format("Uniform %d: \"%s\" is not understood. Use lines like Top=49:1 from EUP Menu, or comp_shirt=\"15\" from Ultimate Backup.", r.index, clean(r.bad)), r.index - 1)
        elseif r.clothes.gender and r.clothes.gender ~= r.gender then
          add("BAK/E7", "uniforms", string.format("Uniform %d: the pasted outfit is for \"%s\" but the row says %s. Clothing numbers differ between men and women.", r.index, clean(r.clothes.gender), r.gender), r.index - 1)
        elseif r.outfit ~= "" and not r.outfit:match("^[%w_%-]+$") and not r.outfit:match("^[%w_%-]+%.[%w_%-]+$") then
          add("BAK/E7", "uniforms", string.format("Uniform %d: write the LSPDFR outfit as name or name.variation, for example lspd_cop.m_base.", r.index), r.index - 1)
        elseif r.parts == 0 and r.outfit == "" then
          add("BAK/E7", "uniforms", string.format("Uniform %d has no clothing numbers. Paste an outfit from EUP Menu into it.", r.index), r.index - 1)
        end
        if r.weather == "any" then
          stock = stock + 1
          if r.parts > 0 or r.bad then plugin = plugin + 1 end -- unreadable is reported above
        end
      end
      if stock == 0 then
        add("BAK/E8", "uniforms", "Own uniforms are chosen, but there is none for normal weather. Add at least one row with the weather \"Normal\".")
      elseif #plugins > 0 and plugin == 0 then
        add("BAK/E8", "uniforms", "The plugins need clothing numbers: fill them in for at least one uniform for normal weather. They cannot read LSPDFR outfit names.")
      end
    end
  end
  local on = {}
  for _, n in ipairs(d.extras_on or {}) do on[n] = true end
  for _, n in ipairs(d.extras_off or {}) do
    if on[n] then add("BAK/E4", "extras_off", string.format("Extra %d is set to always on and always off.", n)) end
  end
  if ranges then
    if not TYPES[d.unit_type] then add("BAK/E5", "unit_type", "Choose a unit type.") end
    local function range(v, lo, hi, field, label, item)
      v = math.tointeger(v)
      if not v or v < lo or v > hi then add("BAK/E5", field, string.format("%s must be a whole number from %d to %d.", label, lo, hi), item) end
    end
    range(d.chance, 1, 100, "chance", "Share of calls")
    range(d.pax, 0, 7, "pax", "Extra officers")
    range(d.pax_chance, 0, 100, "pax_chance", "Chance of extra officers")
    range(d.livery, 0, 50, "livery", "Livery")
    for i, r in ipairs(d.units or {}) do
      range(r.crew or 0, 0, 8, "units", "People", i - 1)
      range(r.livery or 0, 0, 50, "units", "Livery", i - 1)
    end
    if d.use_color and not tostring(d.color):match("^#%x%x%x%x%x%x$") then add("BAK/E5", "color", "The paint colour must be #RRGGBB.") end
  end
  return out
end

-- Checks for what version 0.2 added.
local function unit_checks(ctx, d, plugins, add)
  local all, duty, transport, patrol, others = units(ctx, d), false, false, false, {}
  for _, u in ipairs(all) do patrol = patrol or (u.t.duties or false) end
  local has_node = {}
  for _, n in ipairs(ctx.nodes or {}) do has_node[n.name:lower()] = true end
  for _, u in ipairs(all) do
    local t, field, item = u.t, u.row and "units" or "unit_type", u.row and u.row - 1
    duty = duty or t.duties
    transport = transport or carries_prisoners(u, d)
    for _, c in ipairs(u.cars) do
      if c.own and ctx.seats and u.pax_chance > 0 and u.pax + 1 > ctx.seats then
        add("warning", "BAK/W22", u.row and "units" or "pax", string.format("%s has %d seats, but this unit can have %d people. Lower the number of officers.", ctx.model_name, ctx.seats, u.pax + 1), item)
      end
      if not c.own and not others[c.model] then others[c.model] = true; others[#others + 1] = c.model end
      if c.own and t.air and ctx.vehicle_class ~= "VC_HELICOPTER" then
        add("warning", "BAK/W13", field, "This unit flies, but the model is not a helicopter (its vehicleClass is not VC_HELICOPTER). A car cannot answer an air support call: choose another unit type, or name a helicopter in \"More cars and units\".", item)
      end
    end
    if t.k9 and d.stock then
      add("warning", "BAK/W11", field, "Stock LSPDFR has no K9 units: there the car comes as a patrol unit without a dog. The dog works with the two plugins only.", item)
    end
    if t.air and d.pr then
      add("warning", "BAK/W14", field, "Policing Redefined does not support helicopters as special units, so only the blocks for its normal air support are written. It also ignores extras on helicopters.", item)
    end
    if t.female and u.officers ~= "auto" and u.officers ~= "eup" and u.officers ~= "custom" and not u.officers:match("_f$") then
      add("warning", "BAK/W19", u.row and "units" or "officers", "A female unit is chosen, but these officers are not all women.", item)
    end
    if t.transport and d.stock and d.normal_calls and not patrol then
      add("warning", "BAK/W18", field, "LSPDFR's list of normal calls has no entry for prisoner transport, so \"Answer normal calls\" does nothing for a unit that only transports.", item)
    end
  end
  if d.transport and not transport then
    add("warning", "BAK/W17", "transport", "\"Also picks up prisoners\" is for patrol and female units (in a K9 car the dog has the seat). No such unit is set up, so it is left out.")
  end
  if d.ambient and not duty then
    add("warning", "BAK/W17", "ambient", "\"Patrols on its own\" is for patrol, K9 and female units. No such unit is set up, so it is left out.")
  end
  if d.ambient and duty then
    if not d.stock then
      add("warning", "BAK/W15", "ambient", "\"Patrols on its own\" exists in stock LSPDFR only; without that target it is ignored.")
    elseif not d.normal_calls then
      add("warning", "BAK/W15", "ambient", "The car will probably not patrol on its own yet: LSPDFR seems to pick patrols from the agencies listed for an area, and only \"Answer normal calls\" lists this one.")
    end
  end
  if transport then
    if not (has_node.seat_dside_r or has_node.seat_pside_r) then
      add("warning", "BAK/W16", "transport", "The model has no rear seats (seat_dside_r, seat_pside_r), so there is no place for a prisoner.")
    elseif all[1].t.duties and not all[1].t.k9 and d.pax > 1 and d.pax_chance > 0 then
      add("warning", "BAK/W16", "pax", "More than one extra officer takes the rear seats a prisoner needs. Set Extra officers to 0 or 1.")
    end
    if d.ub then add("info", "BAK/I5", "transport", "Ultimate Backup calls prisoner transport through the Stop The Ped plugin, which must be installed too.") end
  end
  if #others > 0 then
    add("info", "BAK/I4", "units", "Must be installed too, or LSPDFR can crash when it calls them: " .. table.concat(others, ", ") .. ".")
  end
  if uses_uniforms(all) then
    add("info", "BAK/I3", "uniforms", "The uniforms are not part of the package: the player needs the same EUP packs installed.")
    local rows, stock_only, weather = uniforms(d), nil, false
    for _, r in ipairs(rows) do
      if r.parts == 0 and r.outfit ~= "" then stock_only = stock_only or r.index end
      weather = weather or r.weather ~= "any"
      for _, u in ipairs(all) do
        if u.officers == "eup" and u.t.female and r.gender == "male" then
          add("warning", "BAK/W19", "uniforms", string.format("Uniform %d is for men, but it is used by a female unit.", r.index), r.index - 1)
          break
        end
      end
    end
    if stock_only and #plugins > 0 then
      add("warning", "BAK/W20", "uniforms", string.format("Uniform %d has only an LSPDFR outfit name. The plugins cannot read it, so it is left out of their blocks.", stock_only), stock_only - 1)
    end
    if weather and d.stock then
      add("warning", "BAK/W12", "uniforms", "Stock LSPDFR has no weather setting for officers: rain and snow uniforms are left out of its files.")
    end
  elseif #(d.uniforms or {}) > 0 then
    add("warning", "BAK/W21", "officers", "Uniforms are filled in but not used: set Officers to \"Own uniforms\".")
  end
end

function B.validate(ctx, d)
  local out = errors(ctx, d, false)
  local function add(sev, code, field, msg, item) out[#out + 1] = { severity = sev, code = code, message = msg, form = "backup", field = field, item = item } end
  local plugins = targets(d)
  if #plugins == 0 and not d.stock then
    add("warning", "BAK/W4", "stock", "Nothing is ticked, so no backup files are written.")
    return out
  end
  if d.normal_calls then
    if d.stock then
      add("warning", "BAK/W1", "normal_calls", "Untested: LSPDFR may use this car instead of the usual police in the ticked areas, not next to them. If normal backup stops coming, delete lspdfr/data/custom/backup_upfit_" .. ctx.model_name .. ".xml.")
    else
      add("warning", "BAK/W10", "normal_calls", "\"Answer normal calls\" needs the stock LSPDFR target; it is ignored.")
    end
  end
  if d.officers ~= "eup" then
    for _, p in ipairs((officers(d))) do
      if FREEMODE[p] then
        add("warning", "BAK/W3", "officer_models", p .. " in the own list gets no clothes: the officer would not wear a uniform. Set Officers to \"Own uniforms\" instead.")
      elseif not KNOWN[p] then
        add("warning", "BAK/W2", "officer_models", p .. " is not in Upfit's list of police peds. Check the spelling: a missing ped model stops the unit from spawning.")
      end
    end
  end
  if d.unit_type == "sheriff" and d.los_santos_city and not (d.los_santos_county or d.blaine_county) and (#plugins > 0 or d.normal_calls) then
    add("warning", "BAK/W8", "los_santos_city", "Sheriff is chosen but only the city is ticked; sheriffs normally cover Los Santos county and Blaine county.")
  end
  local have = {}
  for _, e in ipairs(ctx.extras or {}) do have[e.number] = true end
  for _, f in ipairs({ "extras_on", "extras_off" }) do
    for _, n in ipairs(d[f] or {}) do
      if not have[n] then add("warning", "BAK/W5", f, string.format("The model has no extra %d.", n)) end
      if n > 12 and #plugins > 0 then add("warning", "BAK/W6", f, string.format("The plugins only know extras 1 to 12: extra %d is left out of their blocks.", n)) end
    end
  end
  if d.ub and d.cayo_perico and #areas(d, false) > 0 then
    add("warning", "BAK/W7", "cayo_perico", "Ultimate Backup has no Cayo Perico area: it is left out of its block.")
  end
  if #plugins > 0 then
    local any = false
    for _, k in ipairs(FLAG_ORDER) do any = any or d[k] end
    if not any then add("warning", "BAK/W9", "code2", "The special unit appears in no menu: tick at least one response type.") end
  end
  unit_checks(ctx, d, plugins, add)
  for _, p in ipairs(plugins) do
    add("info", p.finding, p.id, p.title .. " needs one step by hand: paste a block into its XML file. backup_setup/README.txt in the package says where.")
  end
  return out
end

-- ------------------------------------------------------------------ writers --

local function el(name, attrs, kids) return { name = name, attrs = attrs or {}, kids = kids or {} } end
local function tx(name, text, attrs) return { name = name, attrs = attrs or {}, kids = {}, text = tostring(text) } end
local function append(to, from) for _, x in ipairs(from) do to[#to + 1] = x end return to end

-- Everything outside ASCII as a character reference, so a paste survives any file encoding.
local function ascii(text)
  return (text:gsub("[\194-\244][\128-\191]*", function(c) return string.format("&#x%X;", utf8.codepoint(c)) end))
end

local function vehicle_attrs(d, car, max_extra, yes, no)
  local a = {}
  if car.livery > 0 then a[#a + 1] = { "livery", tostring(car.livery) } end
  if not car.own then return a end -- extras are this model's
  local state = {}
  for _, n in ipairs(d.extras_on or {}) do state[n] = yes end
  for _, n in ipairs(d.extras_off or {}) do state[n] = no end
  for n = 1, max_extra do
    if state[n] then a[#a + 1] = { "extra_" .. n, state[n] } end
  end
  return a
end

-- equal whole shares that add up to `total`
local function shares(n, total)
  total = total or 100
  local out = {}
  for i = 1, n do out[i] = total // n + (i <= total % n and 1 or 0) end
  return out
end

-- whole shares in proportion to `weights` that add up to 100, none of them 0 (at most 24 rows)
local function weighted(weights)
  local sum, out, left = 0, {}, 100
  for _, w in ipairs(weights) do sum = sum + w end
  for i, w in ipairs(weights) do out[i] = math.max(1, 100 * w // sum); left = left - out[i] end
  while left ~= 0 do
    local best = 1
    for i, w in ipairs(weights) do
      if left > 0 and w * out[best] > weights[best] * out[i] or left < 0 and out[i] > out[best] then best = i end
    end
    local step = left > 0 and 1 or -1
    out[best], left = out[best] + step, left - step
  end
  return out
end

local MODEL = { male = "mp_m_freemode_01", female = "mp_f_freemode_01" }

-- the rows of one weather with their shares
local function uniform_pool(d, weather, keep)
  local rows, weights = {}, {}
  for _, r in ipairs(uniforms(d)) do
    if r.weather == weather and keep(r) then rows[#rows + 1] = r; weights[#weights + 1] = r.weight end
  end
  return rows, #rows > 0 and weighted(weights) or {}
end

local function variation_id(r) return (r.gender == "female" and "f_" or "m_") .. r.index end

-- ------------------------------------------------------------------ stock LSPDFR --

local function stock_peds(ctx, d, u)
  local inv = GROUPS[u.group].ped_inventory
  local function finish(a) if inv then a[#a + 1] = { "inventory", inv } end return a end
  local peds = {}
  if u.officers == "eup" then
    local rows, sh = uniform_pool(d, "any", function() return true end)
    for i, r in ipairs(rows) do
      local a = { { "chance", tostring(sh[i]) }, { "outfit", r.outfit ~= "" and r.outfit or "upfit_" .. ctx.model_name .. "." .. variation_id(r) } }
      if r.outfit == "" then a[#a + 1] = { "randomizeProps", "false" } end
      peds[i] = tx("Ped", MODEL[r.gender], finish(a))
    end
    return peds
  end
  local list = officers({ officers = u.officers, unit_type = u.type, officer_models = d.officer_models })
  local sh = shares(#list)
  for i, p in ipairs(list) do
    local a = { { "chance", tostring(sh[i]) } }
    if u.officers ~= "custom" and GEAR[p] then append(a, GEAR[p].stock) end
    peds[i] = tx("Ped", p, finish(a))
  end
  return peds
end

local function loadout(ctx, d, u, chance)
  local t, flags, cars = u.t, {}, {}
  if t.swat then flags[1] = "SWAT" end
  if carries_prisoners(u, d) then flags[#flags + 1] = "RespondsAsTransport" end
  if not t.transport then flags[#flags + 1] = "RespondsAsBackup" end
  if t.duties and d.ambient then flags[#flags + 1] = "SpawnsAmbiently" end
  for i, f in ipairs(flags) do flags[i] = tx("Flag", f) end
  for i, c in ipairs(u.cars) do cars[i] = tx("Vehicle", c.model, vehicle_attrs(d, c, 15, "true", "false")) end
  local lo = (u.pax_chance == 100) and 1 + u.pax or 1
  local hi = (u.pax_chance == 0) and 1 or 1 + u.pax
  return el("Loadout", chance and { { "chance", tostring(chance) } } or nil, {
    tx("Name", u.name),
    el("Vehicles", nil, cars),
    el("Peds", nil, stock_peds(ctx, d, u)),
    el("NumPeds", { { "min", tostring(lo) }, { "max", tostring(hi) } }),
    el("Flags", nil, flags),
  })
end

-- Agencies of the file: { group, id, name, units, backup = units that answer calls }.
-- A transport unit joins the patrol agency next to it, as in LSPDFR's own file.
local function agencies(ctx, d, all)
  local out, by = {}, {}
  local home = all[1].t.group
  for _, u in ipairs(all) do
    u.group = u.t.group
    if u.t.transport and (home == "state") then u.group = "state" end
    local a = by[u.group]
    if not a then
      local g = GROUPS[u.group]
      a = { group = u.group, calls = g.calls, units = {}, backup = 0,
            id = "upfit_" .. ctx.model_name .. (#out > 0 and "_" .. u.group or ""),
            name = display_name(ctx, d) .. (#out > 0 and " " .. g.title or "") }
      by[u.group] = a
      out[#out + 1] = a
    end
    a.units[#a.units + 1] = u
    if not u.t.transport then a.backup = a.backup + 1 end
  end
  return out
end

local function agency_xml(ctx, d, list)
  local short, kids = clean(d.short_name), {}
  for i, a in ipairs(list) do
    local g, n = GROUPS[a.group], 0
    local sh = shares(math.max(a.backup, 1))
    local k = {
      tx("Name", a.name),
      tx("ShortName", short ~= "" and short or "UPFIT"),
      tx("ScriptName", a.id),
    }
    if g.inventory then k[#k + 1] = tx("Inventory", g.inventory) end
    if i > 1 then k[#k + 1] = tx("Parent", list[1].id) end
    for _, u in ipairs(a.units) do
      local chance
      if not u.t.transport then n = n + 1; chance = a.backup > 1 and sh[n] or nil end
      k[#k + 1] = loadout(ctx, d, u, chance)
    end
    kids[i] = el("Agency", nil, k)
  end
  return ascii(upfit.xml_write(el("Agencies", nil, kids)))
end

-- nil when no unit answers a normal call
local function backup_xml(d, list)
  local types = {}
  for _, a in ipairs(list) do
    if a.backup > 0 then
      local kids = {}
      for i, r in ipairs(areas(d, true)) do kids[i] = el(r, nil, { tx("Agency", a.id) }) end
      types[#types + 1] = el(a.calls, nil, kids)
    end
  end
  return #types > 0 and upfit.xml_write(el("BackupUnits", nil, types)) or nil
end

-- Uniforms typed as numbers become an outfit of our own; the file counts from 0, the form from 1.
local function outfits_xml(ctx, d)
  local kids = {}
  for _, r in ipairs((uniform_pool(d, "any", function(r) return r.outfit == "" end))) do
    local function list(name, slots, worn)
      local out = {}
      for _, s in ipairs(slots) do
        local v = worn[s[2]]
        if v and v[1] > 0 then
          out[#out + 1] = el(name, { { "id", tostring(s[1]) }, { "drawable", tostring(v[1] - 1) }, { "texture", tostring(math.max(v[2] - 1, 0)) } })
        end
      end
      return out
    end
    local v = {
      tx("Name", r.name ~= "" and r.name or "Uniform " .. r.index),
      tx("ScriptName", variation_id(r)),
      tx("Gender", r.gender),
      el("Components", nil, list("Component", COMPS, r.clothes.comp)),
    }
    local props = list("Prop", PROPS, r.clothes.prop)
    if #props > 0 then v[#v + 1] = el("Props", nil, props) end
    kids[#kids + 1] = el("Variation", nil, v)
  end
  if #kids == 0 then return nil end
  return ascii(upfit.xml_write(el("Outfits", nil, { el("Outfit", nil, {
    tx("Name", display_name(ctx, d)), tx("ScriptName", "upfit_" .. ctx.model_name), el("Variations", nil, kids),
  }) })))
end

-- ------------------------------------------------------------------ plugin blocks --

-- the cars of a unit as <Vehicle> elements; `total` = their share together, nil = none written
local function plugin_vehicles(d, u, p, total, no_crew)
  local out, sh = {}, total and shares(#u.cars, total) or {}
  if not total and #u.cars > 1 then sh = shares(#u.cars) end
  for i, c in ipairs(u.cars) do
    local a = sh[i] and { { "chance", tostring(math.max(sh[i], 1)) } } or {}
    -- Ultimate Backup ignores passengers of ambulances and fire trucks
    if u.pax > 0 and u.pax_chance > 0 and not no_crew and not (u.t.rescue and p.id == "ub") then
      a[#a + 1] = { "pax", tostring(u.pax) }
      a[#a + 1] = { "pax_chance", tostring(u.pax_chance) }
    end
    if d.use_color and c.own then
      -- 32-bit ARGB as a signed number, opaque
      a[#a + 1] = { "color", string.format("%d", (0xFF000000 | tonumber(d.color:sub(2), 16)) - 0x100000000) }
    end
    out[i] = tx("Vehicle", c.model, append(a, vehicle_attrs(d, c, 12, p.yes, p.no or "false")))
  end
  return out
end

-- `nodes` between the Upfit comments, moved in by `depth` levels
local function block(ctx, p, u, nodes, depth)
  local mark = ctx.model_name .. (u.index > 1 and " unit " .. u.index or "")
  local text = ""
  for _, n in ipairs(nodes) do text = text .. upfit.xml_write(n, { declaration = false, indent = p.indent }) end
  text = string.format("<!-- Upfit: %s begin -->\r\n%s<!-- Upfit: %s end -->\r\n", mark, text, mark)
  local pad = p.indent:rep(depth)
  return ascii((text:gsub("[^\r\n]+", function(l) return pad .. l end)))
end

local function plugin_peds(d, u, p)
  local peds = {}
  if u.officers == "eup" then
    -- each weather has its own chances
    for _, w in ipairs({ "any", "rain", "snow" }) do
      local rows, sh = uniform_pool(d, w, function(r) return r.parts > 0 end)
      for i, r in ipairs(rows) do
        local a = { { "chance", tostring(sh[i]) } }
        if w ~= "any" then a[#a + 1] = { w .. "_outfit", p.yes } end
        a[#a + 1] = { "random_props", p.no or "false" }
        for _, k in ipairs({ { "comp", COMPS }, { "prop", PROPS } }) do
          for _, s in ipairs(k[2]) do
            local v = r.clothes[k[1]][s[2]]
            if v then
              a[#a + 1] = { k[1] .. "_" .. s[2], tostring(v[1]) }
              if v[1] > 0 and v[2] > 1 then a[#a + 1] = { "tex_" .. s[2], tostring(v[2]) } end
            end
          end
        end
        peds[#peds + 1] = tx("Ped", MODEL[r.gender]:upper(), a)
      end
    end
    return peds
  end
  local list = officers({ officers = u.officers, unit_type = u.type, officer_models = d.officer_models })
  local sh = shares(#list)
  for i, m in ipairs(list) do
    local a = (#list > 1 or p.lone_chance) and { { "chance", tostring(sh[i]) } } or {}
    if u.officers ~= "custom" and GEAR[m] then append(a, GEAR[m].plugin) end
    peds[i] = tx("Ped", m:upper(), a)
  end
  return peds
end

-- a complete VehicleSet / VehicleDivision; `chance` nil = the plugin's usual attributes
local function set(d, u, p, chance)
  local attrs = {}
  for _, a in ipairs(p.set_attrs) do
    if a[1] ~= "chance" or not chance then attrs[#attrs + 1] = a end
  end
  if chance then attrs[#attrs + 1] = { "chance", tostring(chance) } end
  if u.t.k9 then
    append(attrs, { { "k9_model", d.dog or "SHEPHERD" }, { "k9_tex_face", "1" }, { "k9_tex_shirt", "1" }, { "k9_tex_accessories", "1" } })
  end
  local vehicles = el("Vehicles", nil, plugin_vehicles(d, u, p, p.lone_chance))
  local peds = el("Peds", nil, plugin_peds(d, u, p))
  -- in the order of the shipped files
  local parts = p.peds_first and { peds, vehicles } or { vehicles, peds }
  if u.t.swat then
    for _, g in ipairs(p.weapons) do
      local w = {}
      for i, x in ipairs(SWAT_WEAPONS[g]) do w[i] = tx(x[1], x[2], x[3] and { { "chance", tostring(x[3]) } } or nil) end
      parts[#parts + 1] = el(g, nil, w)
    end
  else
    for _, t in ipairs(p.tail) do parts[#parts + 1] = el(t) end
  end
  return el(p.set, attrs, parts)
end

local function has_special(u, p)
  return u.t.role ~= nil and not (u.t.air and p.no_air_special) and not (u.t.k9 and not p.k9_flag)
end

local function special_unit(ctx, d, u, p)
  local name = display_name(ctx, d) .. (u.index > 1 and " " .. u.title or "")
  local attrs = { { "name", name }, { "role", p.roles[u.t.role] } }
  for _, k in ipairs(FLAG_ORDER) do
    local on = d[k]
    if u.t.code3 then on = k == "code3" end
    local v = on and p.yes or p.no
    if v then attrs[#attrs + 1] = { p.flags[k], v } end
  end
  if u.t.k9 then attrs[#attrs + 1] = { p.k9_flag, p.yes } end
  local kids = {}
  for _, a in ipairs(areas(d, p.cayo)) do kids[#kids + 1] = el(a, nil, { set(d, u, p) }) end
  for _, t in ipairs(p.regions_tail) do kids[#kids + 1] = el(t) end
  return el("SpecialUnit", attrs, kids)
end

function B.export(ctx, d)
  local bad = errors(ctx, d, true)
  if #bad > 0 then return {} end -- the findings say why; the host lists them with the package
  local files, plugins = {}, targets(d)
  if not d.stock and #plugins == 0 then return files end
  local function add(path, text) files[#files + 1] = { path = path, contents = text } end
  local all, old = units(ctx, d), old_form(d)
  local list = agencies(ctx, d, all)
  local custom = "gamefiles/lspdfr/data/custom/"
  local info = { model = ctx.model_name, name = display_name(ctx, d), stock = d.stock, normal = d.stock and d.normal_calls, chance = d.chance,
                 type = all[1].t.ub, plugins = {}, units = all, agencies = list, dog = d.dog }
  if d.stock then
    add(custom .. "agency_upfit_" .. ctx.model_name .. ".xml", agency_xml(ctx, d, list))
    local calls = d.normal_calls and backup_xml(d, list)
    if calls then add(custom .. "backup_upfit_" .. ctx.model_name .. ".xml", calls) end
    local clothes_file = uses_uniforms(all) and outfits_xml(ctx, d)
    if clothes_file then add(custom .. "outfits_upfit_" .. ctx.model_name .. ".xml", clothes_file) end
    info.normal, info.outfits = calls and true, clothes_file and true
  end
  info.eup, info.ambient = uses_uniforms(all), d.ambient
  for _, u in ipairs(all) do info.transport = info.transport or (carries_prisoners(u, d) and not u.t.transport) end
  for i, p in ipairs(plugins) do
    local entry = { def = p, areas = areas(d, p.cayo), units = {} }
    for _, u in ipairs(all) do
      -- .txt: opens in Notepad for copying and cannot be mistaken for a file to drop in
      local sub = u.index > 1 and string.format("unit_%d_%s/", u.index, u.type) or ""
      local dir = "backup_setup/" .. p.key .. "/" .. sub
      local e = { unit = u, dir = sub, element = u.t[p.id], special = has_special(u, p) }
      add(dir .. "1_vehicle_line.txt", block(ctx, p, u, plugin_vehicles(d, u, p, math.max(d.chance, #u.cars)), 5))
      if e.special then add(dir .. "2_special_unit.txt", block(ctx, p, u, { special_unit(ctx, d, u, p) }, 1)) end
      if not old then add(dir .. "3_own_set.txt", block(ctx, p, u, { set(d, u, p, d.chance) }, 3)) end
      if carries_prisoners(u, d) and not u.t.transport then
        e.transport = true
        add(dir .. "4_transport_line.txt", block(ctx, p, u, plugin_vehicles(d, u, p, math.max(d.chance, #u.cars), true), 5))
      end
      entry.units[#entry.units + 1] = e
    end
    info.plugins[i] = entry
  end
  add("backup_setup/README.txt", old and guide.text(info) or guide.units_text(info))
  return files
end

-- cars = { { name, ctx, data } }: the car with "whole_fleet" ticked takes the others in as rows of
-- its own list. nil = nobody asked for it, every car keeps its own files.
function B.export_fleet(cars)
  local lead, asked = nil, {}
  for _, c in ipairs(cars) do
    if (c.data.backup or {}).whole_fleet then
      lead = lead or c
      asked[#asked + 1] = c.name
    end
  end
  if not lead or #cars < 2 then return nil end
  local d, named, findings = {}, {}, {}
  for k, v in pairs(lead.data.backup) do d[k] = v end
  d.units = {}
  for _, r in ipairs(lead.data.backup.units or {}) do
    d.units[#d.units + 1] = r
    named[clean(r.model):lower()] = true
  end
  local function note(sev, code, msg) findings[#findings + 1] = { severity = sev, code = code, message = msg } end
  if #asked > 1 then
    note("warning", "BAK/W23", string.format("\"Take in all cars\" is ticked in %s. Only %s is used; its files hold all cars.", table.concat(asked, ", "), lead.name))
  end
  for _, c in ipairs(cars) do
    local o = c.data.backup or {}
    local writes = o.stock or #targets(o) > 0
    if c ~= lead and writes and not named[c.ctx.model_name] then
      -- the same kind of unit with the same officers is another car of that unit
      local same = o.unit_type == d.unit_type and o.officers == d.officers
      d.units[#d.units + 1] = { model = c.ctx.model_name, unit_type = same and "same" or o.unit_type, name = clean(o.display_name),
                                officers = o.officers == "custom" and "auto" or o.officers, crew = 0, livery = o.livery or 0 }
      if o.officers == "custom" and (not same or clean(o.officer_models) ~= clean(d.officer_models)) then
        note("warning", "BAK/W24", string.format("%s has its own officer list. The files for all cars cannot hold it, so it gets %s.", c.name, same and "the officers of " .. lead.name or "the usual officers of its unit type"))
      end
    end
  end
  for _, e in ipairs(errors(lead.ctx, d, true)) do note("error", e.code, e.message) end
  return { car = lead.name, files = B.export(lead.ctx, d), findings = findings }
end

return B
