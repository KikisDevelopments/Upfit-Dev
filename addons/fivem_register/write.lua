-- Text of the files in server_setup/. Entry shapes follow the frameworks' own lists.

local W = {}

local UNTESTED = "NOT YET TESTED ON A LIVE SERVER"
local DIR = "server_setup/"

-- Lua single-quoted string. UTF-8 bytes pass through unchanged.
local function lq(s)
  return "'" .. s:gsub("[\\']", "\\%0") .. "'"
end

-- MySQL / MariaDB string (default sql_mode, where a backslash escapes)
local function sq(s)
  return "'" .. s:gsub("\\", "\\\\"):gsub("'", "''") .. "'"
end

local RESERVED = {}
for w in ("and break do else elseif end false for function goto if in local nil not or repeat return then true until while"):gmatch("%a+") do RESERVED[w] = true end

-- table key: mycar, or ['20car'] when a bare name would not be valid Lua
local function key(s)
  if s:match("^[%a_][%w_]*$") and not RESERVED[s] then return s end
  return "[" .. lq(s) .. "]"
end

-- A snippet file. The lines to copy sit inside a local table, so the file is valid Lua and
-- does nothing when someone pastes or runs all of it.
local function snippet(where, notes, lines)
  local t = { "-- Upfit snippet. " .. UNTESTED .. ".", "-- Paste into: " .. where }
  for _, n in ipairs(notes) do t[#t + 1] = "-- " .. n end
  t[#t + 1] = "local copy_only_what_is_between_the_markers = {"
  t[#t + 1] = "-- >>> copy from here"
  for _, l in ipairs(lines) do t[#t + 1] = l end
  t[#t + 1] = "-- <<< to here"
  t[#t + 1] = "}"
  return table.concat(t, "\n") .. "\n"
end

local function esx_sql(cars)
  local t = {
    "-- Upfit: adds " .. (#cars == 1 and cars[1].model or (#cars .. " cars")) .. " to the ESX dealership. " .. UNTESTED .. ".",
    "-- Run it once in the server's database, then: restart esx_vehicleshop",
    #cars == 1 and "-- Running it again only updates this one car." or "-- Running it again only updates these cars.",
  }
  local wide = false
  for _, c in ipairs(cars) do wide = wide or (c.full_name .. c.category .. c.esx_label):find("[\128-\255]") end
  if wide then t[#t + 1] = "SET NAMES utf8mb4;" end
  for _, c in ipairs(cars) do
  t[#t + 1] = "INSERT IGNORE INTO `vehicle_categories` (`name`, `label`) VALUES (" .. sq(c.category) .. ", " .. sq(c.esx_label) .. ");"
  t[#t + 1] = "INSERT INTO `vehicles` (`name`, `model`, `price`, `category`)"
  t[#t + 1] = ("VALUES (%s, %s, %d, %s)"):format(sq(c.full_name), sq(c.model), c.price, sq(c.category))
  t[#t + 1] = "ON DUPLICATE KEY UPDATE `name` = VALUES(`name`), `price` = VALUES(`price`), `category` = VALUES(`category`);"
  end
  return table.concat(t, "\n") .. "\n"
end

local function qb_line(c)
  local shop = "'none'"
  if c.sold then
    local s = {}
    for i, v in ipairs(c.shops) do s[i] = lq(v) end
    shop = #s == 1 and s[1] or "{ " .. table.concat(s, ", ") .. " }"
  end
  return ("    { model = %s, name = %s, brand = %s, price = %d, category = %s, type = %s, shop = %s },")
    :format(lq(c.model), lq(c.name), lq(c.brand), c.price, lq(c.category), lq(c.vtype), shop)
end

local function qbx_lines(c)
  return {
    "    " .. key(c.model) .. " = {",
    "        name = " .. lq(c.name) .. ",",
    "        brand = " .. lq(c.brand) .. ",",
    "        model = " .. lq(c.model) .. ",",
    "        price = " .. ("%d"):format(c.price) .. ",",
    "        category = " .. lq(c.category) .. ",",
    "        type = " .. lq(c.vtype) .. ",",
    "        hash = `" .. c.model .. "`,",
    "    },",
  }
end

local function esx_job(c)
  local script = c.ems and "esx_ambulancejob" or "esx_policejob"
  local list = c.vtype == "heli" and "helicopter" or "car"
  return script, list, "Config.AuthorizedVehicles." .. list .. "." .. c.grade_name
end

local function readme(c, has)
  local t = {}
  local function p(s) t[#t + 1] = s or "" end
  p("# Server setup for `" .. c.model .. "`")
  p()
  p("**" .. UNTESTED .. ".** The snippets follow the public code of each framework, but nobody has run them yet. Back up every file (and the database) before you change it.")
  p()
  p("This folder does nothing by itself: `fxmanifest.lua` does not mention it. Upfit does not change your server's files. Follow only the part for your framework.")
  p()
  p("- Spawn name: `" .. c.model .. "`")
  p("- Name: " .. c.full_name)
  p("- Use: " .. (c.emergency and ("emergency, job `" .. c.job .. "`") or "civilian") .. ", " .. (c.sold and "sold in a dealership" or "not sold in a dealership"))
  p()
  p("First install the car: copy this resource into `resources/` and add `ensure <folder name>` to `server.cfg`.")
  p()
  p("In the `.lua` files, copy only the lines between the two markers.")

  if c.esx then
    p()
    p("## ESX")
    p()
    if has.sql then
      p("1. Run `esx.sql` in the server's database (HeidiSQL, phpMyAdmin or similar).")
      p("2. In the server console: `restart esx_vehicleshop`")
      p()
      p("The file adds the category `" .. c.category .. "` if it is missing, because ESX hides cars whose category does not exist. Running it twice is safe. It overwrites a car that already uses the spawn name `" .. c.model .. "`.")
    else
      p("The car is not sold, so there is no SQL to run.")
    end
    if has.esx_job then
      local script, list, path = esx_job(c)
      p()
      p("Job garage:")
      p()
      p("1. Open `" .. script .. "/config.lua` and find `Config.AuthorizedVehicles`, then `" .. list .. "`, then `" .. c.grade_name .. "`.")
      p("2. Paste the line from `" .. has.esx_job .. "` between the braces of that grade (`" .. path .. "`). Repeat it for every other grade that may buy the car.")
      p("3. In the server console: `restart " .. script .. "`")
      p()
      p("Officers buy the car at the job garage for the price in the line.")
      if c.job ~= "police" and not c.ems then
        p()
        p("`" .. script .. "` only works for the job `police`. If `" .. c.job .. "` uses another script, look for its own vehicle list.")
      end
    end
  end

  if c.qbcore then
    p()
    p("## QBCore")
    p()
    p("1. Open `qb-core/shared/vehicles.lua` and find `local Vehicles = {` near the top.")
    p("2. Paste the line from `qbcore_vehicles_snippet.lua` directly below it. Keep the comma at the end.")
    p("3. Restart the server.")
    p()
    p("Older guides show entries that start with `['" .. c.model .. "'] = {`. QBCore changed the list in September 2023 and now skips those entries without an error, so use the line from the file. If your `vehicles.lua` still has only old-style entries, your qb-core is older than that and this line will not work there.")
    if not c.sold then
      p()
      p("`shop = 'none'` keeps the car out of the dealerships.")
    end
    if has.qb_police then
      p()
      p("Police garage:")
      p()
      p("1. Open `qb-policejob/config.lua` and find `Config.AuthorizedVehicles`.")
      if c.grade == 0 then
        p("2. Paste the line from `qbcore_policejob_snippet.lua` into `[0] = {`. Every higher grade gets it too.")
      else
        p("2. Paste the line from `qbcore_policejob_snippet.lua` into `[" .. c.grade .. "] = {`. If there is no `[" .. c.grade .. "]` yet, add `[" .. c.grade .. "] = { },` first. Every higher grade gets it too.")
      end
      p("3. Restart the server.")
    end
  end

  if c.qbox then
    p()
    p("## Qbox")
    p()
    p("1. Open `qbx_core/shared/vehicles.lua` and find `return {` at the top.")
    p("2. Paste the entry from `qbx_vehicles_snippet.lua` directly below it. Do not paste it at the end: the last entry there has no comma after it.")
    p("3. Restart the server.")
    if c.qbx_hidden then
      p()
      p("No open stock Qbox shop shows the category `" .. c.category .. "`. In `qbx_vehicleshop/config/shared.lua`:")
      p()
      if c.qbx_shop then
        p("- under `vehicles`, in `models = {`, add `" .. key(c.model) .. " = '" .. c.qbx_shop .. "',`")
        if c.qbx_shop == "luxury" then p("- the shop `luxury` is commented out in the stock file: remove the `--` in front of it, or add the category to the `categories` of the shop `pdm` instead of the line above") end
      else
        p("- add the category to the `categories` table of the shop that should sell it, for example `[" .. lq(c.category) .. "] = " .. lq(c.esx_label) .. ",` in `pdm`")
      end
    elseif not c.sold then
      p()
      if c.category == "emergency" then
        p("The stock shops do not show the category `emergency`, so the car is not for sale.")
      else
        p("To keep the car out of the shops, add `" .. lq(c.model) .. ",` to `blocklist` in `qbx_vehicleshop/config/shared.lua`.")
      end
    end
    if has.qbx_police then
      p()
      p("Police garage:")
      p()
      p("1. Open `qbx_police/config/client.lua` and find `authorizedVehicles`.")
      p("2. Paste the line from `qbx_police_snippet.lua` into `[" .. c.grade .. "]` and into every higher grade. Qbox does not pass cars on to higher grades.")
      p("3. Restart the server.")
    end
  end

  if c.emergency and c.ems and (c.qbcore or c.qbox) then
    p()
    p("## Ambulance job on QBCore and Qbox")
    p()
    p("There is no snippet for it: the ambulance scripts of QBCore and Qbox were not checked. Look for a vehicle list in your ambulance script's config.")
  end

  if has.trunk then
    p()
    p("## Trunk size (ox_inventory)")
    p()
    p("1. Open `ox_inventory/data/vehicles.lua` and find `trunk = {`, then `models = {` inside it. There is another `models` under `glovebox`.")
    p("2. Paste the line from `ox_inventory_snippet.lua` directly below it.")
    p("3. Restart the server.")
  end

  p()
  p("## Name in menus")
  p()
  if c.shown_name and c.shown_name ~= "" then
    p("Nothing to do: `vehicle_names.lua` in this resource tells the game the name `" .. c.shown_name .. "`.")
  else
    p("The lists above do not set the name the game itself shows. This export has none, so some menus may show `NULL` or the spawn name. Set the car's display name in Upfit and export again, if your version has that setting.")
  end
  p()
  p("## vMenu")
  p()
  p("See `vmenu.md`.")
  p()
  p("## Removing the car later")
  p()
  p("Players may own it. On QBCore and Qbox keep the entry and only stop selling it: an owned car without an entry is missing from the Qbox garage.")
  return table.concat(t, "\n") .. "\n"
end

local function vmenu(c)
  local t = {}
  local function p(s) t[#t + 1] = s or "" end
  p("# vMenu and `" .. c.model .. "`")
  p()
  p(UNTESTED .. ".")
  p()
  p("## vMenu Enhanced (version 1.0 and later)")
  p()
  p("It finds add-on cars by itself. In `server.cfg`, `ensure` this resource before `vMenu.Enhanced`.")
  if c.emergency then
    p()
    p("Optional, to give the car its own category: add it to `vMenu.Enhanced/config/vehicle-categories.json`, then restart vMenu. A car can be in one category only.")
    p()
    p("```json")
    p('{ "Police": ["' .. c.model .. '"] }')
    p("```")
    p()
    p("To limit it, grant `vMenu.Enhanced.Menus.VehicleSpawner.Categories.police` only to the group that may use it.")
  end
  p()
  p("## Older vMenu (3.x)")
  p()
  p('Add `"' .. c.model .. '"` to the `"vehicles"` list in `vMenu/config/addons.json`, then restart vMenu. Do not replace the file: other add-ons are listed there too.')
  p()
  p("```json")
  p('"vehicles": ["' .. c.model .. '"]')
  p("```")
  return table.concat(t, "\n") .. "\n"
end

-- The snippets of one car: `add(name, where, notes, lines)` returns the file name.
local function snippets(c, add)
  local has = {}
  local label = "        " .. key(c.model) .. " = " .. lq(c.full_name) .. ","

  if c.esx and c.emergency then
    local script, _, path = esx_job(c)
    has.esx_job = add(script .. "_snippet.lua", script .. "/config.lua, inside " .. path, {
      "Repeat it for every other grade that may buy the car.",
    }, { ("            { model = %s, price = %d },"):format(lq(c.model), c.price) })
  end
  if c.qbcore then
    add("qbcore_vehicles_snippet.lua", "qb-core/shared/vehicles.lua, directly below `local Vehicles = {`", {
      "Entries that start with ['" .. c.model .. "'] = are the form before September 2023: QBCore skips them now.",
    }, { qb_line(c) })
    if c.emergency and not c.ems then
      has.qb_police = add("qbcore_policejob_snippet.lua", "qb-policejob/config.lua, inside Config.AuthorizedVehicles[" .. c.grade .. "]", {
        "Every higher grade gets the car too.",
      }, { label })
    end
  end
  if c.qbox then
    add("qbx_vehicles_snippet.lua", "qbx_core/shared/vehicles.lua, directly below `return {`", {
      "The `name` in backticks is FiveM's own Lua; other Lua tools call it an error.",
    }, qbx_lines(c))
    if c.emergency and not c.ems then
      has.qbx_police = add("qbx_police_snippet.lua", "qbx_police/config/client.lua, inside authorizedVehicles[" .. c.grade .. "]", {
        "Paste it into every higher grade as well: Qbox does not pass cars on to higher grades.",
      }, { "    " .. label })
    end
  end
  if c.trunk_slots > 0 then
    has.trunk = add("ox_inventory_snippet.lua", "ox_inventory/data/vehicles.lua, inside trunk > models", {
      "Slots, then the weight limit in grams.",
    }, { ("\t\t\t[`%s`] = {%d, %d},"):format(c.model, c.trunk_slots, c.trunk_weight) })
  end
  return has
end

function W.files(c)
  local out = {}
  local function add(name, text)
    out[#out + 1] = { path = DIR .. name, contents = text }
    return name
  end
  local sql = c.esx and c.sold and add("esx.sql", esx_sql({ c })) or nil
  local has = snippets(c, function(name, where, notes, lines) return add(name, snippet(where, notes, lines)) end)
  has.sql = sql
  add("vmenu.md", vmenu(c))
  table.insert(out, 1, { path = DIR .. "README.md", contents = readme(c, has) })
  return out
end

local RESTART = {
  esx_policejob = "`restart esx_policejob`", esx_ambulancejob = "`restart esx_ambulancejob`",
}

local function names(cars)
  local n = {}
  for i, c in ipairs(cars) do n[i] = "`" .. c.model .. "`" end
  return table.concat(n, ", ")
end

-- One set of files for all cars of a pack: entries that go to the same place share a file.
function W.pack(pack, cars)
  local out, groups, count = {}, {}, {}
  local function group(name, where, notes)
    for _, g in ipairs(groups) do if g.base == name and g.where == where then return g end end
    count[name] = (count[name] or 0) + 1
    local file = count[name] == 1 and name or name:gsub("%.lua$", "_" .. count[name] .. ".lua")
    local g = { base = name, file = file, where = where, notes = notes, lines = {}, cars = {} }
    groups[#groups + 1] = g
    return g
  end
  local sold, hidden, ems = {}, {}, {}
  for _, c in ipairs(cars) do
    if c.esx and c.sold then sold[#sold + 1] = c end
    if c.qbox and c.qbx_hidden then hidden[#hidden + 1] = c end
    if c.emergency and c.ems and (c.qbcore or c.qbox) then ems[#ems + 1] = c end
    snippets(c, function(name, where, notes, lines)
      local g = group(name, where, name == "qbcore_vehicles_snippet.lua" and { "Entries that start with ['<spawn name>'] = are the form before September 2023: QBCore skips them now." } or notes)
      for _, l in ipairs(lines) do g.lines[#g.lines + 1] = l end
      g.cars[#g.cars + 1] = c
      return g.file
    end)
  end

  local t = {}
  local function p(s) t[#t + 1] = s or "" end
  p("# Server setup for the pack `" .. pack.name .. "`")
  p()
  p("**" .. UNTESTED .. ".** The snippets follow the public code of each framework, but nobody has run them yet. Back up every file (and the database) before you change it.")
  p()
  p("This folder does nothing by itself: `fxmanifest.lua` does not mention it. Upfit does not change your server's files. Use only the files for your framework.")
  p()
  p("| car | name | use |")
  p("|---|---|---|")
  for _, c in ipairs(cars) do
    p("| `" .. c.model .. "` | " .. c.full_name:gsub("|", "\\|") .. " | " .. (c.emergency and ("emergency, job `" .. c.job .. "`") or "civilian") .. ", " .. (c.sold and "sold" or "not sold") .. " |")
  end
  p()
  p("First install the cars: copy this resource into `resources/` and add `ensure <folder name>` to `server.cfg`.")
  if #sold > 0 then
    p()
    p("## ESX dealership")
    p()
    p("1. Run `esx.sql` in the server's database (HeidiSQL, phpMyAdmin or similar). It has the cars " .. names(sold) .. ".")
    p("2. In the server console: `restart esx_vehicleshop`")
    p()
    p("The file adds missing categories, because ESX hides cars whose category does not exist. Running it twice is safe. It overwrites cars that already use one of these spawn names.")
  end
  if #groups > 0 then
    p()
    p("## Snippets")
    p()
    p("Copy only the lines between the two markers of a file. Keep the comma at the end of every line.")
    p()
    p("| file | paste into | cars | then |")
    p("|---|---|---|---|")
    for _, g in ipairs(groups) do
      p("| `" .. g.file .. "` | " .. g.where:gsub("|", "\\|") .. " | " .. names(g.cars) .. " | " .. (RESTART[g.base:match("^(.-)_snippet")] or "restart the server") .. " |")
    end
    p()
    p("- ESX job garage: repeat the lines for every other grade that may buy the car.")
    p("- QBCore police garage: when a grade is not in the table yet, add `[<grade>] = { },` first. Higher grades get the cars too.")
    p("- Qbox police garage: paste into every higher grade as well. Qbox does not pass cars on.")
  end
  if #hidden > 0 then
    p()
    p("## Qbox shops")
    p()
    p("No open stock Qbox shop shows these cars. In `qbx_vehicleshop/config/shared.lua`:")
    p()
    for _, c in ipairs(hidden) do
      if c.qbx_shop then
        p("- under `vehicles`, in `models = {`, add `" .. key(c.model) .. " = '" .. c.qbx_shop .. "',`" .. (c.qbx_shop == "luxury" and " (the shop `luxury` is commented out in the stock file)" or ""))
      else
        p("- add the category of `" .. c.model .. "` to the `categories` table of the shop that should sell it: `[" .. lq(c.category) .. "] = " .. lq(c.esx_label) .. ",`")
      end
    end
  end
  if #ems > 0 then
    p()
    p("## Ambulance job on QBCore and Qbox")
    p()
    p("There is no snippet for " .. names(ems) .. ": the ambulance scripts of QBCore and Qbox were not checked. Look for a vehicle list in your ambulance script's config.")
  end
  local unnamed = {}
  for _, c in ipairs(cars) do if (c.shown_name or "") == "" then unnamed[#unnamed + 1] = c end end
  if #unnamed > 0 then
    p()
    p("## Name in menus")
    p()
    p("The lists above do not set the name the game itself shows. " .. names(unnamed) .. " have none, so some menus may show `NULL` or the spawn name. Set the display name in Upfit and export again.")
  end
  p()
  p("## vMenu")
  p()
  p("See `vmenu.md`.")
  p()
  p("## Removing a car later")
  p()
  p("Players may own it. On QBCore and Qbox keep the entry and only stop selling it: an owned car without an entry is missing from the Qbox garage.")
  local function add(name, text) out[#out + 1] = { path = DIR .. name, contents = text } end
  add("README.md", table.concat(t, "\n") .. "\n")
  if #sold > 0 then add("esx.sql", esx_sql(sold)) end
  for _, g in ipairs(groups) do add(g.file, snippet(g.where, g.notes, g.lines)) end

  local all, police = {}, {}
  for i, c in ipairs(cars) do
    all[i] = '"' .. c.model .. '"'
    if c.emergency then police[#police + 1] = all[i] end
  end
  t = {}
  p("# vMenu and the pack `" .. pack.name .. "`")
  p()
  p(UNTESTED .. ".")
  p()
  p("## vMenu Enhanced (version 1.0 and later)")
  p()
  p("It finds add-on cars by itself. In `server.cfg`, `ensure` this resource before `vMenu.Enhanced`.")
  if #police > 0 then
    p()
    p("Optional, to give the emergency cars their own category: add it to `vMenu.Enhanced/config/vehicle-categories.json`, then restart vMenu. A car can be in one category only.")
    p()
    p("```json")
    p('{ "Police": [' .. table.concat(police, ", ") .. '] }')
    p("```")
    p()
    p("To limit it, grant `vMenu.Enhanced.Menus.VehicleSpawner.Categories.police` only to the group that may use it.")
  end
  p()
  p("## Older vMenu (3.x)")
  p()
  p('Add the cars to the `"vehicles"` list in `vMenu/config/addons.json`, then restart vMenu. Do not replace the file: other add-ons are listed there too.')
  p()
  p("```json")
  p('"vehicles": [' .. table.concat(all, ", ") .. ']')
  p("```")
  add("vmenu.md", table.concat(t, "\n") .. "\n")
  return out
end

return W
