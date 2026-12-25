-- Luxart Vehicle Control v3 add-on for Upfit.
-- Writes lvc_addon/ into the exported FiveM resource: one folder the server owner copies into
-- the `lvc` resource, plus a README with a paste-in fallback. The tone ids are the stock table
-- of LVC v3.2.x; no LVC code is used.

local tones = require("tones")
local write = require("write")
local read = require("read")

local M = {}

local OPTIONS = {}
for i, t in ipairs(tones.STOCK) do OPTIONS[i] = { value = tostring(i), label = i .. " - " .. t.name } end
for i = 1, tones.MAX_CUSTOM do OPTIONS[#OPTIONS + 1] = { value = "c" .. i, label = "Custom tone " .. i } end

M.forms = {
  {
    id = "lvc",
    title = "Luxart Vehicle Control v3",
    scope = "vehicle",
    help = "NOT YET TESTED ON A LIVE SERVER. Siren tones of this car for LVC v3 (3.2.x). The export gets an lvc_addon folder; the server owner copies one folder from it into the lvc resource.",
    sections = {
      {
        id = "tones", title = "Siren tones",
        help = "The numbers are those of the stock SIRENS.lua. A server that changed its table may play other sounds.",
        fields = {
          { id = "horn", label = "Air horn", type = "enum", default = "1", options = OPTIONS },
          { id = "main", label = "Main tones, in order", type = "list", max = 10, item_label = "{tone}",
            default = { { tone = "2" }, { tone = "3" }, { tone = "4" } },
            help = "The first is also the default second siren (aux) and manual tone, the second the other manual tone. Players can change those in LVC's menu.",
            fields = { { id = "tone", label = "Tone", type = "enum", default = "2", options = OPTIONS } } },
        },
      },
      {
        id = "custom", title = "Custom tones (server-sided sirens)", collapsed = true,
        help = "Only for sounds from a siren pack that runs on the server. Row 1 is 'Custom tone 1' in the lists above.",
        fields = {
          { id = "custom", label = "Custom tones", type = "list", max = tones.MAX_CUSTOM, item_label = "{name}",
            fields = {
              { id = "name", label = "Name", type = "text", max_len = 40, placeholder = "e.g. Alpha", help = "Shown in LVC's menu." },
              { id = "string", label = "Sound name (String)", type = "text", max_len = 120, placeholder = "e.g. SIREN_ALPHA" },
              { id = "ref", label = "Sound set (Ref)", type = "text", max_len = 120, placeholder = "e.g. DLC_WMSIRENS_SOUNDSET", help = "Empty = a sound that is part of the game." },
              { id = "bank", label = "Audio bank", type = "text", max_len = 120, placeholder = "e.g. DLC_WMSIRENS\\SIRENPACK_ONE", help = "Empty = no bank to load." },
            } },
        },
      },
      {
        id = "vehicle", title = "Vehicle name", collapsed = true,
        fields = {
          { id = "game_name", label = "gameName", type = "text", max_len = 60,
            help = "LVC finds the car by the gameName in vehicles.meta, not by its spawn name, and upper and lower case matter. Leave this empty: Upfit reads it from the project. Fill it in only when Upfit asks for it." },
        },
      },
      {
        id = "paste", title = "Read an existing entry", collapsed = true,
        fields = {
          { id = "paste", label = "Entry", type = "text", multiline = true, max_len = 20000, placeholder = "['MYCAR'] = { 1, 2, 3, 4 },",
            help = "Paste a line from SIREN_ASSIGNMENTS, or a whole SIRENS.lua, then press 'Read pasted entry'." },
        },
      },
    },
  },
}

M.actions = {
  { id = "read_paste", label = "Read pasted entry", form = "lvc", help = "Fills the tones from the text under 'Read an existing entry'." },
}
M.importers = {
  { id = "sirens_lua", label = "Import SIRENS.lua", extensions = { "lua", "txt" }, help = "Reads this car's entry from an existing LVC v3 SIRENS.lua." },
}

function M.validate(ctx, data)
  return tones.validate(tones.resolve(ctx, data.lvc or {}))
end

function M.export(ctx, data, layout)
  if layout ~= "fivem" then return {} end
  local car = tones.resolve(ctx, data.lvc or {})
  for _, f in ipairs(tones.validate(car)) do
    if f.severity == "error" then return {} end
  end
  return write.files(car)
end

-- a pack of several cars has one plugin folder
function M.export_pack(pack, cars, layout)
  local ready, findings, owner = {}, {}, {}
  local function add(sev, code, m) findings[#findings + 1] = { severity = sev, code = "LVC/" .. code, message = m } end
  for _, x in ipairs(cars) do
    local car, bad = tones.resolve(x.ctx, x.data.lvc or {}), nil
    for _, f in ipairs(tones.validate(car)) do bad = bad or (f.severity == "error" and f) end
    if bad then
      add("warning", "P2", x.name .. " is left out: " .. bad.message)
    elseif owner[car.key] then
      add("error", "P1", owner[car.key] .. " and " .. x.name .. " have the same gameName for LVC (" .. car.key .. "): it cannot tell them apart. Only " .. owner[car.key] .. " is in the file.")
    else
      owner[car.key] = x.name
      ready[#ready + 1] = car
    end
  end
  if #ready == 0 then return { files = {}, findings = findings } end
  local files, banks = write.pack(pack, ready)
  if banks > tones.MAX_BANKS then add("warning", "W8", "The cars use " .. banks .. " audio banks. LVC's documentation says a server can load " .. tones.MAX_BANKS .. ".") end
  return { files = files, findings = findings }
end

function M.import(_, text, ctx)
  local d, notes = read.entry(text, tones.resolve(ctx, {}).game_name)
  for _, n in ipairs(notes) do upfit.warn(n) end
  return { lvc = d }
end

function M.action(_, ctx, data)
  local old = data.lvc or {}
  local ok, d, notes = pcall(read.entry, old.paste or "", tones.resolve(ctx, old).game_name)
  if not ok then
    return { messages = { { severity = "error", code = "LVC/P1", message = tostring(d), form = "lvc", field = "paste" } } }
  end
  d.game_name = old.game_name
  local msgs = { { severity = "info", code = "LVC/P0", message = "Tones read from the pasted text.", form = "lvc" } }
  for _, n in ipairs(notes) do msgs[#msgs + 1] = { severity = "warning", code = "LVC/P2", message = n, form = "lvc", field = "custom" } end
  return { data = { lvc = d }, messages = msgs }
end

return M
