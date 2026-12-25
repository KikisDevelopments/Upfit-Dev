-- Turns the form into one plain "car" table (defaults filled from the model) and checks it.

local R = {}

-- Names qb-garages maps to the game's vehicle classes; the stock QBCore and Qbox lists use them.
R.CATEGORIES = {
  "compacts", "sedans", "suvs", "coupes", "muscle", "sportsclassics", "sports", "super",
  "motorcycles", "offroad", "industrial", "utility", "vans", "cycles", "boats", "helicopters",
  "planes", "service", "emergency", "military", "commercial", "trains", "openwheel",
}
R.TYPES = { "automobile", "bike", "boat", "heli", "plane", "submarine", "trailer", "train" }

local CLASS_CATEGORY = {
  VC_COMPACT = "compacts", VC_SEDAN = "sedans", VC_SUV = "suvs", VC_COUPE = "coupes",
  VC_MUSCLE = "muscle", VC_SPORT_CLASSIC = "sportsclassics", VC_SPORT = "sports",
  VC_SUPER = "super", VC_MOTORCYCLE = "motorcycles", VC_OFF_ROAD = "offroad",
  VC_INDUSTRIAL = "industrial", VC_UTILITY = "utility", VC_VAN = "vans", VC_CYCLE = "cycles",
  VC_BOAT = "boats", VC_HELICOPTER = "helicopters", VC_PLANE = "planes", VC_SERVICE = "service",
  VC_EMERGENCY = "emergency", VC_MILITARY = "military", VC_COMMERCIAL = "commercial",
  VC_RAIL = "trains", VC_OPEN_WHEEL = "openwheel",
}
local META_TYPE = {
  VEHICLE_TYPE_CAR = "automobile", VEHICLE_TYPE_QUADBIKE = "automobile",
  VEHICLE_TYPE_BIKE = "bike", VEHICLE_TYPE_BICYCLE = "bike", VEHICLE_TYPE_BOAT = "boat",
  VEHICLE_TYPE_HELI = "heli", VEHICLE_TYPE_PLANE = "plane", VEHICLE_TYPE_BLIMP = "heli",
  VEHICLE_TYPE_SUBMARINE = "submarine", VEHICLE_TYPE_TRAILER = "trailer", VEHICLE_TYPE_TRAIN = "train",
}
-- fallback when the host does not tell the meta <type>
local CATEGORY_TYPE = {
  motorcycles = "bike", cycles = "bike", boats = "boat", helicopters = "heli", planes = "plane", trains = "train",
}

-- vehicle_categories rows esx_vehicleshop installs
local ESX_LABEL = {
  compacts = "Compacts", coupes = "Coupes", sedans = "Sedans", sports = "Sports",
  sportsclassics = "Sports Classics", super = "Super", muscle = "Muscle", offroad = "Off Road",
  suvs = "SUVs", vans = "Vans", motorcycles = "Motorcycles",
}
local QB_SHOPS = { pdm = true, luxury = true, boats = true, air = true, truck = true }
-- categories the stock Qbox shop "pdm" lists, and where the other stock shops come in
local QBX_PDM = {
  sportsclassics = true, sedans = true, coupes = true, suvs = true, offroad = true,
  muscle = true, compacts = true, motorcycles = true, vans = true, cycles = true,
}
local QBX_SHOP = { helicopters = "air", planes = "air", super = "luxury", sports = "luxury" }

local function set(list)
  local s = {}
  for _, v in ipairs(list) do s[v] = true end
  return s
end
local KNOWN = set(R.CATEGORIES)

-- one line of text: control characters (new lines too) become spaces, ends trimmed
local function clean(s)
  s = tostring(s or ""):gsub("[\0-\31\127]", " ")
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function title_case(s)
  return (s:gsub("_", " "):gsub("(%a)(%w*)", function(a, b) return a:upper() .. b end))
end

