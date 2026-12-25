-- ELS (Emergency Lighting System) add-on for Upfit.
-- Builds the vehicle's VCF file (<vcfroot> XML) from a form, checks it against the model,
-- previews the light stages on the model and imports existing VCF files.
-- The FORMAT follows real VCF files (our own cars and the ELS-FiveM repo
-- sample) and the element names ELS-FiveM's reader looks up; no ELS / ELS-FiveM code is used.
-- See README.md.

local vcf = require("vcf")

local M = {}

local function opt(v, l) return { value = v, label = l or v } end
local function flag(id, label, default, help)
  return { id = id, label = label, type = "bool", default = default or false, help = help or "" }
end
local function text(id, label, default, help, placeholder)
  return { id = id, label = label, type = "text", default = default or "", help = help or "", placeholder = placeholder or "" }
end

local COLORS = { opt("", "—"), opt("red"), opt("blue"), opt("green"), opt("amber"), opt("white") }
local FORMATS = { opt("leds", "leds"), opt("traf", "traf (traffic advisor)"), opt("chp", "chp"), opt("DRO2", "DRO2 (seen in the ELS-FiveM sample)") }
local PREVIEW = { opt("wigwag", "wig-wag (left / right halves)"), opt("quad", "quad flash left / right"),
                  opt("alternate", "alternate (odd / even)"), opt("sweep", "sweep (one after another)"),
                  opt("steady", "steady on"), opt("project", "project siren pattern") }

local function rows(slots, extra)
  local out = {}
  for i, s in ipairs(slots) do
    local r = { slot = s }
    for k, v in pairs(extra or {}) do r[k] = v end
    out[i] = r
  end
  return out
end

local function pattern_rows(id, label, slots, help)
  return { id = id, label = label, type = "list", fixed = true, min = #slots, max = #slots, item_label = "{slot}",
           default = rows(slots, { enabled = false, pattern = "0" }), help = help or "",
           fields = {
             { id = "enabled", label = "On", type = "bool" },
             { id = "pattern", label = "Pattern", type = "text", max_len = 4, default = "0",
               help = "ELS pattern number (kept exactly as written, e.g. 03)." },
           } }
end

local function group(key, title, stages, extras_help, extra_fields)
  local f = {
    { id = key .. "_format", label = "Lighting format", type = "enum", default = "leds", options = FORMATS,
      help = "ELS-FiveM runs leds, traf and chp; DRO2 appears in its sample file but has no runner there." },
    pattern_rows(key .. "_presets", "Preset patterns", stages, "Pattern used at each light stage when enabled."),
    pattern_rows(key .. "_forced", "Forced patterns", vcf.FORCED, "Pattern forced while a horn / siren tone is active or the driver is out of the vehicle."),
    flag(key .. "_scan_enabled", "Custom scan pool"),
    flag(key .. "_scan_sequential", "Scan sequentially", true),
    text(key .. "_scan", "Scan pool patterns", "0, 0, 0", "Comma-separated pattern numbers (ELS files carry three)."),
    { id = key .. "_preview", label = "Preview pattern", type = "enum", default = vcf.PREVIEW_DEFAULT[key], options = PREVIEW,
      help = "How Upfit animates this group on the model. ELS's own numbered patterns are not reproduced: this is an approximation." },
  }
  for _, x in ipairs(extra_fields or {}) do table.insert(f, 2, x) end
  return { id = key, title = title, collapsed = true, help = extras_help, fields = f }
end

