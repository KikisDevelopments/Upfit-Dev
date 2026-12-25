-- LSPDFR backup registration add-on for Upfit: form + entry points.
-- Writers and checks: backup.lua. The text of the package's README: guide.lua.
-- No plugin file or default
-- content is included here, only element and attribute names.

local backup = require("backup")

local M = {}

local function opt(v, l) return { value = v, label = l } end
local function flag(id, label, default, help)
  return { id = id, label = label, type = "bool", default = default, help = help or "" }
end

local function row(...) return { ... } end

-- unit types; the writers' table with the same ids is TYPES in backup.lua
local TYPES = row(
  opt("local", "Local patrol (city police)"), opt("sheriff", "Sheriff (local patrol in the counties)"), opt("state", "State / highway patrol"),
  opt("female", "Female patrol unit"), opt("female_state", "Female state patrol unit"),
  opt("k9", "K9 unit"), opt("k9_state", "K9 state unit"),
  opt("swat", "SWAT"), opt("noose", "NOOSE SWAT"),
  opt("air", "Police helicopter"), opt("noose_air", "NOOSE helicopter"),
  opt("ems", "Ambulance / EMS"), opt("fire", "Fire department"), opt("transport", "Prisoner transport only"))

local OFFICERS = row(
  opt("auto", "Match the unit type"), opt("police", "City police, male and female"), opt("sheriff", "Sheriff, male and female"),
  opt("highway", "Highway patrol"), opt("ranger", "Park rangers, male and female"), opt("snow", "North Yankton police"),
  opt("police_f", "City police, female"), opt("sheriff_f", "Sheriff, female"), opt("ranger_f", "Park rangers, female"),
  opt("swat", "SWAT"), opt("pilot", "Helicopter crew"), opt("medic", "Paramedics"), opt("fire", "Firefighters"),
  opt("eup", "Own uniforms (EUP, section below)"), opt("custom", "Own list (next field)"))

