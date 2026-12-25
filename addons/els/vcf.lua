-- VCF generator / importer / validator / preview for the ELS add-on (own code, MIT).
--
-- Whitespace policy of the generated file: the layout of real VCF files
-- - XML declaration, `<!-- ELS VEHICLE CONFIGURATION FILE -->`, one element per line, TAB
-- indentation, CRLF line ends, a section comment before every section, empty elements written
-- `<Name a="b" />`. Not reproduced from hand-edited files: trailing tabs, a space before `>`
-- in start tags, a missing final newline. Every element, attribute and value is reproduced.

local V = {}

V.EXTRA_SLOTS = {}
for i = 1, 12 do V.EXTRA_SLOTS[i] = string.format("Extra%02d", i) end
V.FORCED = { "MainHorn", "SrnTone1", "SrnTone2", "SrnTone3", "SrnTone4", "PanicMde", "OutOfVeh" }
V.CORONAS = { "Headlights", "TailLights", "IndicatorsF", "IndicatorsB", "ReverseLights" }
V.TONES = { "ManTone1", "ManTone2", "SrnTone1", "SrnTone2", "SrnTone3", "SrnTone4", "AuxSiren", "PanicMde" }
V.CORONA_DEFAULTS = {
  { slot = "Headlights", pattern = "0", left = "white", right = "white" },
  { slot = "TailLights", pattern = "0", left = "red", right = "red" },
  { slot = "IndicatorsF", pattern = "0", left = "white", right = "white" },
  { slot = "IndicatorsB", pattern = "0", left = "red", right = "red" },
  { slot = "ReverseLights", pattern = "0", left = "white", right = "white" },
}
V.TONE_DEFAULTS = {
  { slot = "ManTone1", allow = true, audio = "VEHICLES_HORNS_SIREN_1" },
  { slot = "ManTone2", allow = true, audio = "VEHICLES_HORNS_SIREN_2" },
  { slot = "SrnTone1", allow = true, audio = "VEHICLES_HORNS_SIREN_1" },
  { slot = "SrnTone2", allow = true, audio = "VEHICLES_HORNS_SIREN_2" },
  { slot = "SrnTone3", allow = true, audio = "VEHICLES_HORNS_POLICE_WARNING" },
  { slot = "SrnTone4", allow = true, audio = "VEHICLES_HORNS_AMBULANCE_WARNING" },
  { slot = "AuxSiren", allow = true, audio = "VEHICLES_HORNS_SIREN_1" },
  { slot = "PanicMde", allow = true, audio = "VEHICLES_HORNS_POLICE_WARNING" },
}
V.PREVIEW_DEFAULT = { wrnl = "alternate", prml = "wigwag", secl = "sweep" }
V.GROUP_STAGES = { wrnl = { "Lstg3" }, prml = { "Lstg2", "Lstg3" }, secl = { "Lstg1", "Lstg2", "Lstg3" } }
-- ELS-FiveM: primary patterns drive extras 1-4, warning 5-6, secondary / traffic 7-9
-- (client/_patternTypes/leds.lua, traf.lua; client/patterns.lua runLedPattern*).
V.GROUP_EXTRAS = { prml = { 1, 2, 3, 4 }, wrnl = { 5, 6 }, secl = { 7, 8, 9 } }
-- Pattern tables of ELS-FiveM (client/_patternTypes/*.lua): numbered 1..N per format and group.
V.FIVEM_RANGE = { leds = { prml = 140, secl = 140, wrnl = 53 }, traf = { secl = 36 }, chp = { prml = 3, secl = 3, wrnl = 1 } }
-- ELS-FiveM's RGB for the env-light colours (server/server.lua EOVERRIDE reader).
V.RGB = { red = "#FF0000", blue = "#0000FF", green = "#00FF00", amber = "#FFC200", white = "#FFFFFF" }

-- ------------------------------------------------------------------ helpers --

local function b(v) return v and "true" or "false" end
local function s(v) if v == nil then return "" end return tostring(v) end

local function fmt_off(x)
  x = tonumber(x) or 0
  local t = string.format("%.4f", x)
  t = t:gsub("0+$", "")
  local int, frac = t:match("^(-?%d+)%.(%d*)$")
  if not int then return t end
  while #frac < 2 do frac = frac .. "0" end
  if int == "-0" and frac:match("^0*$") then int = "0" end
  return int .. "." .. frac
end

local function el(name, attrs, kids) return { name = name, attrs = attrs or {}, kids = kids or {} } end
local function tx(name, value) return { name = name, attrs = {}, kids = {}, text = s(value) } end
local function cm(t) return { comment = t } end

local function by_slot(list, slot)
  for _, r in ipairs(list or {}) do if r.slot == slot then return r end end
  return nil
end

function V.file_name(ctx, d)
  local n = d.vcf_name or ""
  if n == "" then n = ctx.model_name end
  return (n:gsub("%.xml$", ""))
end

-- ------------------------------------------------------------------ render --

local function pattern_list(name, list, slots)
  local kids = {}
  for _, slot in ipairs(slots) do
    local r = by_slot(list, slot) or { enabled = false, pattern = "0" }
    kids[#kids + 1] = el(slot, { { "Enabled", b(r.enabled) }, { "Pattern", s(r.pattern) } })
  end
  return el(name, {}, kids)
end

local function light_group(d, key, tag, stages, extra_attrs)
  local attrs = { { "LightingFormat", s(d[key .. "_format"]) } }
  for _, a in ipairs(extra_attrs or {}) do attrs[#attrs + 1] = a end
  local pool = {}
  for p in s(d[key .. "_scan"]):gmatch("[^,%s]+") do pool[#pool + 1] = tx("Pattern", p) end
  return el(tag, attrs, {
    pattern_list("PresetPatterns", d[key .. "_presets"], stages),
    pattern_list("ForcedPatterns", d[key .. "_forced"], V.FORCED),
    el("ScanPatternCustomPool", { { "Enabled", b(d[key .. "_scan_enabled"]) }, { "Sequential", b(d[key .. "_scan_sequential"]) } }, pool),
  })
end

function V.render(ctx, d)
  local author = d.author or ""
  if author == "" then author = ctx.package.author or "" end
  local extras = {}
  for i, slot in ipairs(V.EXTRA_SLOTS) do
    local r = by_slot(d.extras, slot) or {}
    local a = { { "IsElsControlled", b(r.controlled) } }
    if r.full or r.env or (r.color or "") ~= "" then
      a[#a + 1] = { "AllowEnvLight", b(r.env) }
      a[#a + 1] = { "Color", s(r.color) }
      a[#a + 1] = { "OffsetX", fmt_off(r.ox) }
      a[#a + 1] = { "OffsetY", fmt_off(r.oy) }
      a[#a + 1] = { "OffsetZ", fmt_off(r.oz) }
    end
    extras[i] = el(slot, a)
  end
  local coronas = {}
  for i, slot in ipairs(V.CORONAS) do
    local r = by_slot(d.coronas, slot) or V.CORONA_DEFAULTS[i]
    coronas[i] = el(slot, { { "DfltPattern", s(r.pattern) }, { "ColorL", s(r.left) }, { "ColorR", s(r.right) } })
  end
  local sounds = { el("MainHorn", { { "InterruptsSiren", b(d.horn_interrupts) }, { "AudioString", s(d.horn_audio) } }) }
  for i, slot in ipairs(V.TONES) do
    local r = by_slot(d.tones, slot) or V.TONE_DEFAULTS[i]
    sounds[#sounds + 1] = el(slot, { { "AllowUse", b(r.allow) }, { "AudioString", s(r.audio) } })
  end
  local root = el("vcfroot", { { "Description", s(d.description) }, { "Author", author } }, {
    cm(" INTERFACE "),
    el("INTERFACE", {}, {
      tx("LstgActivationType", d.lstg_activation), tx("DefaultSirenMode", d.default_siren_mode),
      tx("InfoPanelHeaderColor", d.header_color), tx("InfoPanelButtonLightColor", d.button_color),
    }),
    cm(" EXTRAS OVERRIDE AND ENV LIGHTING"),
    el("EOVERRIDE", {}, extras),
    cm(" MISC "),
    el("MISC", {}, {
      tx("VehicleIsSlicktop", b(d.slicktop)), tx("ArrowboardType", d.arrowboard),
      tx("UseSteadyBurnLights", b(d.steady_burn)), tx("DfltSirenLtsActivateAtLstg", d.dflt_lstg),
      el("Takedowns", { { "AllowUse", b(d.takedowns_use) }, { "Mirrored", b(d.takedowns_mirrored) } }),
      el("SceneLights", { { "AllowUse", b(d.scene_use) }, { "IlluminateSidesOnly", b(d.scene_sides) } }),
    }),
    cm(" CRUISE "),
    el("CRUISE", {}, {
      tx("DisableAtLstg3", b(d.cruise_disable_lstg3)),
      el("UseExtras", { { "Extra1", b(d.cruise_1) }, { "Extra2", b(d.cruise_2) }, { "Extra3", b(d.cruise_3) }, { "Extra4", b(d.cruise_4) } }),
    }),
    cm(" AUX CORONAS "),
    el("ACORONAS", {}, coronas),
    cm(" SOUNDS "),
    el("SOUNDS", {}, sounds),
    cm(" WRNL "),
    light_group(d, "wrnl", "WRNL", V.GROUP_STAGES.wrnl),
    cm(" PRML "),
    light_group(d, "prml", "PRML", V.GROUP_STAGES.prml, { { "ExtrasActiveAtLstg2", s(d.prml_extras_lstg2) } }),
    cm(" SECL "),
    light_group(d, "secl", "SECL", V.GROUP_STAGES.secl, { { "DisableAtLstg3", b(d.secl_disable_lstg3) } }),
  })
  return upfit.xml_write(root, { indent = "\t", newline = "\r\n", comment = " ELS VEHICLE CONFIGURATION FILE " })
end

-- ------------------------------------------------------------------ export --

function V.export(ctx, d, layout)
  local name = V.file_name(ctx, d)
  local t = d.targets or "both"
  local text = V.render(ctx, d)
  if layout == "lml" and (t == "both" or t == "lml") then
    local folder = (d.sp_folder or "ELS/pack_default"):gsub("\\", "/"):gsub("^/+", ""):gsub("/+$", "")
    return { { path = "gamefiles/" .. folder .. "/" .. name .. ".xml", contents = text } }
  end
  if layout == "fivem" and (t == "both" or t == "fivem") then
    local readme = table.concat({
      "ELS-FiveM reads VCF files from ITS OWN resource, not from this vehicle resource.",
      "1. Copy els/" .. name .. ".xml into the ELS-FiveM resource folder vcf/ (keep the file name:",
      "   ELS-FiveM matches the file name without .xml to the vehicle's spawn name).",
      "2. Add \"" .. name .. ".xml\", to vcf_files in ELS-FiveM's vcf.lua.",
      "3. Restart ELS-FiveM.",
      "Generated by Upfit (ELS add-on).", "" }, "\r\n")
    return { { path = "els/" .. name .. ".xml", contents = text }, { path = "els/README_ELS.txt", contents = readme } }
  end
  return {}
end

-- ------------------------------------------------------------------ import --

local function attr(n, k) return (n.attrs or {})[k] end
local function kid(n, name)
  for _, k in ipairs(n.kids or {}) do if k.name == name then return k end end
  return nil
end
local function is_true(v) return v ~= nil and string.lower(v) == "true" end

local function read_patterns(node, slots, unknown, where)
  local out = {}
  for i, slot in ipairs(slots) do out[i] = { slot = slot, enabled = false, pattern = "0" } end
  for _, k in ipairs(node and node.kids or {}) do
    local r = by_slot(out, k.name)
    if r then
      r.enabled = is_true(attr(k, "Enabled"))
      r.pattern = attr(k, "Pattern") or "0"
    else
      unknown[#unknown + 1] = where .. "/" .. k.name
    end
  end
  return out
end

function V.import(text, ctx)
  local ok, root = pcall(upfit.xml_parse, text)
  if not ok then error("not a readable XML file: " .. tostring(root), 0) end
  if root.name ~= "vcfroot" then error("not an ELS VCF: the root element is <" .. root.name .. ">, expected <vcfroot>", 0) end
  local d = { description = attr(root, "Description") or "", author = attr(root, "Author") or "" }
  local unknown = {}
  local known = { INTERFACE = true, EOVERRIDE = true, MISC = true, CRUISE = true, ACORONAS = true, SOUNDS = true, WRNL = true, PRML = true, SECL = true }
  for _, k in ipairs(root.kids) do if not known[k.name] then unknown[#unknown + 1] = k.name end end
  local i = kid(root, "INTERFACE") or { kids = {} }
  local function t(n, name) local k = n and kid(n, name) return k and k.text or nil end
  d.lstg_activation = t(i, "LstgActivationType") or "manual"
  d.default_siren_mode = t(i, "DefaultSirenMode") or "standby"
  d.header_color = t(i, "InfoPanelHeaderColor") or "grey"
  d.button_color = t(i, "InfoPanelButtonLightColor") or "orange"
  d.extras = {}
  for n, slot in ipairs(V.EXTRA_SLOTS) do d.extras[n] = { slot = slot, controlled = false, env = false, color = "", ox = 0, oy = 0, oz = 0 } end
  for _, k in ipairs((kid(root, "EOVERRIDE") or {}).kids or {}) do
    local r = by_slot(d.extras, k.name)
    if not r then
      -- tolerate Extra1 / Extra001 spellings (ELS-FiveM reads the last two characters)
      local num = tonumber(k.name:match("^[Ee][Xx][Tt][Rr][Aa](%d+)$") or "")
      r = num and d.extras[num]
    end
    if r then
      r.controlled = is_true(attr(k, "IsElsControlled"))
      r.env = is_true(attr(k, "AllowEnvLight"))
      r.color = attr(k, "Color") or ""
      r.ox = tonumber(attr(k, "OffsetX") or "0") or 0
      r.oy = tonumber(attr(k, "OffsetY") or "0") or 0
      r.oz = tonumber(attr(k, "OffsetZ") or "0") or 0
      if attr(k, "AllowEnvLight") ~= nil then r.full = true end
    else
      unknown[#unknown + 1] = "EOVERRIDE/" .. k.name
    end
  end
  local m = kid(root, "MISC")
  d.slicktop = is_true(t(m, "VehicleIsSlicktop"))
  d.arrowboard = t(m, "ArrowboardType") or "off"
  d.steady_burn = is_true(t(m, "UseSteadyBurnLights"))
  d.dflt_lstg = math.tointeger(tonumber(t(m, "DfltSirenLtsActivateAtLstg") or "3")) or 3
  local tk = m and kid(m, "Takedowns") or { attrs = {} }
  d.takedowns_use, d.takedowns_mirrored = is_true(attr(tk, "AllowUse")), is_true(attr(tk, "Mirrored"))
  local sc = m and kid(m, "SceneLights") or { attrs = {} }
  d.scene_use, d.scene_sides = is_true(attr(sc, "AllowUse")), is_true(attr(sc, "IlluminateSidesOnly"))
  local c = kid(root, "CRUISE")
  d.cruise_disable_lstg3 = is_true(t(c, "DisableAtLstg3"))
  local ue = c and kid(c, "UseExtras") or { attrs = {} }
  for n = 1, 4 do d["cruise_" .. n] = is_true(attr(ue, "Extra" .. n)) end
  d.coronas = {}
  local ac = kid(root, "ACORONAS")
  for n, slot in ipairs(V.CORONAS) do
    local k = ac and kid(ac, slot)
    local def = V.CORONA_DEFAULTS[n]
    d.coronas[n] = { slot = slot, pattern = k and attr(k, "DfltPattern") or def.pattern, left = k and attr(k, "ColorL") or def.left, right = k and attr(k, "ColorR") or def.right }
  end
  local so = kid(root, "SOUNDS")
  local mh = so and kid(so, "MainHorn") or { attrs = {} }
  d.horn_interrupts = is_true(attr(mh, "InterruptsSiren"))
  d.horn_audio = attr(mh, "AudioString") or "SIRENS_AIRHORN"
  d.tones = {}
  for n, slot in ipairs(V.TONES) do
    local k = so and kid(so, slot)
    d.tones[n] = { slot = slot, allow = k and is_true(attr(k, "AllowUse")) or false, audio = k and attr(k, "AudioString") or V.TONE_DEFAULTS[n].audio }
  end
  for key, tag in pairs({ wrnl = "WRNL", prml = "PRML", secl = "SECL" }) do
    local g = kid(root, tag)
    d[key .. "_format"] = g and attr(g, "LightingFormat") or "leds"
    d[key .. "_presets"] = read_patterns(g and kid(g, "PresetPatterns"), V.GROUP_STAGES[key], unknown, tag .. "/PresetPatterns")
    d[key .. "_forced"] = read_patterns(g and kid(g, "ForcedPatterns"), V.FORCED, unknown, tag .. "/ForcedPatterns")
    local pool = g and kid(g, "ScanPatternCustomPool")
    d[key .. "_scan_enabled"] = pool and is_true(attr(pool, "Enabled")) or false
    d[key .. "_scan_sequential"] = pool == nil or is_true(attr(pool, "Sequential"))
    local ps = {}
    for _, p in ipairs(pool and pool.kids or {}) do if p.name == "Pattern" then ps[#ps + 1] = p.text end end
    d[key .. "_scan"] = table.concat(ps, ", ")
  end
  local prml = kid(root, "PRML")
  d.prml_extras_lstg2 = prml and attr(prml, "ExtrasActiveAtLstg2") or "2and3"
  local secl = kid(root, "SECL")
  d.secl_disable_lstg3 = secl and is_true(attr(secl, "DisableAtLstg3")) or false
  if d.author == (ctx.package and ctx.package.author or nil) then d.author = "" end
  if #unknown > 0 then upfit.warn("VCF elements Upfit does not edit (not kept): " .. table.concat(unknown, ", ")) end
  return d
end

-- ---------------------------------------------------------------- validate --

local function finding(sev, code, msg, field, item)
  return { severity = sev, code = code, message = msg, form = "els", field = field, item = item }
end

local function model_extras(ctx)
  local m = {}
  for _, e in ipairs(ctx.extras or {}) do m[e.number] = e end
  return m
end

local function group_of(n)
  for key, list in pairs(V.GROUP_EXTRAS) do
    for _, x in ipairs(list) do if x == n then return key end end
  end
  return nil
end

function V.validate(ctx, d)
  local out = {}
  local me = model_extras(ctx)
  local any = false
  local name = V.file_name(ctx, d)
  if name == "" or name:find("[^%w_%-]") then
    out[#out + 1] = finding("error", "ELS/E2", "VCF file name `" .. name .. "` must be letters, digits, _ or - (ELS matches it to the spawn name)", "vcf_name")
  elseif (d.vcf_name or "") ~= "" and string.lower(name) ~= string.lower(ctx.model_name) then
    out[#out + 1] = finding("warning", "ELS/W1", "VCF file name `" .. name .. "` differs from the model name `" .. ctx.model_name .. "`: ELS-FiveM loads a VCF for the model whose spawn name equals the file name", "vcf_name")
  end
  for i, r in ipairs(d.extras or {}) do
    local n = i
    if r.controlled then
      any = true
      if not me[n] then
        out[#out + 1] = finding("error", "ELS/E1", string.format("extra %d is ELS-controlled but the model has no extra_%d", n, n), "extras", i - 1)
      end
      if r.env and (tonumber(r.ox) or 0) == 0 and (tonumber(r.oy) or 0) == 0 and (tonumber(r.oz) or 0) == 0 then
        out[#out + 1] = finding("warning", "ELS/W2", string.format("extra %d casts an environment light but has no offsets (the light sits inside the extra)", n), "extras", i - 1)
      end
      if r.env and (r.color or "") == "" then
        out[#out + 1] = finding("warning", "ELS/W3", string.format("extra %d casts an environment light without a colour (ELS-FiveM falls back to red)", n), "extras", i - 1)
      end
      if not group_of(n) and n ~= 11 and n ~= 12 then
        out[#out + 1] = finding("info", "ELS/I1", string.format("extra %d is ELS-controlled but outside the ELS-FiveM light groups (1-4 primary, 5-6 warning, 7-9 secondary)", n), "extras", i - 1)
      end
    elseif me[n] and me[n].has_light then
      out[#out + 1] = finding("info", "ELS/I2", string.format("model extra %d carries lights but is not ELS-controlled", n), "extras", i - 1)
    end
  end
  if not any then out[#out + 1] = finding("warning", "ELS/W4", "no extra is ELS-controlled: ELS will not switch any light", "extras") end
  local fivem = (d.targets or "both") ~= "lml"
  for key, tag in pairs({ wrnl = "WRNL", prml = "PRML", secl = "SECL" }) do
    local fmt = string.lower(d[key .. "_format"] or "")
    local range = (V.FIVEM_RANGE[fmt] or {})[key]
    if fivem and V.FIVEM_RANGE[fmt] == nil then
      out[#out + 1] = finding("warning", "ELS/W5", tag .. " lighting format `" .. s(d[key .. "_format"]) .. "` has no pattern runner in ELS-FiveM (leds, traf, chp)", key .. "_format")
    elseif fivem and range == nil then
      out[#out + 1] = finding("warning", "ELS/W5", tag .. " lighting format `" .. fmt .. "` has no " .. tag .. " patterns in ELS-FiveM", key .. "_format")
    end
    for _, lst in ipairs({ "_presets", "_forced" }) do
      for j, r in ipairs(d[key .. lst] or {}) do
        local p = s(r.pattern)
        if not p:match("^%d+$") then
          out[#out + 1] = finding("error", "ELS/E3", tag .. " " .. s(r.slot) .. ": pattern `" .. p .. "` is not a number", key .. lst, j - 1)
        elseif r.enabled and range and fivem and (tonumber(p) < 1 or tonumber(p) > range) then
          out[#out + 1] = finding("warning", "ELS/W6", string.format("%s %s: pattern %s is outside ELS-FiveM's %s patterns 1-%d (single-player ELS has its own table)", tag, s(r.slot), p, fmt, range), key .. lst, j - 1)
        end
      end
    end
    for p in s(d[key .. "_scan"]):gmatch("[^,%s]+") do
      if not p:match("^%d+$") then out[#out + 1] = finding("error", "ELS/E3", tag .. " scan pool: `" .. p .. "` is not a number", key .. "_scan") end
    end
  end
  return out
end

-- ----------------------------------------------------------------- preview --

local function seq_from(fn)
  local v = 0
  for step = 0, 31 do if fn(step) then v = v | (1 << (31 - step)) end end
  return v
end

-- sequencer of extra index i (0-based) of n in a group, per preview style
function V.style_seq(style, i, n)
  if style == "steady" or style == "project" then return 0xFFFFFFFF end
  local left = i < (n + 1) // 2
  if style == "wigwag" then return left and 0xCCCCCCCC or 0x33333333 end
  if style == "quad" then return left and 0xAA00AA00 or 0x00AA00AA end
  if style == "alternate" then return (i % 2 == 0) and 0xAAAAAAAA or 0x55555555 end
  -- sweep
  return seq_from(function(step) return (step // 2) % math.max(n, 1) == i end)
end

local function project_seq(ctx, siren)
  local ss = ctx.siren_setting_full
  local r = ss and ss.sirens and ss.sirens[siren]
  if not r then return nil end
  if r.flash then return r.flashiness.sequencer, r.flashiness.multiples end
  if r.rotate then return r.rotation.sequencer, r.rotation.multiples end
  return 0xFFFFFFFF, 1
end

-- groups lit at stage n (ELS-FiveM client/util.lua: 1 = secondary, 2 = + primary, 3 = + warning)
function V.stage_groups(d, n)
  local g = {}
  if n >= 1 then g.secl = true end
  if n >= 2 then g.prml = true end
  if n >= 3 then g.wrnl = true end
  if n >= 3 and d.secl_disable_lstg3 then g.secl = nil end
  return g
end

function V.preview_states(ctx, d)
  local me = model_extras(ctx)
  local controlled = {}
  for i, r in ipairs(d.extras or {}) do if r.controlled then controlled[#controlled + 1] = i end end
  local states = { { id = "off", label = "Lights off", extras_off = controlled, help = "Every ELS-controlled extra off." } }
  local bpm = math.tointeger(d.preview_bpm) or 480
  for n = 1, 3 do
    local groups = V.stage_groups(d, n)
    local on, off, lit, tracks, siren_tracks, notes = {}, {}, {}, {}, {}, {}
    for _, key in ipairs({ "prml", "wrnl", "secl" }) do
      local members = {}
      for _, x in ipairs(V.GROUP_EXTRAS[key]) do
        local r = (d.extras or {})[x]
        if r and r.controlled then members[#members + 1] = x end
      end
      if groups[key] and #members > 0 then
        local style = d[key .. "_preview"] or V.PREVIEW_DEFAULT[key]
        local pr = by_slot(d[key .. "_presets"], "Lstg" .. n)
        notes[#notes + 1] = string.upper(key) .. (pr and (" pattern " .. s(pr.pattern)) or "") .. " shown as " .. style
        for i, x in ipairs(members) do
          on[#on + 1] = x
          local seq = V.style_seq(style, i - 1, #members)
          tracks[#tracks + 1] = { id = x, sequencer = seq }
          local col = V.RGB[(d.extras[x].color or "")]
          for _, sn in ipairs(me[x] and me[x].sirens or {}) do
            lit[#lit + 1] = sn
            if style == "project" then
              local ps, mult = project_seq(ctx, sn)
              siren_tracks[#siren_tracks + 1] = { id = sn, sequencer = ps or seq, multiples = mult or 1 }
            else
              siren_tracks[#siren_tracks + 1] = { id = sn, sequencer = seq, multiples = 1, color = col }
            end
          end
        end
      else
        for _, x in ipairs(members) do off[#off + 1] = x end
      end
    end
    for _, x in ipairs(controlled) do
      if not group_of(x) then off[#off + 1] = x end
    end
    states[#states + 1] = {
      id = "stage" .. n, label = "Stage " .. n,
      extras_on = on, extras_off = off, sirens_lit = lit,
      help = "ELS light stage " .. n .. ": " .. (#notes > 0 and table.concat(notes, "; ") or "no ELS-controlled extras in the active groups"),
      pattern = { bpm = bpm, extras = tracks, sirens = siren_tracks,
                  note = "approximation: ELS's own numbered patterns are not reproduced" },
    }
  end
  if d.takedowns_use and d.extras[11] and d.extras[11].controlled then
    states[#states + 1] = { id = "takedowns", label = "Takedowns (extra 11)", extras_on = { 11 }, help = "ELS-FiveM draws the takedown light from extra 11." }
  end
  if d.scene_use and d.extras[12] and d.extras[12].controlled then
    states[#states + 1] = { id = "scene", label = "Scene lights (extra 12)", extras_on = { 12 }, help = "ELS-FiveM draws the scene light from extra 12." }
  end
  return states
end

-- ----------------------------------------------------------------- actions --

local function nearest_color(hex)
  if not hex then return "" end
  local r, g, bb = tonumber(hex:sub(2, 3), 16), tonumber(hex:sub(4, 5), 16), tonumber(hex:sub(6, 7), 16)
  if not (r and g and bb) then return "" end
  local best, bd = "", math.huge
  for name, h in pairs(V.RGB) do
    local r2, g2, b2 = tonumber(h:sub(2, 3), 16), tonumber(h:sub(4, 5), 16), tonumber(h:sub(6, 7), 16)
    local dd = (r - r2) ^ 2 + (g - g2) ^ 2 + (bb - b2) ^ 2
    if dd < bd or (dd == bd and name < best) then best, bd = name, dd end
  end
  return best
end

function V.action(id, ctx, data)
  local d = data.els or {}
  local me = model_extras(ctx)
  local msgs = {}
  if id == "offsets_from_nodes" then
    local pos = {}
    for _, n in ipairs(ctx.nodes or {}) do pos[n.name] = n.position end
    local done = 0
    for i, r in ipairs(d.extras or {}) do
      if r.at and r.at ~= "" then
        local p, e = pos[r.at], me[i]
        if p and e then
          r.ox = math.floor((p[1] - e.position[1]) * 100 + 0.5) / 100
          r.oy = math.floor((p[2] - e.position[2]) * 100 + 0.5) / 100
          r.oz = math.floor((p[3] - e.position[3]) * 100 + 0.5) / 100
          done = done + 1
        else
          msgs[#msgs + 1] = { severity = "warning", code = "ELS/A1", message = string.format("extra %d: %s", i, e and ("node " .. r.at .. " not found") or ("the model has no extra_" .. i)), form = "els", field = "extras", item = i - 1 }
        end
      end
    end
    msgs[#msgs + 1] = { severity = "info", code = "ELS/A0", message = done .. " offsets set from picked nodes" }
  elseif id == "light_extras" then
    local cols = {}
    for _, sn in ipairs(ctx.sirens or {}) do cols[sn.number] = sn.color end
    local done = 0
    for i, r in ipairs(d.extras or {}) do
      local e = me[i]
      if e and e.has_light and not r.controlled then
        r.controlled = true
        if (r.color or "") == "" and e.sirens and e.sirens[1] then r.color = nearest_color(cols[e.sirens[1]]) end
        done = done + 1
      end
    end
    msgs[#msgs + 1] = { severity = "info", code = "ELS/A0", message = done .. " light extras marked ELS-controlled" }
  end
  return { data = { els = d }, messages = msgs }
end

-- ------------------------------------------------------------ library parts --

local GROUPS = { "prml", "wrnl", "secl" }

local function in_group(key, n)
  for _, x in ipairs(V.GROUP_EXTRAS[key]) do if x == n then return true end end
  return false
end

local function used_row(r)
  return r and (r.controlled or r.env or s(r.color) ~= "" or r.at ~= nil or (r.ox or 0) ~= 0 or (r.oy or 0) ~= 0 or (r.oz or 0) ~= 0)
end

-- The part's rows of the extras table, and the pattern settings of the groups they are in.
function V.part_data(d, part)
  local rows, numbers, out = {}, {}, {}
  for _, n in ipairs(part.extras) do
    local r = by_slot(d.extras, V.EXTRA_SLOTS[n])
    if used_row(r) then
      rows[#rows + 1], numbers[#numbers + 1] = r, n
      for _, g in ipairs(GROUPS) do
        if in_group(g, n) then
          for k, v in pairs(d) do if k:sub(1, #g + 1) == g .. "_" then out[k] = v end end
        end
      end
    end
  end
  if #rows == 0 then return nil end
  out.extras = rows
  return { els = out, uses = { extras = numbers } }
end

function V.merge_part(form, mine, part)
  local theirs = part.data.els or {}
  local to = {}
  for _, m in ipairs(part.extras) do to[m.from] = m.to end
  local filled, skipped, conflicts, stays = {}, {}, {}, {}
  local function note(list, m) list[#list + 1] = { field = "extras", message = m } end
  local rows = {}
  for i = 1, 12 do rows[i] = by_slot(mine.extras, V.EXTRA_SLOTS[i]) or { slot = V.EXTRA_SLOTS[i], controlled = false, env = false, color = "", ox = 0, oy = 0, oz = 0 } end
  for _, r in ipairs(theirs.extras or {}) do
    local from = tonumber(s(r.slot):match("%d+$"))
    local n = to[from]
    if not n or n > 12 then
      note(skipped, "Extra " .. s(from) .. " of the part has no number in this project")
    else
      for _, g in ipairs(GROUPS) do if in_group(g, from) and in_group(g, n) then stays[g] = true end end
      if used_row(rows[n]) then
        note(conflicts, "Extra " .. n .. ": kept your settings")
      else
        r.slot = V.EXTRA_SLOTS[n]
        rows[n] = r
        note(filled, "Extra " .. n .. (n ~= from and (" (extra " .. from .. " of the part)") or ""))
      end
    end
  end
  local skip = { "extras" }
  for _, g in ipairs(GROUPS) do
    local had = false
    for k in pairs(theirs) do
      if not stays[g] and k:sub(1, #g + 1) == g .. "_" then skip[#skip + 1], had = k, true end
    end
    if had then skipped[#skipped + 1] = { field = g .. "_format", message = "Patterns of the group " .. g:upper() .. ": the part's extras are in another group here" } end
  end
  local r = upfit.merge_form(form, mine, theirs, { skip = skip })
  for _, n in ipairs(r.filled) do filled[#filled + 1] = n end
  for _, n in ipairs(r.conflicts) do conflicts[#conflicts + 1] = n end
  r.data.extras = rows
  return { data = { els = r.data }, filled = filled, skipped = skipped, conflicts = conflicts }
end

return V
