-- DLS vehicle XML generator / importer / validator / preview (own code, MIT).
--
-- Whitespace policy of the generated file: XML declaration, a header comment, one
-- element per line, TAB indentation, CRLF line ends, empty text elements written as
-- `<SirenUI></SirenUI>` (the template's form), carcols value elements `<x value="1" />`.
-- DLS 1.x: every element its XmlSerializer classes read is always written (empty when unset),
-- because DLS calls string methods on several of them without a null check. DLS 2
-- takes a missing element as "leave it alone", so only what the form sets is written.

local D = {}

D.STAGES = { "Stage1", "Stage2", "Stage3", "CustomStage1", "CustomStage2" }
D.STAGE_DEFAULTS = {
  { slot = "Stage1", use = true, source = "project", vanilla = "", lit = "", bpm = 0 },
  { slot = "Stage2", use = true, source = "project", vanilla = "", lit = "", bpm = 0 },
  { slot = "Stage3", use = true, source = "project", vanilla = "", lit = "", bpm = 0 },
  { slot = "CustomStage1", use = false, source = "project", vanilla = "", lit = "", bpm = 0, empty = true },
  { slot = "CustomStage2", use = false, source = "project", vanilla = "", lit = "", bpm = 0, empty = true },
}
D.TA_KEYS = { "L", "EL", "CL", "C", "CR", "ER", "R" }
-- heads per TA type, left to right (template comment block "Left Side of Vehicle [...]")
D.TA_HEADS = { three = { "L", "C", "R" }, four = { "L", "CL", "CR", "R" }, five = { "L", "CL", "C", "CR", "R" }, six = { "L", "EL", "CL", "CR", "ER", "R" } }

local function s(v) if v == nil then return "" end return tostring(v) end
local function b(v) return v and "true" or "false" end
local function el(name, kids, attrs) return { name = name, attrs = attrs or {}, kids = kids or {} } end
local function tx(name, value) return { name = name, attrs = {}, kids = {}, text = s(value), pair = true } end

local function copy(t)
  if type(t) ~= "table" then return t end
  local o = {}
  for k, v in pairs(t) do o[k] = copy(v) end
  return o
end

-- the file format; projects from older versions have no `format` and get DLS 2
local function v1(d) return d.format == "1" end

function D.file_name(ctx, d)
  local n = d.file_name or ""
  if n == "" then n = ctx.model_name end
  return (n:gsub("%.xml$", ""))
end

-- "1-6, 9" -> set, or nil + error
function D.parse_lit(t)
  t = s(t)
  if t:match("^%s*$") then return nil end
  local set = {}
  for part in t:gmatch("[^,]+") do
    local a, z = part:match("^%s*(%d+)%s*%-%s*(%d+)%s*$")
    if a then
      for i = tonumber(a), tonumber(z) do set[i] = true end
    else
      local n = part:match("^%s*(%d+)%s*$")
      if not n then return nil, "`" .. part .. "` is not a siren number or range" end
      set[tonumber(n)] = true
    end
  end
  return set
end

-- the siren setting a stage row plays, or nil + reason
function D.stage_setting(ctx, row)
  local src = row.source or "project"
  local st
  if src == "project" then
    st = copy(ctx.siren_setting_full)
    if not st then return nil, "the project has no siren setting (Lighting tab)" end
  elseif src == "vanilla" or src == "pattern" then
    local id = tonumber(row.vanilla or "")
    local v = id and upfit.vanilla_siren(id)
    if not v then return nil, "no vanilla siren setting picked" end
    if src == "vanilla" then
      st = v
    else
      st = copy(ctx.siren_setting_full)
      if not st then return nil, "the project has no siren setting (Lighting tab)" end
      for i, r in ipairs(st.sirens) do
        local p = v.sirens[i]
        if p then
          r.flashiness.sequencer, r.flashiness.multiples = p.flashiness.sequencer, p.flashiness.multiples
          r.rotation.sequencer, r.rotation.multiples = p.rotation.sequencer, p.rotation.multiples
          r.flash, r.rotate = p.flash, p.rotate
        else
          r.flashiness.sequencer, r.rotation.sequencer = 0, 0
        end
      end
      st.sequencer_bpm = v.sequencer_bpm
    end
  elseif src == "imported" then
    st = copy(row.imported)
    if type(st) ~= "table" or not st.sirens then return nil, "nothing imported for this stage" end
  else
    return nil, "unknown source " .. s(src)
  end
  local lit, err = D.parse_lit(row.lit)
  if err then return nil, err end
  if lit then
    for i, r in ipairs(st.sirens) do
      if not lit[i] then r.flashiness.sequencer, r.rotation.sequencer = 0, 0 end
    end
  end
  if (tonumber(row.bpm) or 0) > 0 then st.sequencer_bpm = math.tointeger(row.bpm) end
  return st
end

local function lit_numbers(st)
  local out = {}
  for i, r in ipairs(st.sirens or {}) do
    local on = (r.flash and r.flashiness.sequencer ~= 0) or (r.rotate and r.rotation.sequencer ~= 0) or (not r.flash and not r.rotate)
    if on then out[#out + 1] = i end
  end
  return out
end

-- -------------------------------------------------------- traffic advisor flashing --

local function seq_from(fn)
  local v = 0
  for step = 0, 31 do if fn(step) then v = v | (1 << (31 - step)) end end
  return v
end

D.TA_DIRS = { { id = "left", name = "TA Left" }, { id = "diverge", name = "TA Diverge" }, { id = "right", name = "TA Right" } }

-- sequencer of head `j` (0 = left) of `n`
function D.ta_sequence(dir, j, n)
  return seq_from(function(step)
    local t = step // 2
    if dir == "left" then return t % n == n - 1 - j end
    if dir == "right" then return t % n == j end
    local mid = (n - 1) / 2
    return math.floor(math.abs(j - mid) + 0.5) == t % (math.floor(mid + 0.5) + 1)
  end)
end

-- siren numbers of the advisor's heads, left to right
local function ta_sirens(d)
  local nums = {}
  for _, k in ipairs(D.TA_HEADS[d.ta_type or "off"] or {}) do
    local v = d["ta_" .. string.lower(k)]
    if v then nums[#nums + 1] = v end
  end
  return nums
end

-- "1, 4" -> { [1] = true, [4] = true }
local function stage_set(v)
  local set = {}
  for n in s(v):gmatch("%d+") do set[tonumber(n)] = true end
  return set
end

-- ------------------------------------------------------------------ render, DLS 2 --

D.STAGE_NAMES = { "Stage 1", "Stage 2", "Stage 3", "Custom 1", "Custom 2" }

-- `cycle`, `toggle` ... are key names DLS 2 looks up in its DLS.ini; all of these are in the
-- DLS.ini it ships with (an unknown one is only logged and does nothing)
local function group(tag, item, name, keys, exclusive, rows)
  local attrs = { { "name", name } }
  for _, k in ipairs(keys) do attrs[#attrs + 1] = k end
  attrs[#attrs + 1] = { "exclusive", b(exclusive) }
  local kids = {}
  for _, r in ipairs(rows) do kids[#kids + 1] = { name = item, attrs = r.attrs or {}, kids = {}, text = r.text } end
  return el(tag, { el(item .. "s", kids) }, attrs)
end

local function yields(on) return el("Yield", nil, { { "enabled", b(on) } }) end

-- a tone is a sound name, or `sound set:sound name`
local function sound(v)
  local set, name = v:match("^([^:]+):(.+)$")
  return { name = "Sound", attrs = set and { { "soundset", set } } or {}, kids = {}, text = name or v }
end

local function audio(d)
  local modes, sirens, groups, names = {}, {}, {}, {}
  if s(d.horn) ~= "" then
    modes[1] = el("AudioMode", { sound(d.horn) }, { { "name", "Horn" } })
  end
  for i = 1, 4 do
    local tone = s(d["tone" .. i])
    if tone ~= "" then
      local name = "Siren " .. i
      modes[#modes + 1] = el("AudioMode", { yields(true), sound(tone) }, { { "name", name } })
      local attrs = {}
      if i <= 3 then attrs[1] = { "toggle", "AUDIO_SIREN" .. i } end -- DLS.ini has no key for a fourth tone: cycling reaches it
      if i == 1 then attrs[2] = { "hold", "AUDIO_SIREN1_MANUAL" } end
      sirens[#sirens + 1] = { text = name, attrs = attrs }
      names[#names + 1] = name
    end
  end
  if #modes == 0 then return nil end
  if #sirens > 0 then
    groups[1] = group("AudioControlGroup", "AudioMode", "Siren", { { "cycle", "CYCLE_SIREN" }, { "rev_cycle", "REVERSE_CYCLE_SIREN" }, { "toggle", "TOGGLE_SIREN" } }, true, sirens)
  end
  if s(d.horn) ~= "" then
    local rows = { { text = "Horn", attrs = { { "hold", "AUDIO_HORN" } } } }
    -- an exclusive group silences every mode it lists: that is how the horn interrupts the siren
    if d.horn_interrupts and #names > 0 then rows[2] = { text = table.concat(names, ",") } end
    groups[#groups + 1] = group("AudioControlGroup", "AudioMode", "Horn", {}, true, rows)
  end
  return el("Audio", { el("AudioModes", modes), el("AudioControlGroups", groups) })
end

local function render2(ctx, d)
  local modes, stages, used = {}, {}, {}
  for i, slot in ipairs(D.STAGES) do
    local row = (d.stages or {})[i] or D.STAGE_DEFAULTS[i]
    if row.use then
      local st, err = D.stage_setting(ctx, row)
      if not st then error(slot .. ": " .. err, 0) end
      used[i] = true
      modes[#modes + 1] = el("Mode", { yields(i == 3), upfit.siren_block(st, { tag = "SirenSettings", drop_id_name = true, siren_comments = true }) }, { { "name", D.STAGE_NAMES[i] } })
    end
  end
  local nums, ta, auto = ta_sirens(d), {}, nil
  if #nums > 0 then
    -- off while one of these stages is on; a stage that is not in the file would keep it off for good
    local off = {}
    for i in pairs(stage_set(d.ta_auto_disable)) do if used[i] then off[#off + 1] = i end end
    table.sort(off)
    for _, dir in ipairs(D.TA_DIRS) do
      if dir.id == "diverge" or not d.ta_diverge_only then
        local kids, seq = {}, {}
        if #off > 0 then
          local req = {}
          for j, i in ipairs(off) do req[j] = el("LightMode", nil, { { "name", D.STAGE_NAMES[i] }, { "active", "false" } }) end
          kids[1] = el("Requirements", req)
        end
        local seen = {} -- DLS 2.1 drops the whole file when a siren comes twice
        for j, n in ipairs(nums) do
          if not seen[n] then seq[#seq + 1] = el("Item", nil, { { "id", tostring(n) }, { "sequence", upfit.bits(D.ta_sequence(dir.id, j - 1, #nums)) } }) end
          seen[n] = true
        end
        kids[#kids + 1] = el("Sequences", seq)
        modes[#modes + 1] = el("Mode", kids, { { "name", dir.name } })
        ta[#ta + 1] = { text = dir.name }
        if dir.id == d.ta_direction or (dir.id == "diverge" and not auto) then auto = dir.name end
      end
    end
  end
  local with_ta = stage_set(d.ta_auto_enable)
  for i = 1, #D.STAGES do
    if used[i] then
      stages[#stages + 1] = { text = D.STAGE_NAMES[i] .. ((auto and with_ta[i]) and ("," .. auto) or ""), attrs = i == 3 and { { "toggle", "TOGGLE_STAGE3" } } or {} }
    end
  end
  local groups = {}
  if #stages > 0 then
    groups[1] = group("ControlGroup", "Mode", "Stages", { { "cycle", "CYCLE_STAGES" }, { "rev_cycle", "REVERSE_CYCLE_STAGES" }, { "toggle", "TOGGLE_STAGES" } }, true, stages)
  end
  if #ta > 0 then
    groups[#groups + 1] = group("ControlGroup", "Mode", "TA", { { "cycle", "CYCLE_TA" }, { "rev_cycle", "REVERSE_CYCLE_TA" } }, true, ta)
  end
  local kids = { audio(d) }
  kids[#kids + 1] = el("Modes", modes)
  kids[#kids + 1] = el("ControlGroups", groups)
  return upfit.xml_write(el("Model", kids, { { "vehicles", ctx.model_name } }),
    { indent = "\t", newline = "\r\n", declaration = '<?xml version="1.0" encoding="UTF-8"?>',
      comment = " DLS 2 VEHICLE CONFIGURATION FILE - generated by Upfit (DLS add-on) " })
end

-- ---------------------------------------------------------------- render, DLS 1.x --

function D.render(ctx, d)
  if not v1(d) then return render2(ctx, d) end
  local kids = {}
  if d.keep_stage_settings then
    local ss = {}
    for _, p in ipairs(d.stage_settings or {}) do ss[#ss + 1] = tx(p.name, p.text) end
    kids[#kids + 1] = el("StageSettings", ss)
  end
  kids[#kids + 1] = el("SpecialModes", {
    tx("SirenUI", d.siren_ui), tx("PresetSirenOnLeaveVehicle", d.preset_on_leave),
    el("WailSetup", { tx("WailSetupEnabled", b(d.wail_enabled)), tx("WailLightStage", d.wail_light_stage), tx("WailSirenTone", d.wail_siren_tone) }),
    el("SteadyBurn", { tx("SteadyBurnEnabled", b(d.steady_enabled)), tx("Pattern", d.steady_pattern), tx("Sirens", d.steady_sirens) }),
  })
  local snd = { tx("Tone1", d.tone1), tx("Tone2", d.tone2), tx("Tone3", d.tone3), tx("Tone4", d.tone4), tx("Horn", d.horn), tx("AirHornInterruptsSiren", b(d.horn_interrupts)) }
  if (d.kill_override or "") ~= "" then snd[#snd + 1] = tx("SirenKillOverride", d.kill_override) end
  kids[#kids + 1] = el("SoundSettings", snd)
  local ta = { tx("Type", d.ta_type), tx("DivergeOnly", b(d.ta_diverge_only)), tx("AutoEnableStages", d.ta_auto_enable),
               tx("DefaultEnabledDirection", d.ta_direction), tx("AutoDisableStages", d.ta_auto_disable) }
  if (d.ta_group or "") ~= "" then ta[#ta + 1] = tx("TAgroup", d.ta_group) end
  if (d.ta_pattern or "") ~= "" then ta[#ta + 1] = tx("DefaultTApattern", d.ta_pattern) end
  for _, k in ipairs(D.TA_KEYS) do
    local v = d["ta_" .. string.lower(k)]
    if v == nil then v = d["ta_raw_" .. string.lower(k)] end
    ta[#ta + 1] = tx(k, v)
  end
  kids[#kids + 1] = el("TrafficAdvisory", ta)
  local sirens = {}
  for i, slot in ipairs(D.STAGES) do
    local row = (d.stages or {})[i] or D.STAGE_DEFAULTS[i]
    if row.use then
      local st, err = D.stage_setting(ctx, row)
      if not st then error(slot .. ": " .. err, 0) end
      sirens[#sirens + 1] = upfit.siren_block(st, { tag = slot, drop_id_name = true, siren_comments = true })
    elseif row.empty then
      sirens[#sirens + 1] = el(slot)
    end
  end
  kids[#kids + 1] = el("Sirens", sirens)
  return upfit.xml_write({ name = "Model", attrs = {}, kids = kids },
    { indent = "\t", newline = "\r\n", declaration = '<?xml version="1.0" encoding="UTF-8"?>',
      comment = " DLS 1.x VEHICLE CONFIGURATION FILE - generated by Upfit (DLS add-on) " })
end

function D.export(ctx, d, layout)
  if layout ~= "lml" then return {} end
  return { { path = "gamefiles/plugins/DLS/" .. D.file_name(ctx, d) .. ".xml", contents = D.render(ctx, d) } }
end

-- ------------------------------------------------------------------ import --

local function kid(n, name)
  for _, k in ipairs(n and n.kids or {}) do if k.name == name then return k end end
  return nil
end
local function t(n, name) local k = kid(n, name) return k and k.text or nil end
local function is_true(v) return v ~= nil and string.lower(v) == "true" end

function D.import(text, ctx)
  local ok, root = pcall(upfit.xml_parse, text)
  if not ok then error("not a readable XML file: " .. tostring(root), 0) end
  if root.name ~= "Model" then error("not a DLS vehicle file: the root element is <" .. root.name .. ">, expected <Model>", 0) end
  if root.attrs.vehicles or kid(root, "Modes") or kid(root, "ControlGroups") or kid(root, "Audio") then
    local d, notes = require("import2").read(root, text, ctx, D)
    for _, n in ipairs(notes) do upfit.warn(n) end
    return d
  end
  local d, unknown = { format = "1" }, {}
  upfit.warn("this is a DLS 1.x file, so File format is now DLS 1.x. Set it to DLS 2 to write the same stages for DLS 2")
  local known = { StageSettings = true, SpecialModes = true, SoundSettings = true, TrafficAdvisory = true, Sirens = true }
  for _, k in ipairs(root.kids) do if not known[k.name] then unknown[#unknown + 1] = k.name end end
  local ss = kid(root, "StageSettings")
  d.keep_stage_settings = ss ~= nil
  d.stage_settings = {}
  for _, k in ipairs(ss and ss.kids or {}) do d.stage_settings[#d.stage_settings + 1] = { name = k.name, text = k.text } end
  local sm = kid(root, "SpecialModes")
  d.siren_ui = t(sm, "SirenUI") or ""
  d.preset_on_leave = t(sm, "PresetSirenOnLeaveVehicle") or "none"
  if d.preset_on_leave == "" then d.preset_on_leave = "none" end
  local w = kid(sm, "WailSetup")
  d.wail_enabled = is_true(t(w, "WailSetupEnabled"))
  d.wail_light_stage = t(w, "WailLightStage") or ""
  d.wail_siren_tone = t(w, "WailSirenTone") or ""
  local sb = kid(sm, "SteadyBurn")
  d.steady_enabled = is_true(t(sb, "SteadyBurnEnabled"))
  d.steady_pattern = t(sb, "Pattern") or ""
  d.steady_sirens = t(sb, "Sirens") or ""
  local so = kid(root, "SoundSettings")
  for i = 1, 4 do d["tone" .. i] = t(so, "Tone" .. i) or "" end
  d.horn = t(so, "Horn") or ""
  d.horn_interrupts = is_true(t(so, "AirHornInterruptsSiren"))
  d.kill_override = t(so, "SirenKillOverride") or ""
  local ta = kid(root, "TrafficAdvisory")
  d.ta_type = t(ta, "Type") or "off"
  d.ta_diverge_only = is_true(t(ta, "DivergeOnly"))
  d.ta_auto_enable = t(ta, "AutoEnableStages") or ""
  d.ta_direction = t(ta, "DefaultEnabledDirection") or ""
  d.ta_auto_disable = t(ta, "AutoDisableStages") or ""
  d.ta_group = t(ta, "TAgroup") or ""
  d.ta_pattern = t(ta, "DefaultTApattern") or ""
  for _, k in ipairs(D.TA_KEYS) do
    local v = t(ta, k) or ""
    local n = math.tointeger(tonumber(v))
    if n then
      d["ta_" .. string.lower(k)] = n
    elseif v ~= "" then
      d["ta_raw_" .. string.lower(k)] = v
      upfit.warn("TrafficAdvisory/" .. k .. " = `" .. v .. "` is not a siren number (DLS reads a siren number here); kept as is")
    end
  end
  d.stages = {}
  local sir = kid(root, "Sirens")
  for i, slot in ipairs(D.STAGES) do
    local row = { slot = slot, use = false, source = "project", vanilla = "", lit = "", bpm = 0 }
    local node = kid(sir, slot)
    if node and #node.kids > 0 then
      local okb, st, missing = pcall(upfit.siren_from_block, node)
      if not okb then error(slot .. ": " .. tostring(st), 0) end
      row.use, row.source, row.imported = true, "imported", st
      if #missing > 0 then upfit.warn(slot .. ": missing " .. table.concat(missing, ", ") .. " (Upfit defaults used)") end
    elseif node then
      row.empty = true
    end
    d.stages[i] = row
  end
  for _, k in ipairs(sir and sir.kids or {}) do
    local found = false
    for _, slot in ipairs(D.STAGES) do if k.name == slot then found = true end end
    if not found then unknown[#unknown + 1] = "Sirens/" .. k.name end
  end
  if #unknown > 0 then upfit.warn("DLS elements Upfit does not edit (not kept): " .. table.concat(unknown, ", ")) end
  return d
end

-- ---------------------------------------------------------------- validate --

local function finding(sev, code, msg, field, item)
  return { severity = sev, code = code, message = msg, form = "dls", field = field, item = item }
end

local function stage_list_ok(v)
  v = s(v)
  if v:match("^%s*$") then return true end
  for part in v:gmatch("[^,]+") do
    local n = tonumber(part:match("^%s*(%d+)%s*$") or "")
    if not n or n < 1 or n > 5 then return false end
  end
  return true
end

function D.validate(ctx, d)
  local out = {}
  local name = D.file_name(ctx, d)
  local old = v1(d)
  if name == "" or name:find("[^%w_%-]") then
    out[#out + 1] = finding("error", "DLS/E7", "file name `" .. name .. "` must be letters, digits, _ or -" .. (old and " (DLS uses it as the model name)" or ""), "file_name")
  elseif not old and ctx.model_name:find("[%s,]") then
    out[#out + 1] = finding("error", "DLS/E7", "the car's model name `" .. ctx.model_name .. "` has a space or a comma: DLS 2 would read it as another car", "file_name")
  elseif old and string.lower(name) ~= string.lower(ctx.model_name) then
    out[#out + 1] = finding("warning", "DLS/W5", "file name `" .. name .. "` differs from the model name `" .. ctx.model_name .. "`: DLS applies the file to the model whose name hashes like the file name", "file_name")
  end
  local bones, limit = {}, (ctx.siren_setting and ctx.siren_setting.limit) or 20
  for _, sn in ipairs(ctx.sirens or {}) do if sn.has_bone then bones[sn.number] = true end end
  local any_main = false
  for i, row in ipairs(d.stages or {}) do
    if row.use then
      if i <= 3 then any_main = true end
      local st, err = D.stage_setting(ctx, row)
      if not st then
        out[#out + 1] = finding("error", "DLS/E1", s(row.slot) .. ": " .. err, "stages", i - 1)
      else
        local missing = {}
        for _, n in ipairs(lit_numbers(st)) do if not bones[n] then missing[#missing + 1] = n end end
        if #missing > 0 then
          out[#out + 1] = finding("warning", "DLS/W1", s(row.slot) .. ": sirens " .. table.concat(missing, ", ") .. " flash but the model has no siren bone for them", "stages", i - 1)
        end
        if #st.sirens > limit then
          out[#out + 1] = finding("warning", "DLS/W2", string.format("%s: %d sirens, more than the project's limit %d (needs the siren limit adjuster)", s(row.slot), #st.sirens, limit), "stages", i - 1)
        end
      end
    end
  end
  if not any_main then out[#out + 1] = finding("warning", "DLS/W4", "Stage 1-3 are all unused: DLS offers no light stage for this vehicle", "stages") end
  local heads = D.TA_HEADS[d.ta_type or "off"]
  for _, k in ipairs(heads or {}) do
    local v = d["ta_" .. string.lower(k)]
    if v == nil then
      out[#out + 1] = finding("error", "DLS/E3", "traffic advisor type " .. d.ta_type .. " needs a siren for head " .. k, "ta_" .. string.lower(k))
    elseif not bones[v] then
      out[#out + 1] = finding("warning", "DLS/W6", "traffic advisor head " .. k .. ": siren " .. v .. " has no bone in the model", "ta_" .. string.lower(k))
    end
  end
  for _, f in ipairs({ "ta_auto_enable", "ta_auto_disable" }) do
    if not stage_list_ok(d[f]) then
      out[#out + 1] = finding("error", "DLS/E5", "`" .. s(d[f]) .. "` must be stage numbers 1-5 separated by commas (DLS parses each with int.Parse)", f)
    end
  end
  if not old then
    local lost = {}
    local function no(on, what) if on then lost[#lost + 1] = what end end
    no(s(d.siren_ui) ~= "", "siren UI folder")
    no((d.preset_on_leave or "none") ~= "none", "preset when leaving")
    no(d.wail_enabled, "wail setup")
    no(d.steady_enabled, "steady burn")
    no(s(d.kill_override) ~= "", "siren kill override")
    no(s(d.ta_group) ~= "" or s(d.ta_pattern) ~= "", "TA group and pattern")
    if #lost > 0 then
      out[#out + 1] = finding("warning", "DLS/W7", "not written, DLS 2 has no such setting: " .. table.concat(lost, ", ") .. ". Set File format to DLS 1.x if you use that version", "format")
    end
    local rows = ctx.siren_setting_full and ctx.siren_setting_full.sirens or {}
    local still = {}
    for _, n in ipairs(ta_sirens(d)) do if rows[n] and not rows[n].flash then still[#still + 1] = n end end
    if #still > 0 then
      out[#out + 1] = finding("warning", "DLS/W8", "traffic advisor sirens " .. table.concat(still, ", ") .. " have Flash switched off in the Lighting tab, so the arrow stays dark when no stage is on", "ta_type")
    end
  end
  local _, breaks = s(d.left_out):gsub("\n", "")
  if s(d.left_out):find("%S") then
    out[#out + 1] = finding("warning", "DLS/W9", (breaks + 1) .. " notes on what the imported DLS 2 file has that Upfit writes differently or not at all: read 'Notes on the imported file' before you export", "left_out")
  end
  if old then
    for _, f in ipairs({ "tone1", "tone2", "tone3", "tone4", "horn" }) do
      if s(d[f]):find(":", 1, true) then out[#out + 1] = finding("warning", "DLS/W10", "`" .. d[f] .. "` names a sound set: only DLS 2 has those", f) end
    end
  end
  if old and d.wail_enabled then
    if not (s(d.wail_light_stage):match("^%s*[1-5]%s*$")) then out[#out + 1] = finding("error", "DLS/E6", "wail setup needs a light stage 1-5", "wail_light_stage") end
    if not (s(d.wail_siren_tone):match("^%s*[1-5]%s*$")) then out[#out + 1] = finding("error", "DLS/E6", "wail setup needs a siren tone 1-5", "wail_siren_tone") end
  end
  if old and d.steady_enabled and not s(d.steady_pattern):match("^[01]+$") then
    out[#out + 1] = finding("warning", "DLS/W3", "steady-burn pattern should be 32 binary digits", "steady_pattern")
  end
  for i = 1, 4 do
    if s(d["tone" .. i]) == "" then out[#out + 1] = finding("info", "DLS/I1", "tone " .. i .. " is empty: DLS leaves that siren tone out", "tone" .. i) end
  end
  return out
end

-- ----------------------------------------------------------------- preview --

function D.preview_states(ctx, d)
  local states = { { id = "off", label = "Lights off", help = "No stage active." } }
  for i, row in ipairs(d.stages or {}) do
    if row.use then
      local st, err = D.stage_setting(ctx, row)
      if st then
        states[#states + 1] = {
          id = string.lower(row.slot), label = (i <= 3) and ("Stage " .. i) or ("Custom " .. (i - 3)),
          sirens_lit = lit_numbers(st),
          help = s(row.slot) .. ": " .. s(row.source) .. (row.vanilla ~= "" and (" " .. row.vanilla) or "") .. " at " .. s(st.sequencer_bpm) .. " BPM",
          pattern = { bpm = st.sequencer_bpm, time_multiplier = st.time_multiplier, siren_setting = st,
                      note = "plays the stage's own siren block" },
        }
      else
        states[#states + 1] = { id = string.lower(row.slot), label = row.slot .. " (not playable)", help = err }
      end
    end
  end
  local nums = ta_sirens(d)
  -- DLS 2 plays the sequences in the file at the car's own speed; DLS 1.x takes them from its group files
  local bpm, note = 480, "approximation: DLS takes TA patterns from plugins/DLS/Traffic Advisory/"
  if not v1(d) then
    bpm, note = ctx.siren_setting_full and ctx.siren_setting_full.sequencer_bpm or 220, "the sequences Upfit writes into the DLS 2 file"
  end
  for _, dir in ipairs(#nums > 0 and D.TA_DIRS or {}) do
    if v1(d) or dir.id == "diverge" or not d.ta_diverge_only then
      local tracks = {}
      for j, sn in ipairs(nums) do tracks[j] = { id = sn, sequencer = D.ta_sequence(dir.id, j - 1, #nums), multiples = 1 } end
      states[#states + 1] = { id = "ta_" .. dir.id, label = "TA " .. dir.id, sirens_lit = nums, help = "traffic advisor heads " .. table.concat(D.TA_HEADS[d.ta_type], " "),
                              pattern = { bpm = bpm, sirens = tracks, note = note } }
    end
  end
  return states
end

-- ----------------------------------------------------------- library parts --

local STAGE_FIELDS = { "source", "vanilla", "bpm" }

local function lit_text(set)
  local n = {}
  for k in pairs(set) do n[#n + 1] = k end
  table.sort(n)
  return table.concat(n, ", "), #n
end

-- Which of the part's sirens each stage lights, and the traffic advisor when all of its heads are
-- on the part. A stage read from a DLS file has a siren block of the whole car: it stays behind.
function D.part_data(d, part)
  local own, uses, stages, out = {}, {}, {}, {}
  for _, n in ipairs(part.sirens) do own[n] = true end
  for _, row in ipairs(d.stages or {}) do
    if row.use and row.source ~= "imported" then
      local lit, bad = D.parse_lit(row.lit)
      local mine = {}
      for n in pairs(own) do if not bad and (not lit or lit[n]) then mine[n] = true; uses[n] = true end end
      local text, count = lit_text(mine)
      if count > 0 then
        stages[#stages + 1] = { slot = row.slot, use = true, source = row.source, vanilla = row.vanilla, bpm = row.bpm, lit = text, all = lit == nil }
      end
    end
  end
  if #stages > 0 then out.stages = stages end
  local heads, all = D.TA_HEADS[d.ta_type or "off"], true
  for _, k in ipairs(heads or {}) do all = all and own[d["ta_" .. string.lower(k)] or 0] end
  if heads and all then
    for k, v in pairs(d) do if k:sub(1, 3) == "ta_" then out[k] = v end end
  end
  if next(out) == nil then return nil end
  local list = {}
  for n in pairs(uses) do list[#list + 1] = n end
  out = { dls = out, uses = { sirens = list } }
  return out
end

function D.merge_part(ctx, form, mine, part)
  local theirs = part.data.dls or {}
  local to = {}
  for _, m in ipairs(part.sirens) do to[m.from] = m.to end
  local filled, skipped, conflicts = {}, {}, {}
  local function note(list, field, m) list[#list + 1] = { field = field, message = m } end
  local others = false
  for _, x in ipairs(ctx.sirens or {}) do others = others or x.has_bone end

  local out = copy(mine)
  out.stages = out.stages or {}
  local rows = {}
  for i, slot in ipairs(D.STAGES) do
    out.stages[i] = out.stages[i] or copy(D.STAGE_DEFAULTS[i])
    rows[slot] = out.stages[i]
  end
  for _, new in ipairs(theirs.stages or {}) do
    local row, set = rows[new.slot], {}
    for n in pairs(D.parse_lit(new.lit) or {}) do if to[n] then set[to[n]] = true end end
    local text, count = lit_text(set)
    if row and count > 0 then
      local plain = s(row.source) == "project" and (tonumber(row.bpm) or 0) == 0
      local differs = s(row.source) ~= s(new.source) or s(row.vanilla) ~= s(new.vanilla) or (tonumber(row.bpm) or 0) ~= (tonumber(new.bpm) or 0)
      local have, bad = D.parse_lit(row.lit)
      if not row.use or (plain and differs) then
        for _, k in ipairs(STAGE_FIELDS) do row[k] = new[k] end
        note(filled, "stages", new.slot .. ": " .. s(new.source) .. (s(new.vanilla) ~= "" and (" " .. new.vanilla) or ""))
      elseif differs then
        note(conflicts, "stages", new.slot .. ": kept your siren setting")
      end
      if not row.use then
        row.use, row.empty = true, nil
        row.lit = new.all and "" or text
      elseif bad then
        note(skipped, "stages", new.slot .. ": your list of lit sirens cannot be read, sirens " .. text .. " were not added")
      elseif have then
        local grew = false
        for n in pairs(set) do if not have[n] then have[n], grew = true, true end end
        if grew then
          row.lit = lit_text(have)
          note(filled, "stages", new.slot .. ": also lights sirens " .. text)
        end
      elseif not new.all then
        if others then
          note(skipped, "stages", new.slot .. ": your stage lights every siren; the part was made for only its sirens " .. text)
        else
          row.lit = text
          note(filled, "stages", new.slot .. ": lights sirens " .. text)
        end
      end
    end
  end

  if theirs.ta_type and theirs.ta_type ~= "off" then
    if (mine.ta_type or "off") == "off" then
      local r = upfit.merge_form(form, out, theirs, { skip = { "stages" } })
      local stages = out.stages
      out = r.data
      out.stages = stages
      for _, n in ipairs(r.filled) do filled[#filled + 1] = n end
      for _, n in ipairs(r.conflicts) do conflicts[#conflicts + 1] = n end
    else
      note(conflicts, "ta_type", "Traffic advisor: kept yours")
    end
  end
  return { data = { dls = out }, filled = filled, skipped = skipped, conflicts = conflicts }
end

return D