local ROW_TYPES = row(opt("same", "Same unit as above, another car"))
for _, t in ipairs(TYPES) do ROW_TYPES[#ROW_TYPES + 1] = t end
local ROW_OFFICERS = {}
for _, o in ipairs(OFFICERS) do if o.value ~= "custom" then ROW_OFFICERS[#ROW_OFFICERS + 1] = o end end

M.forms = {
  {
    id = "backup",
    title = "LSPDFR backup",
    scope = "vehicle",
    help = "Single player only. The car is registered under its model name from the Meta tab. Install the car itself first: a backup entry for a missing car can crash LSPDFR.",
    sections = {
      {
        id = "targets", title = "Write files for",
        help = "Stock LSPDFR gets its own new file, nothing of yours is edited. The two plugins have no such option: Upfit writes text blocks and a README into the package's backup_setup folder and you paste them in yourself. \"Answer normal calls\" is for stock LSPDFR and may push the usual police out of the ticked areas; leave it off unless you want to test that.",
        fields = {
          flag("stock", "Stock LSPDFR (automatic)", true,
               "Adds lspdfr/data/custom/agency_upfit_<model>.xml: a new agency that has this car. Choose it at the top of the backup menu."),
          flag("ub", "Ultimate Backup (paste by hand)", false, "Written for version 1.8.7.1."),
          flag("pr", "Policing Redefined (paste by hand)", false, "Written for version 1.0.0.5."),
          flag("normal_calls", "Answer normal calls (untested)", false,
               "Adds backup_upfit_<model>.xml for the areas below. Nobody has confirmed whether LSPDFR adds this file to the normal agencies or uses it instead of them. In the worst case only this car answers there and the usual police do not come. Deleting the file undoes it."),
        },
      },
      {
        id = "unit", title = "Unit",
        fields = {
          { id = "display_name", label = "Agency / unit name", type = "text", default = "", max_len = 60, placeholder = "Upfit - package title or model",
            help = "Shown in the backup menu. Empty = \"Upfit - \" and the package title, or the model name." },
          { id = "short_name", label = "Short name", type = "text", default = "UPFIT", max_len = 10, help = "Initials of the stock agency." },
          { id = "unit_type", label = "Unit type", type = "enum", default = "local",
            options = TYPES,
            help = "None of the three systems has a sheriff type: deputies are the local patrol of the county areas. Stock LSPDFR has no K9 (the car comes without a dog) and no female type (it gets female officers instead). Boats exist in none of them." },
          { id = "officers", label = "Officers", type = "enum", default = "auto",
            options = OFFICERS },
          { id = "officer_models", label = "Own officer models", type = "text", default = "", max_len = 200, placeholder = "s_m_y_cop_01, s_f_y_cop_01",
            help = "Ped model names, separated by commas; each is equally likely. Used with \"Own list\"." },
          { id = "pax", label = "Extra officers", type = "int", min = 0, max = 7, default = 1, help = "Officers besides the driver." },
          { id = "pax_chance", label = "Chance of extra officers %", type = "int", min = 0, max = 100, default = 50,
            help = "Stock LSPDFR only knows a smallest and largest crew: 0 = driver only, 100 = always full, anything between = random." },
          flag("usual_crew", "Usual crew for special units", true,
               "K9, SWAT, helicopter, EMS, fire and transport units: use their usual crew (for example two in an ambulance, four in a SWAT car) instead of the two numbers above. Patrol units always use the numbers."),
          { id = "dog", label = "Dog (K9 units, plugins only)", type = "enum", default = "SHEPHERD",
            options = { opt("SHEPHERD", "Shepherd"), opt("ROTTWEILER", "Rottweiler"), opt("HUSKY", "Husky"), opt("RETRIEVER", "Retriever"), opt("CHOP", "Chop") } },
        },
      },
      {
        id = "duties", title = "Extra duties of patrol units", collapsed = true,
        help = "For patrol, K9 and female units. LSPDFR's own file gives these duties to patrol cars only.",
        fields = {
          flag("transport", "Also picks up prisoners", false,
               "Not for K9 cars, where the dog has the seat. The car needs free rear seats: keep Extra officers at 0 or 1. For the plugins this adds one more block to paste (Ultimate Backup needs the Stop The Ped plugin for prisoner transport)."),
          flag("ambient", "Also patrols on its own (stock LSPDFR)", false,
               "LSPDFR may then place the car on patrol or outside stations without a call. It most likely does so only where the agency is listed for an area, which \"Answer normal calls\" does. The plugins have no such setting."),
        },
      },
      {
        id = "uniform", title = "Uniforms (EUP)", collapsed = true,
        help = "Used where Officers is \"Own uniforms\". The clothes themselves are not included: the player needs the same EUP packs installed, or the officers wear wrong or invisible clothes. At least one row must be for normal weather.",
        fields = {
          { id = "uniforms", label = "Uniforms", type = "list", max = 24, item_label = "{name} ({gender}, {weather})",
            fields = {
              { id = "name", label = "Name", type = "text", default = "", max_len = 40, placeholder = "Class A" },
              { id = "gender", label = "Officer", type = "enum", default = "male", options = { opt("male", "Male"), opt("female", "Female") } },
              { id = "weather", label = "Weather", type = "enum", default = "any",
                options = { opt("any", "Normal"), opt("rain", "Rain"), opt("snow", "Snow") },
                help = "Rain and snow work in the two plugins only. Stock LSPDFR has no weather setting and leaves these rows out." },
              { id = "weight", label = "How often", type = "int", min = 1, max = 100, default = 50, help = "Compared with the other rows for the same weather; Upfit makes them add up to 100." },
              { id = "clothes", label = "Clothing numbers", type = "text", default = "", max_len = 1200, multiline = true, placeholder = "Top=49:1 Pants=35:1 Shoes=26:1",
                help = "Paste one outfit from EUP Menu's wardrobe.ini or presetoutfits.ini (the lines such as Top=49:1), or the comp_ and prop_ settings of an Ultimate Backup officer. Numbers count from 1 as in both; Upfit converts them for LSPDFR." },
              { id = "outfit", label = "LSPDFR outfit name (stock)", type = "text", default = "", max_len = 80, placeholder = "lspd_cop.m_base",
                help = "Optional: an outfit that already exists in the player's outfits.xml, as name or name.variation. Stock LSPDFR then uses it instead of the numbers. The plugins cannot read it." },
            } },
        },
      },
      {
        id = "fleet", title = "More cars and units", collapsed = true,
        help = "For a fleet: fill this in for ONE car of the fleet only. Every car named here must be installed too. All of them end up in this car's files.",
        fields = {
          flag("whole_fleet", "Take in all cars of a batch export", false,
               "Tick this in ONE car. When you export several cars together, every other car that has LSPDFR backup settings joins this car's files with its own unit type, officers and livery, and gets no backup files of its own. You then need no rows below for them. Without a batch export this does nothing."),
          { id = "units", label = "Cars and units", type = "list", max = 12, item_label = "{model} {name}",
            fields = {
              { id = "model", label = "Car model", type = "text", default = "", max_len = 64, placeholder = "empty = this car" },
              { id = "unit_type", label = "Unit", type = "enum", default = "same", options = ROW_TYPES },
              { id = "name", label = "Unit name", type = "text", default = "", max_len = 60, placeholder = "from the unit type", help = "Not used for \"Same unit\"." },
              { id = "officers", label = "Officers", type = "enum", default = "auto", options = ROW_OFFICERS, help = "Not used for \"Same unit\"." },
              { id = "crew", label = "People", type = "int", min = 0, max = 8, default = 0, help = "Driver included. 0 = usual crew. Not used for \"Same unit\"." },
              { id = "livery", label = "Livery", type = "int", min = 0, max = 50, default = 0, help = "0 = leave it to the game." },
            } },
        },
      },
      {
        id = "areas", title = "Areas",
        help = "Used by the plugins and by \"Answer normal calls\". The stock Upfit agency itself can be chosen anywhere.",
        fields = {
          flag("los_santos_city", "Los Santos city", true),
          flag("los_santos_county", "Los Santos county", false),
          flag("blaine_county", "Blaine county", false),
          flag("north_yankton", "North Yankton", false),
          flag("cayo_perico", "Cayo Perico", false, "Ultimate Backup has no such area; it is left out there."),
          { id = "chance", label = "Share of calls %", type = "int", min = 1, max = 100, default = 25,
            help = "Plugins, car in the normal patrol list: how often this car is picked. The README says how to lower the others so the list adds up to 100." },
        },
      },
      {
        id = "look", title = "Look of the car", collapsed = true,
        fields = {
          { id = "livery", label = "Livery", type = "int", min = 0, max = 50, default = 0, help = "1 = the first livery (sign_1). 0 = leave it to the game." },
          { id = "extras_on", label = "Extras always on", type = "extras" },
          { id = "extras_off", label = "Extras always off", type = "extras", help = "Extras in neither row are left to the game." },
          flag("use_color", "Set a paint colour (plugins only)", false, "Stock LSPDFR has no colour setting."),
          { id = "color", label = "Paint colour", type = "color", default = "#FFFFFF" },
        },
      },
      {
        id = "special", title = "Special unit (plugins)", collapsed = true,
        help = "The second plugin block is a menu entry of its own. Tick the menus it appears in. Ambulance, fire and helicopter units appear under Code 3 only, as the plugins' own ones do.",
        fields = {
          flag("code2", "Code 2", true), flag("code3", "Code 3", true), flag("pursuit", "Pursuit", true),
          flag("traffic_stop", "Traffic stop", true), flag("felony_stop", "Felony stop", false),
        },
      },
    },
  },
}

function M.validate(ctx, data)
  return backup.validate(ctx, data.backup or {})
end

function M.export(ctx, data, layout)
  if layout ~= "lml" then return {} end -- LSPDFR is single player
  return backup.export(ctx, data.backup or {})
end

-- One set of files for all cars of a batch export, when one car asks for it.
function M.export_fleet(_, cars, layout)
  if layout ~= "lml" then return nil end
  return backup.export_fleet(cars)
end

return M
