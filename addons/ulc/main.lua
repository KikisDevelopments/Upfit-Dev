-- ULC (Ultimate Lighting Controller, FiveM) add-on for Upfit.
-- Builds the vehicle resource's ulc.lua from a form, validates it against the model and
-- exposes every button and trigger as a preview state. The config FORMAT follows the
-- public ULC docs (https://docs.dwnstr.com/ulc/configuration) and the key names the ULC
-- resource's own loader reads; no ULC code is used. See README.md.

local gen = require("gen")

local M = {}

local function extras(id, label, help)
  return { id = id, label = label, type = "extras", help = help or "" }
end

local function flag(id, label, help, default)
  return { id = id, label = label, type = "bool", default = default or false, help = help or "" }
end

M.forms = {
  {
    id = "ulc",
    title = "ULC (FiveM)",
    scope = "vehicle",
    help = "Ultimate Lighting Controller config shipped as ulc.lua in the FiveM resource. Server owners add the RESOURCE name to ULC's config.lua ExternalVehResources.",
    sections = {
      {
        id = "general", title = "Vehicle",
        fields = {
          { id = "names", label = "Model names", type = "text", placeholder = "e.g. police5, police6",
            help = "Comma-separated spawn names this config applies to. Empty = this project's model name." },
          { id = "location", label = "File location", type = "enum", default = "root",
            options = { { value = "root", label = "ulc.lua (resource root)" }, { value = "data", label = "data/ulc.lua" } },
            help = "ULC reads data/ulc.lua first, then ulc.lua at the resource root." },
        },
      },
      {
        id = "buttons", title = "Buttons / stages",
        help = "One numpad button per row (max 9). The primary extra follows the button state.",
        fields = {
          { id = "buttons", label = "Buttons", type = "list", max = 9, item_label = "{key}: {label}",
            fields = {
              { id = "label", label = "Label", type = "text", max_len = 17, required = true,
                help = "Shown upper-case on the HUD; ULC warns above 3 words or 5 characters per word." },
              { id = "key", label = "Numpad key", type = "int", min = 1, max = 9, default = 1, required = true },
              { id = "extra", label = "Extra", type = "extra", required = true },
              { id = "color", label = "Colour", type = "enum", default = "green",
                options = { { value = "green", label = "green" }, { value = "blue", label = "blue" },
                            { value = "red", label = "red" }, { value = "amber", label = "amber" } } },
              extras("linked", "Linked extras", "Follow the primary extra when the button toggles."),
              extras("off", "Off extras", "Forced off when the button turns on."),
              extras("opposite", "Opposite extras", "Set to the opposite state of the button."),
              extras("required", "Required extras", "Button only shows while all these are on (must not be ULC-managed)."),
              flag("repair", "Repair on activate", "Repairs the vehicle when this button turns on."),
              flag("stage", "Is a stage", "Listed in stages.stageKeys (sequential stages)."),
              flag("default_on", "Default on", "Listed in defaultStages.enableKeys."),
              flag("default_off", "Default off", "Listed in defaultStages.disableKeys."),
            } },
          flag("use_stages", "Use stages", "Buttons marked as stage build on each other (needs 2+)."),
          flag("use_defaults", "Use default stages", "Press the default on/off keys when the lights come on."),
        },
      },
      {
        id = "steady", title = "Steady burn (cruise)", collapsed = true,
        fields = {
          flag("sb_force_on", "Force on"),
          flag("sb_use_time", "Only at night", "Uses ULC's global night hours."),
          flag("sb_disable_with_lights", "Off when lights are on"),
          extras("sb_extras", "Steady-burn extras"),
        },
      },
      {
        id = "park", title = "Park pattern", collapsed = true,
        fields = {
          flag("use_park", "Use park pattern"),
          flag("use_sync", "Sync with nearby vehicles"),
          { id = "sync_with", label = "Sync with models", type = "text", placeholder = "model1, model2" },
          extras("park_extras", "Park extras (on when parked)"),
          extras("drive_extras", "Drive extras (off when parked)"),
        },
      },
      {
        id = "horn", title = "Horn", collapsed = true,
        fields = {
          flag("use_horn", "Use horn extras"),
          extras("horn_extras", "Horn extras"),
          extras("horn_disable_extras", "Disabled while horn"),
          flag("horn_custom_delay", "Own press/release delays", "Off = ULC's global HornSettings."),
          { id = "horn_press_delay", label = "Press delay (ms)", type = "int", min = 0, max = 10000, default = 0 },
          { id = "horn_release_delay", label = "Release delay (ms)", type = "int", min = 0, max = 10000, default = 0 },
        },
      },
      {
        id = "brake", title = "Brake", collapsed = true,
        fields = {
          flag("use_brakes", "Use brake extras"),
          { id = "brake_speed", label = "Speed threshold", type = "float", min = 0, max = 200, default = 3,
            help = "mph or km/h per ULC's useKPH; 3 or less keeps them on while stopped." },
          extras("brake_extras", "Brake extras"),
          extras("brake_disable_extras", "Disabled while braking"),
        },
      },
      {
        id = "reverse", title = "Reverse", collapsed = true,
        fields = {
          flag("use_reverse", "Use reverse extras"),
          extras("reverse_extras", "Reverse extras"),
          extras("reverse_disable_extras", "Disabled while reversing"),
        },
      },
      {
        id = "signals", title = "Turn signals", collapsed = true,
        fields = {
          flag("use_signals", "Use signal extras"),
          extras("left_on", "Left: enable"), extras("left_off", "Left: disable"),
          extras("right_on", "Right: enable"), extras("right_off", "Right: disable"),
          extras("hazard_on", "Hazard: enable"), extras("hazard_off", "Hazard: disable"),
        },
      },
      {
        id = "doors", title = "Doors", collapsed = true,
        fields = {
          flag("use_doors", "Use door extras"),
          extras("driver_on", "Driver door: enable"), extras("driver_off", "Driver door: disable"),
          extras("pass_on", "Passenger door: enable"), extras("pass_off", "Passenger door: disable"),
          extras("trunk_on", "Trunk: enable"), extras("trunk_off", "Trunk: disable"),
        },
      },
    },
  },
}

M.importers = {
  { id = "ulc_lua", label = "Import ulc.lua", extensions = { "lua" },
    help = "Reads an existing ulc.lua (first config block; extra blocks are reported)." },
}

function M.export(ctx, data, layout)
  if layout ~= "fivem" then return {} end
  local d = data.ulc or {}
  local path = (d.location == "data") and "data/ulc.lua" or "ulc.lua"
  return { { path = path, contents = gen.render(ctx, d) } }
end

-- a pack of several cars has one ulc.lua
function M.export_pack(pack, cars, layout)
  local text, findings = gen.render_pack(cars)
  local path = "data/ulc.lua"
  for _, c in ipairs(cars) do
    if (c.data.ulc or {}).location ~= "data" then path = "ulc.lua" end
  end
  return { files = { { path = path, contents = text } }, findings = findings }
end

function M.validate(ctx, data)
  return gen.validate(ctx, data.ulc or {})
end

function M.preview_states(ctx, data)
  return gen.preview_states(ctx, data.ulc or {})
end

-- library parts
function M.part_data(ctx, data, part)
  return gen.part_data(data.ulc or {}, part)
end

function M.merge_part(ctx, data, part)
  return gen.merge_part(M.forms[1], data.ulc or {}, part.data.ulc or {})
end

function M.import(importer_id, text, ctx)
  local ok, vals = pcall(upfit.eval_data, text)
  if not ok then error("ulc.lua could not be read: " .. tostring(vals), 0) end
  local cfg = vals[1]
  if type(cfg) ~= "table" then error("ulc.lua does not return a config table", 0) end
  if #vals > 1 then upfit.warn("ulc.lua holds " .. #vals .. " config blocks; imported the first") end
  local d = gen.from_config(cfg)
  -- the generator writes the project's model name when the field is empty
  if d.names == ctx.model_name then d.names = "" end
  return { ulc = d }
end

return M
