-- Reads an existing LVC v3 entry: one SIREN_ASSIGNMENTS line or a whole SIRENS.lua.

local tones = require("tones")

local R = {}

local BY_STRING = {}
for i, t in ipairs(tones.STOCK) do BY_STRING[t.string] = i end

local SHAPE = "It should look like ['MYCAR'] = { 1, 2, 3, 4 },"

-- -> assignments, tone table (nil for a single entry), audio banks
local function load(text)
  if text:find("SIREN_ASSIGNMENTS%s*=") then
    local ok, v = pcall(upfit.eval_data, "local banks = {}\nlocal function RequestScriptAudioBank(b) banks[#banks + 1] = b end\n"
      .. text .. "\nreturn { SIREN_ASSIGNMENTS or {}, SIRENS or {}, banks }")
    if not ok then error("SIRENS.lua could not be read: " .. tostring(v), 0) end
    local r = v[1]
    return r[1], next(r[2]) and r[2] or nil, r[3]
  end
  local ok, v = pcall(upfit.eval_data, "return {\n" .. text .. "\n}")
  if not ok then error("The entry could not be read. " .. SHAPE, 0) end
  return v[1], nil, {}
end

-- -> form data, notes. Errors (plain text) when there is nothing usable.
function R.entry(text, game_name)
  if not text:find("%S") then error("Paste an entry first.", 0) end
  local all, sirens, banks = load(text)
  local keys = {}
  for k, v in pairs(all) do
    if type(k) == "string" and type(v) == "table" then keys[#keys + 1] = k end
  end
  table.sort(keys)
  if #keys == 0 then error("No entry found. " .. SHAPE, 0) end
  local want, found = tones.key_of(game_name), nil
  for _, k in ipairs(keys) do
    if k:sub(1, 11) == want then found = k end
  end
  if not found and #keys == 1 then found = keys[1] end
  if not found then
    error("There is no entry for '" .. game_name .. "'. Found: " .. table.concat(keys, ", ", 1, math.min(#keys, 20)) .. ".", 0)
  end

  local notes, custom, value = {}, {}, {}
  local function bank_of(ref)
    if ref == "" then return "" end
    if #banks == 1 then return banks[1] end
    for _, b in ipairs(banks) do
      -- packs name the sound set after the bank
      local tail = b:match("[^\\]+$")
      if tail and ref:sub(1, #tail) == tail then return b end
    end
    notes[#notes + 1] = "Upfit could not tell which audio bank the sound set '" .. ref .. "' needs. Fill it in."
    return ""
  end
  local function tone(id)
    if value[id] then return value[id] end
    local s = sirens and sirens[id]
    local n
    if not sirens then
      n = tones.STOCK[id] and id
    elseif s and (s.Ref == 0 or s.Ref == nil) then
      n = BY_STRING[s.String]
    end
    if n then
      value[id] = tostring(n)
    elseif type(s) == "table" then
      if #custom >= tones.MAX_CUSTOM then error("The entry uses more than " .. tones.MAX_CUSTOM .. " custom tones.", 0) end
      local ref = type(s.Ref) == "string" and s.Ref or ""
      custom[#custom + 1] = { name = tostring(s.Name or ""), string = tostring(s.String or ""), ref = ref, bank = bank_of(ref) }
      value[id] = "c" .. #custom
    else
      error("Tone " .. tostring(id) .. " is not in the " .. (sirens and "file's SIRENS" or "stock")
        .. " table." .. (sirens and "" or " Paste the whole SIRENS.lua so Upfit can see what it is."), 0)
    end
    return value[id]
  end
  local list = all[found]
  if #list < 1 then error("The entry '" .. found .. "' has no tones.", 0) end
  local d = { horn = tone(list[1]), main = {} }
  for i = 2, #list do d.main[i - 1] = { tone = tone(list[i]) } end
  if #custom > 0 then d.custom = custom end
  return d, notes
end

return R