M.forms = {
  {
    id = "els",
    title = "ELS (VCF)",
    scope = "vehicle",
    help = "ELS vehicle configuration (VCF). Single-player ELS reads it from the game folder, ELS-FiveM from its own vcf/ folder. ELS switches the extras below on and off itself.",
    sections = {
      {
        id = "file", title = "File",
        fields = {
          text("description", "Description", "", "vcfroot Description (free text).", "e.g. Unit 11 Cruiser"),
          text("author", "Author", "", "vcfroot Author. Empty = the project's author."),
          text("vcf_name", "VCF file name", "", "Without .xml. Empty = the model name (ELS matches the file name to the spawn name).", "model name"),
          { id = "targets", label = "Package for", type = "enum", default = "both",
            options = { opt("both", "single player (LML) + FiveM"), opt("lml", "single player (LML) only"), opt("fivem", "FiveM only") } },
          text("sp_folder", "Single-player folder", "ELS/pack_default",
               "Game-folder path LML copies the VCF to. UNVERIFIED default: check where your other ELS cars' VCF files live."),
        },
      },
      {
        id = "extras", title = "Extras (EOVERRIDE)",
        help = "ELS-FiveM groups: extras 1-4 primary (PRML), 5-6 warning (WRNL), 7-9 secondary (SECL). Offsets move the environment light away from the extra (metres, added to the extra's position).",
        fields = {
          { id = "extras", label = "Extras", type = "list", fixed = true, min = 12, max = 12, item_label = "{slot}",
            default = rows(vcf.EXTRA_SLOTS, { controlled = false, env = false, color = "", ox = 0, oy = 0, oz = 0 }),
            fields = {
              { id = "controlled", label = "ELS", type = "bool", help = "IsElsControlled: ELS switches this extra." },
              { id = "env", label = "Env light", type = "bool", help = "AllowEnvLight: casts coloured light on the surroundings." },
              { id = "color", label = "Colour", type = "enum", default = "", options = COLORS },
              { id = "ox", label = "Offset X", type = "float", min = -10, max = 10, step = 0.05 },
              { id = "oy", label = "Offset Y", type = "float", min = -10, max = 10, step = 0.05 },
              { id = "oz", label = "Offset Z", type = "float", min = -10, max = 10, step = 0.05 },
              { id = "at", label = "Env light at", type = "node",
                help = "Optional: pick a model node, then press 'Offsets from picked nodes' to set the offsets from it." },
            } },
        },
      },
      {
        id = "interface", title = "Interface", collapsed = true,
        fields = {
          text("lstg_activation", "Stage activation", "manual", "LstgActivationType (only `manual` seen in real files)."),
          text("default_siren_mode", "Default siren mode", "standby", "DefaultSirenMode (only `standby` seen)."),
          { id = "header_color", label = "Panel header colour", type = "enum", default = "grey",
            options = { opt("grey"), opt("white"), opt("yellow") } },
          { id = "button_color", label = "Panel button colour", type = "enum", default = "orange",
            options = { opt("green"), opt("red"), opt("blue"), opt("purple"), opt("orange"), opt("yellow") } },
        },
      },
      {
        id = "misc", title = "Misc", collapsed = true,
        fields = {
          flag("slicktop", "Slicktop (no lightbar)"),
          text("arrowboard", "Arrowboard type", "off", "ArrowboardType (only `off` seen in real files)."),
          flag("steady_burn", "Steady-burn lights"),
          { id = "dflt_lstg", label = "Siren lights on at stage", type = "int", min = 1, max = 3, default = 3 },
          flag("takedowns_use", "Takedowns", true), flag("takedowns_mirrored", "Takedowns mirrored", true),
          flag("scene_use", "Scene lights", true), flag("scene_sides", "Scene lights sides only", true),
        },
      },
      {
        id = "cruise", title = "Cruise", collapsed = true,
        fields = {
          flag("cruise_disable_lstg3", "Off at stage 3", true),
          flag("cruise_1", "Cruise slot 1"), flag("cruise_2", "Cruise slot 2"),
          flag("cruise_3", "Cruise slot 3"), flag("cruise_4", "Cruise slot 4"),
        },
      },
      {
        id = "coronas", title = "Aux coronas", collapsed = true,
        fields = {
          { id = "coronas", label = "Coronas", type = "list", fixed = true, min = 5, max = 5, item_label = "{slot}",
            default = vcf.CORONA_DEFAULTS,
            fields = {
              { id = "pattern", label = "Default pattern", type = "text", max_len = 4, default = "0" },
              { id = "left", label = "Colour left", type = "text", max_len = 16, default = "white" },
              { id = "right", label = "Colour right", type = "text", max_len = 16, default = "white" },
            } },
        },
      },
      {
        id = "sounds", title = "Sounds", collapsed = true,
        fields = {
          flag("horn_interrupts", "Air horn interrupts siren", true),
          text("horn_audio", "Air horn sound", "SIRENS_AIRHORN"),
          { id = "tones", label = "Tones", type = "list", fixed = true, min = 8, max = 8, item_label = "{slot}",
            default = vcf.TONE_DEFAULTS,
            fields = {
              { id = "allow", label = "Use", type = "bool", default = true },
              { id = "audio", label = "Sound", type = "text", max_len = 64 },
            } },
        },
      },
      group("wrnl", "Warning lights (WRNL)", { "Lstg3" }, "Extras 5-6 in ELS-FiveM."),
      group("prml", "Primary lights (PRML)", { "Lstg2", "Lstg3" }, "Extras 1-4 in ELS-FiveM.",
            { text("prml_extras_lstg2", "Extras active at stage 2", "2and3", "ExtrasActiveAtLstg2 (`2and3` and `1and4` seen; ELS-FiveM reads but does not use it).") }),
      group("secl", "Secondary lights (SECL)", { "Lstg1", "Lstg2", "Lstg3" }, "Extras 7-9 in ELS-FiveM.",
            { flag("secl_disable_lstg3", "Off at stage 3", true) }),
      {
        id = "preview", title = "Preview", collapsed = true,
        fields = {
          { id = "preview_bpm", label = "Preview speed (steps/min)", type = "int", min = 60, max = 2000, default = 480,
            help = "Playback speed of the approximated patterns (32 steps per loop)." },
        },
      },
    },
  },
}

M.actions = {
  { id = "offsets_from_nodes", label = "Offsets from picked nodes", form = "els",
    help = "For every extra with an 'Env light at' node: offset = node position - extra position." },
  { id = "light_extras", label = "Mark light extras", form = "els",
    help = "Ticks ELS for every model extra that carries lights and picks its colour from the sirens below it." },
}

M.importers = {
  { id = "vcf", label = "Import ELS VCF (.xml)", extensions = { "xml" },
    help = "Reads an existing VCF; every element ELS files carry is kept (unknown ones are reported)." },
}

function M.export(ctx, data, layout)
  return vcf.export(ctx, data.els or {}, layout)
end

function M.validate(ctx, data)
  return vcf.validate(ctx, data.els or {})
end

function M.preview_states(ctx, data)
  return vcf.preview_states(ctx, data.els or {})
end

function M.import(importer_id, text, ctx)
  return { els = vcf.import(text, ctx) }
end

-- library parts
function M.part_data(ctx, data, part)
  return vcf.part_data(data.els or {}, part)
end

function M.merge_part(ctx, data, part)
  return vcf.merge_part(M.forms[1], data.els or {}, part)
end

function M.action(id, ctx, data)
  return vcf.action(id, ctx, data)
end

return M
