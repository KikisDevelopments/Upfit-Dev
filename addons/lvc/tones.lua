-- Stock tone table of LVC v3.2.x, the form turned into a plain table, and the checks.

local T = {}

T.MAX_CUSTOM = 8
-- how many audio banks LVC's documentation says can be loaded at once (for the whole server)
T.MAX_BANKS = 7

T.STOCK = {
  { name = "Airhorn", string = "SIRENS_AIRHORN" },
  { name = "Wail", string = "VEHICLES_HORNS_SIREN_1" },
  { name = "Yelp", string = "VEHICLES_HORNS_SIREN_2" },
  { name = "Priority", string = "VEHICLES_HORNS_POLICE_WARNING" },
  { name = "CustomA", string = "RESIDENT_VEHICLES_SIREN_WAIL_01" },
  { name = "CustomB", string = "RESIDENT_VEHICLES_SIREN_WAIL_02" },
  { name = "CustomC", string = "RESIDENT_VEHICLES_SIREN_WAIL_03" },
  { name = "CustomD", string = "RESIDENT_VEHICLES_SIREN_QUICK_01" },
  { name = "CustomE", string = "RESIDENT_VEHICLES_SIREN_QUICK_02" },
  { name = "CustomF", string = "RESIDENT_VEHICLES_SIREN_QUICK_03" },
  { name = "Powercall", string = "VEHICLES_HORNS_AMBULANCE_WARNING" },
  { name = "Fire Horn", string = "VEHICLES_HORNS_FIRETRUCK_WARNING" },
  { name = "Fire Yelp", string = "RESIDENT_VEHICLES_SIREN_FIRETRUCK_WAIL_01" },
  { name = "Fire Wail", string = "RESIDENT_VEHICLES_SIREN_FIRETRUCK_QUICK_01" },
}

local function clean(s)
  s = tostring(s or ""):gsub("[\0-\31\127]", " ")
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

-- The key LVC compares with: the game hands scripts at most 11 characters, and an underscore
-- is reported to arrive as a space (LVC issue 84).
function T.key_of(game_name)
  return (game_name:sub(1, 11):gsub("_", " "))
end

