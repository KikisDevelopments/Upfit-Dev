-- DLS (Dynamic Lighting System, the RagePluginHook plugin) add-on for Upfit.
-- Builds the vehicle's DLS XML (<Model> root) from a form: sounds, traffic advisor and up to
-- five light stages, each a complete carcols-shaped siren block rendered by Upfit's own carcols
-- writer from a siren setting the user picks per stage. Writes the DLS 2 format, or DLS 1.x on
-- request. Imports files of both versions and previews every stage's flash pattern on the model.
-- The FORMATS follow what each DLS version's loader classes read (DLSModel.cs, SirenSetting.cs);
-- no DLS code or template text is used. See README.md.

local model = require("model")

local M = {}

local function opt(v, l) return { value = v, label = l or v } end
local function flag(id, label, default, help)
  return { id = id, label = label, type = "bool", default = default or false, help = help or "" }
end
local function text(id, label, default, help, placeholder)
  return { id = id, label = label, type = "text", default = default or "", help = help or "", placeholder = placeholder or "" }
end

-- vanilla siren settings for the stage picker (read once at load)
local VANILLA = { opt("", "—") }
for _, v in ipairs(upfit.vanilla_sirens()) do
  VANILLA[#VANILLA + 1] = opt(tostring(v.id), string.format("%d %s (%s)", v.id, v.name, v.users ~= "" and v.users or "-"))
end

local SOURCES = {
  opt("project", "project siren setting"),
  opt("pattern", "project lights + vanilla pattern"),
  opt("vanilla", "vanilla siren setting"),
  opt("imported", "imported from a DLS file"),
}

M.forms = {
  {
    id = "dls",
    title = "DLS",
    scope = "vehicle",
    help = "DLS (RagePluginHook, single player) reads the XML files in plugins/DLS in the game folder; each light stage carries its own siren block. DLS 2 and DLS 1.x need different files: pick yours below. Not for FiveM, not for ELS cars.",
    sections = {
      {
        id = "file", title = "File",
        fields = {
          { id = "format", label = "File format", type = "enum", default = "2", options = { opt("2", "DLS 2"), opt("1", "DLS 1.x") },
            help = "The version of DLS in your game. DLS 2 finds the car by the vehicles entry inside the file and skips a 1.x file; DLS 1.x finds it by the file name and cannot use a DLS 2 file." },
          text("file_name", "File name", "", "Without .xml. Empty = the model name. DLS 1.x takes the file name as the car's model name; DLS 2 does not look at it.", "model name"),
          flag("keep_stage_settings", "Write <StageSettings> (1.x only)", false,
               "The DLS 1.x template carries a <StageSettings> block that DLS's loader class does not read; kept only when an imported file had it."),
        },
      },
      {
        id = "left_out", title = "Notes on the imported file", collapsed = true,
        help = "Filled by 'Import a DLS 2 file': everything in that file Upfit cannot keep, and everything it fills in or changes. Keep the original file if you need those parts. Empty the box when you have read it: the warning goes away.",
        fields = {
          { id = "left_out", label = "Notes", type = "text", multiline = true, default = "", placeholder = "nothing imported, or nothing to say" },
        },
      },
      {
        id = "stages", title = "Light stages",
        help = "Pick the siren setting each stage plays. 'Lit sirens' limits a stage to some sirens (e.g. 1-6, 9); the rest stay dark.",
        fields = {
          { id = "stages", label = "Stages", type = "list", fixed = true, min = 5, max = 5, item_label = "{slot}",
            default = model.STAGE_DEFAULTS,
            fields = {
              { id = "use", label = "Use", type = "bool" },
              { id = "source", label = "Siren setting", type = "enum", default = "project", options = SOURCES },
              { id = "vanilla", label = "Vanilla", type = "enum", default = "", options = VANILLA,
                help = "Vanilla siren setting for the 'vanilla' and 'project lights + vanilla pattern' sources." },
              { id = "lit", label = "Lit sirens", type = "text", max_len = 64, placeholder = "all",
                help = "Siren numbers / ranges lit in this stage, e.g. 1-6, 9. Empty = all." },
              { id = "bpm", label = "BPM", type = "int", min = 0, max = 2000, default = 0,
                help = "Sequencer BPM override; 0 keeps the source's." },
            } },
        },
      },
      {
        id = "special", title = "Special modes (DLS 1.x only)", collapsed = true,
        help = "DLS 2 has no such settings; they are only written with File format DLS 1.x.",
        fields = {
          text("siren_ui", "Siren UI folder", "", "Folder under plugins/DLS/UI with a custom siren-control skin (empty = DLS default)."),
          { id = "preset_on_leave", label = "Preset when leaving", type = "enum", default = "none",
            options = { opt("none"), opt("stage1"), opt("stage2"), opt("stage3"), opt("custom1"), opt("custom2") } },
          flag("wail_enabled", "Wail setup"),
          text("wail_light_stage", "Wail light stage", "", "1, 2, 3, 4 (custom 1) or 5 (custom 2)."),
          text("wail_siren_tone", "Wail siren tone", "", "1-4, 5 = horn."),
          flag("steady_enabled", "Steady burn"),
          text("steady_pattern", "Steady-burn pattern", "", "32 binary digits (template comment).", "e.g. 11110000111100001111000011110000"),
          text("steady_sirens", "Steady-burn sirens", "", "Optional (format not documented by DLS)."),
        },
      },
      {
        id = "sounds", title = "Sounds", collapsed = true,
        fields = {
          text("tone1", "Tone 1", "VEHICLES_HORNS_SIREN_1", "A sound name, or for DLS 2 also sound set:sound name, such as policevehsirens:slow. The same goes for the other tones and the horn."), text("tone2", "Tone 2", "VEHICLES_HORNS_SIREN_2"),
          text("tone3", "Tone 3", "VEHICLES_HORNS_POLICE_WARNING"), text("tone4", "Tone 4", "VEHICLES_HORNS_AMBULANCE_WARNING"),
          text("horn", "Air horn", "SIRENS_AIRHORN"),
          flag("horn_interrupts", "Air horn interrupts siren"),
          { id = "kill_override", label = "Siren kill override (1.x only)", type = "enum", default = "",
            options = { opt("", "(not written)"), opt("false"), opt("true") },
            help = "SirenKillOverride: read by DLS's class, absent from its template." },
        },
      },
      {
        id = "ta", title = "Traffic advisor", collapsed = true,
        help = "The head positions are SIREN NUMBERS (L, EL, CL, C, CR, ER, R). DLS 2: Upfit writes the arrow patterns into the file. DLS 1.x: they come from a TA group file in plugins/DLS/Traffic Advisory/.",
        fields = {
          { id = "ta_type", label = "Type", type = "enum", default = "off",
            options = { opt("off"), opt("three"), opt("four"), opt("five"), opt("six") } },
          flag("ta_diverge_only", "Diverge only"),
          text("ta_auto_enable", "Auto-enable at stages", "", "Comma-separated: 1, 2, 3, 4 (custom 1), 5 (custom 2)."),
          { id = "ta_direction", label = "Default direction", type = "enum", default = "",
            options = { opt("", "— (DLS: diverge)"), opt("left"), opt("diverge"), opt("right") } },
          text("ta_auto_disable", "Auto-disable at stages", "", "Comma-separated stage numbers."),
          text("ta_group", "TA group (1.x only)", "", "TAgroup file name; empty = not written (DLS default `default`)."),
          text("ta_pattern", "Default TA pattern (1.x only)", "", "DefaultTApattern; empty = not written (DLS default `default`)."),
          { id = "ta_l", label = "L (siren)", type = "siren" }, { id = "ta_el", label = "EL (siren)", type = "siren" },
          { id = "ta_cl", label = "CL (siren)", type = "siren" }, { id = "ta_c", label = "C (siren)", type = "siren" },
          { id = "ta_cr", label = "CR (siren)", type = "siren" }, { id = "ta_er", label = "ER (siren)", type = "siren" },
          { id = "ta_r", label = "R (siren)", type = "siren" },
        },
      },
    },
  },
}

M.importers = {
  { id = "dls2_xml", label = "Import a DLS 2 file", extensions = { "xml" },
    help = "Reads a DLS 2 <Model vehicles=...> file: stages, traffic advisor, tones and horn. What Upfit cannot keep is listed in the form." },
  { id = "dls_xml", label = "Import DLS 1.x vehicle XML", extensions = { "xml" },
    help = "Reads a DLS 1.x <Model> file (not DLS 2); each stage's siren block is kept as an 'imported' siren setting." },
}

function M.export(ctx, data, layout)
  return model.export(ctx, data.dls or {}, layout)
end

function M.validate(ctx, data)
  return model.validate(ctx, data.dls or {})
end

function M.preview_states(ctx, data)
  return model.preview_states(ctx, data.dls or {})
end

-- library parts
function M.part_data(ctx, data, part)
  return model.part_data(data.dls or {}, part)
end

function M.merge_part(ctx, data, part)
  return model.merge_part(ctx, M.forms[1], data.dls or {}, part)
end

function M.import(importer_id, text, ctx)
  return { dls = model.import(text, ctx) }
end

return M
