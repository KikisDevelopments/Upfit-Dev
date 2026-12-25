-- FiveM server registration add-on for Upfit.
-- Writes server_setup/ into the exported FiveM resource: snippets and a README that tell a
-- server owner what to paste where so ESX, Qbox or QBCore know the car. It never touches a
-- server's own files, and fxmanifest.lua does not mention the folder, so it does nothing by
-- itself. No framework code is used.

local reg = require("reg")
local write = require("write")

local M = {}

local function opt(v, l) return { value = v, label = l or v } end

local function options(first, list)
  local out = { first }
  for _, v in ipairs(list) do out[#out + 1] = opt(v) end
  return out
end

local CATEGORY = options(opt("auto", "From the model's vehicle class"), reg.CATEGORIES)
CATEGORY[#CATEGORY + 1] = opt("custom", "Other (type it below)")

M.forms = {
  {
    id = "register",
    title = "FiveM server registration",
    scope = "vehicle",
    help = "NOT YET TESTED ON A LIVE SERVER. The export gets a server_setup folder with text to paste into the server's own files. Upfit never changes server files, and the folder does nothing by itself.",
    sections = {
      {
        id = "car", title = "Car",
        fields = {
          { id = "name", label = "Display name", type = "text", max_len = 60, placeholder = "e.g. Cruiser",
            help = "The name in the server's lists, without the brand. Empty = the project's in-game name, else its title, else the spawn name." },
          { id = "brand", label = "Brand", type = "text", max_len = 40, placeholder = "e.g. Vapid",
            help = "QBCore and Qbox show it before the name. ESX has no brand field, so it goes in front of the name there." },
          { id = "price", label = "Price", type = "int", min = 0, max = 2147483647, step = 500, default = 0,
            help = "Needed when the car is sold. The ESX police garage also charges it." },
          { id = "kind", label = "Use", type = "enum", default = "auto",
            options = { opt("auto", "From the model's vehicle class"), opt("civilian", "Civilian"), opt("emergency", "Emergency (job vehicle)") } },
          { id = "category", label = "Category", type = "enum", default = "auto", options = CATEGORY },
          { id = "category_custom", label = "Other category", type = "text", max_len = 60, placeholder = "e.g. imports",
            help = "Used when Category is 'Other'. It must exist on the server." },
          { id = "vtype", label = "Vehicle type", type = "enum", default = "auto",
            options = options(opt("auto", "From the model"), reg.TYPES),
            help = "What the server spawns it as (QBCore and Qbox)." },
        },
      },
      {
        id = "targets", title = "Write files for",
        fields = {
          { id = "esx", label = "ESX", type = "bool", default = true },
          { id = "qbox", label = "Qbox", type = "bool", default = true },
          { id = "qbcore", label = "QBCore", type = "bool", default = true },
        },
      },
      {
        id = "sale", title = "Dealership",
        fields = {
          { id = "sold", label = "Sold in a dealership", type = "enum", default = "auto",
            options = { opt("auto", "Civilian yes, emergency no"), opt("yes", "Yes"), opt("no", "No") } },
          { id = "qb_shop", label = "QBCore shop", type = "text", default = "pdm",
            help = "Stock shops: pdm, luxury, boats, air, truck. Several: separate with commas." },
          { id = "esx_label", label = "ESX category label", type = "text", max_len = 60,
            help = "Menu text of the category, used only when the server does not have the category yet. Empty = made from the category." },
        },
      },
      {
        id = "job", title = "Job (emergency only)",
        fields = {
          { id = "job", label = "Job name", type = "text", default = "police", max_len = 50 },
          { id = "grade", label = "Minimum grade", type = "int", min = 0, max = 100, default = 0,
            help = "QBCore and Qbox: the lowest job grade number that may take the car out." },
          { id = "grade_name", label = "ESX grade name", type = "text", default = "officer", max_len = 50,
            help = "ESX lists cars by grade name. Stock police: recruit, officer, sergeant, lieutenant, boss. Stock ambulance: ambulance, doctor, chief_doctor, boss." },
        },
      },
      {
        id = "trunk", title = "Trunk size (ox_inventory, optional)", collapsed = true,
        help = "Leave at 0 to use the size ox_inventory gives the vehicle class.",
        fields = {
          { id = "trunk_slots", label = "Slots", type = "int", min = 0, max = 1000, default = 0 },
          { id = "trunk_weight", label = "Weight limit (grams)", type = "int", min = 0, max = 100000000, step = 1000, default = 0 },
        },
      },
    },
  },
}

function M.validate(ctx, data)
  return reg.validate(reg.resolve(ctx, data.register or {}))
end

function M.export(ctx, data, layout)
  if layout ~= "fivem" then return {} end
  local car = reg.resolve(ctx, data.register or {})
  -- half-filled snippets (a free car, a missing category) are worse than none
  for _, f in ipairs(reg.validate(car)) do
    if f.severity == "error" then return {} end
  end
  return write.files(car)
end

-- a pack of several cars has one server_setup folder
function M.export_pack(pack, cars, layout)
  local ready, findings, seen = {}, {}, {}
  local function add(sev, code, m) findings[#findings + 1] = { severity = sev, code = "FREG/" .. code, message = m } end
  for _, x in ipairs(cars) do
    local car, bad = reg.resolve(x.ctx, x.data.register or {}), nil
    for _, f in ipairs(reg.validate(car)) do bad = bad or (f.severity == "error" and f) end
    if bad then
      add("warning", "P2", x.name .. " is left out: " .. bad.message)
    elseif seen[car.model] then
      add("error", "P1", seen[car.model] .. " and " .. x.name .. " have the same spawn name " .. car.model .. ". Only the first is in the files.")
    else
      seen[car.model] = x.name
      ready[#ready + 1] = car
    end
  end
  return { files = #ready > 0 and write.pack(pack, ready) or {}, findings = findings }
end

return M