-- Entries LVC would also accept for this car: digits at the end as #, then all digits as #.
local function wildcards(key)
  local lead = key:match("%d*%a+")
  if not lead or not key:find("%d") then return {} end
  local rest = key:gsub(lead, "")
  local ending = lead .. rest:gsub("%d+", "#")
  local all = key:gsub("%d+", "#")
  local out = {}
  if ending ~= key then out[1] = ending end
  if all ~= ending then out[#out + 1] = all end
  return out
end

-- "c2" -> custom row 2, "4" -> stock tone 4
local function pick(v, custom)
  local c = tostring(v or ""):match("^c(%d+)$")
  if c then return { custom = custom[tonumber(c)], row = tonumber(c) } end
  local n = math.tointeger(tonumber(v))
  return { stock = n and T.STOCK[n] and n or nil }
end

function T.resolve(ctx, d)
  local id = ctx.identity or {}
  local typed, own = clean(d.game_name), clean(id.game_name)
  local car = {
    model = clean(ctx.model_name),
    class = id.vehicle_class or ctx.vehicle_class or "",
    game_name = typed ~= "" and typed or own,
    differs = typed ~= "" and own ~= "" and typed ~= own and own or nil,
    no_meta = id.from_template == true and typed == "" and not (ctx.package and ctx.package.name),
    custom = {},
  }
  car.key = T.key_of(car.game_name)
  car.wildcards = wildcards(car.key)
  for i, r in ipairs(d.custom or {}) do
    -- packs document the bank as it looks inside Lua quotes, with a doubled backslash
    local bank = clean(r.bank):gsub("\\+", "\\")
    local c = { name = clean(r.name), string = clean(r.string), ref = clean(r.ref), bank = bank }
    if c.name == "" then c.name = c.string end
    car.custom[i] = c
  end
  car.list = { pick(d.horn or "1", car.custom) }
  for _, r in ipairs(d.main or {}) do car.list[#car.list + 1] = pick(r.tone, car.custom) end
  -- custom tones in use, in the order they appear in the list
  car.used, car.banks = {}, {}
  local seen_tone, seen_bank = {}, {}
  for _, t in ipairs(car.list) do
    local c = t.custom
    if c and not seen_tone[c] then
      seen_tone[c] = true
      car.used[#car.used + 1] = c
      if c.bank ~= "" and not seen_bank[c.bank] then
        seen_bank[c.bank] = true
        car.banks[#car.banks + 1] = c.bank
      end
    end
  end
  return car
end

function T.validate(car)
  local out = {}
  local function add(severity, code, field, message, item)
    out[#out + 1] = { severity = severity, code = "LVC/" .. code, message = message, form = "lvc", field = field, item = item }
  end
  local g = car.game_name
  if g == "" then
    add("error", "E1", "game_name", "LVC needs the car's gameName. Copy it exactly from vehicles.meta (Meta tab). Nothing is written until then.")
  else
    if g:find("[^%w _]") then
      add("error", "E2", "game_name", "The gameName '" .. g .. "' may only have letters, digits and spaces. Nothing is written until then.")
    elseif not car.key:find("%a") then
      add("error", "E3", "game_name", "The gameName '" .. g .. "' has no letter in its first 11 characters. LVC stops with an error on such a name.")
    elseif car.key == "DEFAULT" then
      add("error", "E4", "game_name", "'DEFAULT' is LVC's entry for all other cars. Give the car its own gameName.")
    end
    if #g > 11 then
      add("warning", "W1", "game_name", "The gameName '" .. g .. "' is longer than 11 characters. LVC only sees '" .. g:sub(1, 11) .. "', so no other car may start the same way.")
    end
    if g:find("_", 1, true) then
      add("warning", "W2", "game_name", "The gameName '" .. g .. "' has an underscore. LVC's author reports that the game turns it into a space, so the entry is written as '" .. car.key .. "'. A name without underscores is safer.")
    end
    if car.differs then
      add("warning", "W3", "game_name", "The project's gameName is '" .. car.differs .. "', not '" .. g .. "'. Empty the field to use the project's.")
    end
  end
  if car.no_meta then
    add("warning", "W9", "game_name", "The project has no vehicles.meta yet, so the gameName is a guess from the project name. If you package it under another name, LVC will not find the car. Create the metadata in the Meta tab first.")
  end
  if car.class == "" then
    add("warning", "W4", nil, "The vehicle class is unknown. LVC only works on cars with vehicleClass VC_EMERGENCY.")
  elseif car.class ~= "VC_EMERGENCY" then
    add("error", "E5", nil, "The vehicle class is " .. car.class .. ". LVC ignores every car that is not VC_EMERGENCY. Nothing is written until it is.")
  end
  if #car.list < 2 then
    add("error", "E6", "main", "Add at least one main tone.")
  elseif #car.list < 3 then
    add("warning", "W5", "main", "LVC reports 'too few tones' with fewer than two main tones.")
  end
  local seen = {}
  for i, t in ipairs(car.list) do
    local field, item = i == 1 and "horn" or "main", i > 1 and i - 2 or nil
    if t.row and (not t.custom or t.custom.string == "") then
      add("error", "E7", field, "'Custom tone " .. t.row .. "' is used but has no sound name.", item)
    elseif not t.row and not t.stock then
      add("error", "E8", field, "Unknown tone.", item)
    end
    if i > 1 then
      local k = t.custom or t.stock
      if k and seen[k] then add("warning", "W6", "main", "The same tone is in the list twice.", item) end
      if k then seen[k] = true end
    end
  end
  for i, c in ipairs(car.custom) do
    if c.string ~= "" and c.ref ~= "" and c.bank == "" then
      add("warning", "W7", "custom", "Custom tone " .. i .. " has a sound set but no audio bank. It stays silent unless something else loads the bank.", i - 1)
    end
  end
  if #car.banks > T.MAX_BANKS then
    add("warning", "W8", "custom", "More than " .. T.MAX_BANKS .. " audio banks. LVC's documentation says a server can load " .. T.MAX_BANKS .. ".")
  end
  if g ~= "" then
    local s = "LVC entry '" .. car.key .. "'."
    if #car.wildcards > 0 then
      s = s .. " An entry '" .. table.concat(car.wildcards, "' or '") .. "' in the server's own SIRENS.lua goes first."
    end
    add("info", "I1", nil, s)
  end
  return out
end

return T