function R.resolve(ctx, d)
  local id = ctx.identity or {}
  local class = id.vehicle_class or ctx.vehicle_class or ""
  -- a project without vehicles.meta is exported with Upfit's police template
  if class == "" then class = "VC_EMERGENCY" end
  local car = {
    model = clean(ctx.model_name),
    name = clean(d.name), brand = clean(d.brand),
    -- the project's own in-game names (vehicle_names.lua in the export); nil on an older Upfit
    shown_name = id.display_name and clean(id.display_name),
    no_meta = id.from_template == true and not (ctx.package and ctx.package.name),
    price = math.tointeger(d.price) or 0,
    esx = d.esx ~= false, qbox = d.qbox ~= false, qbcore = d.qbcore ~= false,
    job = clean(d.job), grade = math.tointeger(d.grade) or 0, grade_name = clean(d.grade_name),
    trunk_slots = math.tointeger(d.trunk_slots) or 0, trunk_weight = math.tointeger(d.trunk_weight) or 0,
  }
  if car.brand == "" then car.brand = clean(id.display_make) end
  if car.name == "" then car.name = car.shown_name or "" end
  if car.name == "" then
    car.name = clean(ctx.package and ctx.package.title)
    if car.name == "" then car.name = car.model; car.name_missing = true end
  end
  car.full_name = car.brand ~= "" and (car.brand .. " " .. car.name) or car.name

  if d.kind == "civilian" or d.kind == "emergency" then
    car.emergency = d.kind == "emergency"
  else
    car.emergency = class == "VC_EMERGENCY"
  end

  if d.category == "custom" then
    car.category = clean(d.category_custom)
  elseif d.category and d.category ~= "auto" then
    car.category = d.category
  elseif car.emergency then
    car.category = "emergency"
  else
    -- a civilian car on an emergency class: nothing sensible to guess
    car.category = class ~= "VC_EMERGENCY" and CLASS_CATEGORY[class] or ""
  end

  if d.vtype and d.vtype ~= "auto" then
    car.vtype = d.vtype
  else
    car.vtype = META_TYPE[id.vehicle_type or ""] or CATEGORY_TYPE[CLASS_CATEGORY[class] or ""] or CATEGORY_TYPE[car.category] or "automobile"
  end

  if d.sold == "yes" or d.sold == "no" then car.sold = d.sold == "yes" else car.sold = not car.emergency end
  car.shops = {}
  for s in clean(d.qb_shop):gmatch("[^,]+") do
    s = clean(s)
    if s ~= "" then car.shops[#car.shops + 1] = s end
  end
  car.esx_label = clean(d.esx_label)
  if car.esx_label == "" then car.esx_label = ESX_LABEL[car.category] or title_case(car.category) end

  -- which stock job scripts have a list for this job
  car.ems = car.job == "ambulance"
  if car.sold and car.category ~= "" and not QBX_PDM[car.category] and car.category ~= "boats" then
    car.qbx_hidden = true
    car.qbx_shop = QBX_SHOP[car.category]
  end
  return car
end

function R.validate(car)
  local out = {}
  local function add(severity, code, field, message)
    out[#out + 1] = { severity = severity, code = "FREG/" .. code, message = message, form = "register", field = field }
  end
  local function err(...) add("error", ...) end
  local function warn(...) add("warning", ...) end

  if not car.model:match("^[a-z0-9_]+$") then
    err("E1", nil, "The spawn name '" .. car.model .. "' may only have a-z, 0-9 and _. Change modelName in the Meta tab. Nothing is written until then.")
  elseif #car.model > 11 then
    warn("W1", nil, "The spawn name '" .. car.model .. "' has more than 11 characters. Server owners report NULL names and cars that do not save with long names.")
  end
  if not (car.esx or car.qbox or car.qbcore) then
    err("E5", "esx", "Pick at least one of ESX, Qbox and QBCore.")
  end
  if car.sold and car.price <= 0 then
    err("E2", "price", "The car is sold in a dealership but has no price. Nothing is written until it has one.")
  end
  if car.category == "" then
    err("E3", "category", "Pick a category. Nothing is written until then.")
  elseif not KNOWN[car.category] then
    warn("W3", "category_custom", "'" .. car.category .. "' is not a stock category. Known: " .. table.concat(R.CATEGORIES, ", ") .. ".")
  end
  if car.emergency and car.job == "" then
    err("E4", "job", "An emergency vehicle needs a job name, for example police.")
  end
  if car.emergency and car.esx and car.grade_name == "" then
    err("E7", "grade_name", "ESX lists job cars by grade name, for example officer.")
  end
  if car.esx and car.sold and utf8.len(car.full_name) > 60 then
    err("E6", "name", "Brand and name together have more than 60 characters, the most the ESX vehicles table holds.")
  end
  if car.qbcore and car.sold and #car.shops == 0 then
    err("E8", "qb_shop", "QBCore needs a shop to sell the car in, for example pdm.")
  end
  if (car.trunk_slots > 0) ~= (car.trunk_weight > 0) then
    err("E9", "trunk_slots", "A trunk size needs both slots and a weight limit (or both 0).")
  end

  if car.name_missing then
    warn("W2", "name", "No display name: the spawn name is used.")
  end
  if car.brand == "" and (car.qbcore or car.qbox) then
    warn("W4", "brand", "No brand: QBCore and Qbox menus show an empty brand.")
  end
  if car.emergency and car.price <= 0 and car.esx then
    warn("W5", "price", "Price 0: the ESX job garage will hand the car out for free.")
  end
  if car.emergency and car.sold then
    warn("W6", "sold", "This emergency vehicle will be sold to everyone.")
  end
  if car.emergency and car.job ~= "" and car.job ~= "police" and not car.ems then
    warn("W7", "job", "The job snippets are for the police scripts. A script for the job '" .. car.job .. "' may keep its list elsewhere.")
  end
  if car.qbcore and car.sold then
    for _, s in ipairs(car.shops) do
      if not QB_SHOPS[s] then warn("W8", "qb_shop", "'" .. s .. "' is not a stock QBCore shop. Known: pdm, luxury, boats, air, truck.") end
    end
  end
  if car.qbox and car.qbx_hidden then
    warn("W9", "category", "No open stock Qbox shop shows the category '" .. car.category .. "'. The README says what to change.")
  end
  if car.esx and car.sold and car.vtype ~= "automobile" and car.vtype ~= "bike" then
    warn("W10", "vtype", "The ESX dealership was made for cars and bikes. Selling a " .. car.vtype .. " there was not checked.")
  end
  if car.emergency and car.esx and car.vtype ~= "automobile" and car.vtype ~= "bike" and car.vtype ~= "heli" then
    warn("W11", "vtype", "The ESX job garages only have lists for cars and helicopters.")
  end
  if car.no_meta then
    warn("W12", nil, "The project has no vehicles.meta yet, so the spawn name is a guess from the project name. If you package it under another name, these files will be wrong. Create the metadata in the Meta tab first.")
  end
  if car.shown_name == "" then
    add("info", "I2", nil, "The project has no in-game display name, so some menus (the ESX job garage for example) may show NULL. That name is a setting of the project, not of this form.")
  end
  add("info", "I1", nil, "Registers '" .. car.model .. "' as " .. car.full_name .. ": " .. (car.emergency and "emergency" or "civilian")
    .. ", category " .. (car.category ~= "" and car.category or "?") .. ", type " .. car.vtype .. ", " .. (car.sold and "sold" or "not sold") .. ".")
  return out
end

return R
