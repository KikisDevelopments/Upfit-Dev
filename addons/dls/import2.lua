-- Reader of DLS 2 vehicle files (own code, MIT).
--
-- How nothing gets lost without a word: everything that is taken over is REMOVED from the parsed
-- tree. What is still in the tree at the end is listed for the user, whatever it is; so an element
-- this reader has never heard of is listed too.
--
-- Meaning of the format (read in DLSModel.cs, SirenSetting.cs, SirenApply.cs of DLS 2; no code taken):
-- an element that is missing in a siren block leaves the car's own value alone, a siren item without
-- an id is counted by its place, "all" means every siren, and a group is exclusive unless it says no.

local I = {}

local MAX_NOTES, MAX_SIRENS = 200, 32
local SLOT = { stage1 = 1, stage2 = 2, stage3 = 3, custom1 = 4, custom2 = 5, customstage1 = 4, customstage2 = 5 }
local TYPE_OF = { [3] = "three", [4] = "four", [5] = "five", [6] = "six" }

local function norm(v) return (string.lower(v or ""):gsub("[^%w]", "")) end

-- one printable line, cut without splitting a UTF-8 character
local function short(v, n)
  v = tostring(v):gsub("%c+", " ")
  if #v <= n then return v end
  return (v:sub(1, n):gsub("[\xC0-\xFF][\x80-\xBF]*$", "")) .. "..."
end

local function kid(n, name)
  for _, k in ipairs(n and n.kids or {}) do if k.name == name then return k end end
  return nil
end
local function remove(n, k)
  for i, x in ipairs(n.kids) do if x == k then table.remove(n.kids, i) return end end
end
-- the container `name`: from here on its rest is listed piece by piece
local function open(n, name)
  local k = kid(n, name)
  if k then k.opened = true end
  return k
end
local function split(v)
  local out = {}
  for p in (v or ""):gmatch("[^,]+") do
    p = p:match("^%s*(.-)%s*$")
    if p ~= "" then out[#out + 1] = p end
  end
  return out
end
local function empty(n)
  if n.text ~= "" or next(n.attrs) ~= nil then return false end
  for _, k in ipairs(n.kids) do if not empty(k) then return false end end
  return true
end
local function called(n)
  return "<" .. n.name .. ">" .. (n.title and (" \"" .. short(n.title, 60) .. "\"") or "")
end

function I.read(root, text, ctx, D)
  local notes, more = {}, 0
  local function note(...)
    if #notes < MAX_NOTES then notes[#notes + 1] = short(table.concat({ ... }), 1200) else more = more + 1 end
  end
  -- attribute `a`: gone when it is what Upfit writes too, else it stays and is listed
  local function same(n, a, want)
    local v = n.attrs[a]
    if v ~= nil and (v == want or ((want == "true" or want == "false") and string.lower(v) == want)) then n.attrs[a] = nil end
    return v
  end
  -- the keys Upfit writes for a group or row; those the file does not have are named
  local function keys(n, want)
    local add = {}
    for _, k in ipairs(want) do if same(n, k[1], k[2]) == nil then add[#add + 1] = k[2] end end
    if #add > 0 then note(called(n), n.text ~= "" and (" \"" .. n.text .. "\"") or "", ": Upfit also gives it the key ", table.concat(add, ", ")) end
  end
  local function yields(n, want)
    local y = kid(n, "Yield")
    if not y then
      if want then note(called(n), ": Upfit adds <Yield enabled=\"true\">") end
      return
    end
    y.opened = true
    same(y, "enabled", tostring(want))
  end
  -- first word of each: the mode's name is kept for the messages
  local function named(list)
    local by = {}
    for _, m in ipairs(list and list.kids or {}) do
      m.title = m.attrs.name
      if m.title and not by[m.title] then by[m.title] = m end
    end
    return by
  end
  local function renamed(from, to)
    if norm(from) ~= norm(to) then note("\"", from, "\" is called \"", to, "\" now") end
  end

  local d = { format = "2", file_name = "", ta_type = "off", ta_auto_enable = "", ta_auto_disable = "", ta_direction = "", ta_diverge_only = false,
              horn = "", horn_interrupts = false, tone1 = "", tone2 = "", tone3 = "", tone4 = "", stages = {}, left_out = "" }
  root.opened = true

  -- cars ------------------------------------------------------------------
  local cars = split(root.attrs.vehicles)
  if #cars ~= 1 or string.lower(cars[1]) ~= string.lower(ctx.model_name) then
    note("The file is for the car ", #cars > 0 and table.concat(cars, ", ") or "(none)", "; Upfit writes it for ", ctx.model_name)
  end
  root.attrs.vehicles = nil

  -- sounds ----------------------------------------------------------------
  local function sound(m)
    local x = kid(m, "Sound")
    if not x or x.text == "" or x.text:find(":", 1, true) then return nil end
    local set = x.attrs.soundset
    if set and (set == "" or set:find(":", 1, true)) then return nil end
    x.opened, x.attrs.soundset = true, nil
    local v = (set and (set .. ":") or "") .. x.text
    x.text = ""
    return v
  end
  local audio = open(root, "Audio")
  local amodes, agroups = audio and open(audio, "AudioModes"), audio and open(audio, "AudioControlGroups")
  local tones, tone_name, horn = named(amodes), {}, nil -- tone_name: mode name -> tone 1-4
  for _, g in ipairs(agroups and agroups.kids or {}) do
    g.title = g.attrs.name
    for _, r in ipairs((kid(g, "AudioModes") or { kids = {} }).kids) do
      if not horn and r.attrs.hold == "AUDIO_HORN" and tones[r.text] then horn = r.text end
    end
  end
  for _, m in ipairs(amodes and amodes.kids or {}) do
    if not horn and m.title and norm(m.title):find("horn", 1, true) then horn = m.title end
  end
  local horn_ok = false
  if horn then
    local m = tones[horn]
    local v = sound(m)
    if v then
      d.horn, horn_ok = v, true
      m.opened, m.attrs.name = true, nil
      yields(m, false)
      if norm(horn) ~= "sirenhorn" then renamed(horn, "Horn") end
    end
  end
  -- the siren group: the first one with a tone of its own in a row
  local sgroup, order = nil, {}
  for _, g in ipairs(agroups and agroups.kids or {}) do
    local list = {}
    for _, r in ipairs((kid(g, "AudioModes") or { kids = {} }).kids) do
      if tones[r.text] and r.text ~= horn then list[#list + 1] = r.text end
    end
    if not sgroup and #list > 0 and not (horn and #list == 1 and norm(g.title) == "horn") then sgroup, order = g, list end
  end
  if not sgroup then for _, m in ipairs(amodes and amodes.kids or {}) do if m.title and m.title ~= horn then order[#order + 1] = m.title end end end
  local taken = {}
  local function tone(name, i)
    local m = tones[name]
    local v = not tone_name[name] and sound(m)
    if not v then return end
    d["tone" .. i], taken[i], tone_name[name] = v, true, i
    m.opened, m.attrs.name = true, nil
    yields(m, true)
    renamed(name, "Siren " .. i)
  end
  for _, name in ipairs(order) do
    local i = tonumber(norm(name):match("^siren([1-4])$") or "")
    if i and not taken[i] then tone(name, i) end
  end
  for _, name in ipairs(order) do
    if not tone_name[name] then for i = 1, 4 do if not taken[i] then tone(name, i) break end end end
  end
  if next(taken) and not sgroup then note("Upfit adds a control group with the siren keys: the file has none for its tones") end
  if sgroup and next(taken) then
    sgroup.opened = true
    same(sgroup, "name", "Siren")
    keys(sgroup, { { "cycle", "CYCLE_SIREN" }, { "rev_cycle", "REVERSE_CYCLE_SIREN" }, { "toggle", "TOGGLE_SIREN" } })
    same(sgroup, "exclusive", "true")
    for _, r in ipairs(open(sgroup, "AudioModes").kids) do
      local i = tone_name[r.text]
      if i and not r.opened then
        r.opened = true
        local want = {}
        if i <= 3 then want[1] = { "toggle", "AUDIO_SIREN" .. i } end
        if i == 1 then want[2] = { "hold", "AUDIO_SIREN1_MANUAL" } end
        keys(r, want)
        r.text = ""
      end
    end
  end
  if horn_ok then
    local hgroup
    for _, g in ipairs(agroups and agroups.kids or {}) do
      for _, r in ipairs((kid(g, "AudioModes") or { kids = {} }).kids) do
        if not hgroup and g ~= sgroup and r.text == horn then hgroup = g end
      end
    end
    if hgroup then
      hgroup.opened = true
      same(hgroup, "name", "Horn")
      local exclusive = string.lower(same(hgroup, "exclusive", "true") or "true") == "true"
      for _, r in ipairs(open(hgroup, "AudioModes").kids) do
        if r.text == horn then
          r.opened = true
          keys(r, { { "hold", "AUDIO_HORN" } })
          r.text = ""
        elseif exclusive then
          -- the row that lists every tone: the horn silences them
          local seen, n, all = {}, 0, true
          for _, x in ipairs(split(r.text)) do
            if tone_name[x] then if not seen[x] then seen[x], n = true, n + 1 end else all = false end
          end
          local have = 0
          for _ in pairs(taken) do have = have + 1 end
          if all and n > 0 and n == have then d.horn_interrupts, r.text = true, "" end
        end
      end
    else
      note("Upfit adds a control group with the horn key: the file has none for its horn")
    end
  end

  -- light modes -----------------------------------------------------------
  local list, groups = open(root, "Modes"), open(root, "ControlGroups")
  local modes = named(list)
  local function rows(g) return (kid(g, "Modes") or { kids = {} }).kids end
  local function direction(name)
    local n = norm(name)
    if not (n:find("^ta") or n:find("traffic", 1, true) or n:find("arrow", 1, true)) then return nil end
    if n:find("left", 1, true) then return "left" elseif n:find("right", 1, true) then return "right" end
    return n:find("diverg", 1, true) and "diverge" or nil
  end
  local ta, ta_dir = {}, {} -- direction -> mode, mode name -> direction
  for _, m in ipairs(list and list.kids or {}) do
    local dir = m.title and modes[m.title] == m and direction(m.title)
    local seq, trig = kid(m, "Sequences"), kid(m, "Triggers")
    if dir and not ta[dir] and seq and not empty(seq) and (not trig or empty(trig)) then ta[dir], ta_dir[m.title] = m, dir end
  end

  -- stages: the rows of the stage group in their order, then modes with a stage's name
  local function has_lights(m) local x, q = kid(m, "SirenSettings"), kid(m, "Sequences") return (x and not empty(x)) or (q and not empty(q)) end
  local function stage_of(r)
    local n = split(r.text)[1]
    if n and modes[n] and not ta_dir[n] and (SLOT[norm(n)] or has_lights(modes[n])) then return n end
  end
  local main, best = nil, 0
  for _, g in ipairs(groups and groups.kids or {}) do
    g.title = g.attrs.name
    local n = 0
    for _, r in ipairs(rows(g)) do if stage_of(r) then n = n + 1 end end
    if n > 0 and (g.attrs.cycle == "CYCLE_STAGES" or norm(g.title) == "stages") then n = n + 100000 end
    if n > best then main, best = g, n end
  end
  local slot_of, used, wanted = {}, {}, {}
  for _, r in ipairs(main and rows(main) or {}) do wanted[#wanted + 1] = stage_of(r) end
  local in_group = #wanted
  for _, m in ipairs(list and list.kids or {}) do if m.title and SLOT[norm(m.title)] then wanted[#wanted + 1] = m.title end end
  for _, n in ipairs(wanted) do
    local i = SLOT[norm(n)]
    if i and not used[i] and not slot_of[n] then used[i], slot_of[n] = n, i end
  end
  for k = 1, in_group do
    local n = wanted[k]
    for i = 1, 5 do if not slot_of[n] and not used[i] then used[i], slot_of[n] = n, i end end
  end

  local plain = ctx.siren_setting_full
  local function block(st) return upfit.siren_block(st, { tag = "SirenSettings", drop_id_name = true }) end
  local function write(n) return upfit.xml_write(n, { declaration = false, indent = "", newline = "\n" }) end
  -- a siren nobody has values for: dark
  local function dark()
    local v = upfit.vanilla_siren(tonumber(upfit.vanilla_sirens()[1].id))
    local x = v.sirens[1]
    x.flashiness.sequencer, x.rotation.sequencer = 0, 0
    v.sirens = { x }
    return kid(block(v), "sirens").kids[1]
  end
  -- `src` over `dst`; what `dst` has no place for stays in `src`, what `src` lacks goes to `lacks`
  local function over(dst, src, lacks)
    src.opened = true
    for a, v in pairs(src.attrs) do if dst.attrs[a] ~= nil then dst.attrs[a], src.attrs[a] = v, nil end end
    if src.text ~= "" and #dst.kids == 0 and next(dst.attrs) == nil then dst.text, src.text = src.text, "" end
    local seen = {}
    for _, k in ipairs(src.kids) do
      local to = kid(dst, k.name)
      if to and not seen[k.name] and k.name ~= "sirens" then
        if not empty(k) then seen[k.name] = true over(to, k, lacks) end
      end
    end
    for _, k in ipairs(dst.kids) do
      if not seen[k.name] and k.name ~= "sirens" and not lacks[k.name] then lacks[k.name] = true lacks[#lacks + 1] = k.name end
    end
  end
  local function sirens_of(id, count, who)
    local out = {}
    if string.lower(id) == "all" then
      for i = 1, count do out[i] = i end
      return out
    end
    for _, p in ipairs(split(id)) do
      local n = p:match("^%d+$") and #p < 6 and tonumber(p)
      if n and n >= 1 and n <= MAX_SIRENS then out[#out + 1] = n else note(who, ": siren \"", p, "\" is not a number from 1 to ", MAX_SIRENS, ", left out") end
    end
    return out
  end
  -- 32 steps as DLS 2 plays them, or nil
  local function steps(v, who)
    local b = (v or ""):gsub("[^01]", "")
    if b == "" then b = "0" end
    if #b > 32 or 32 % #b ~= 0 then note(who, ": a pattern of ", #b, " steps does not fit Upfit's 32 steps; cut to 32") end
    return tonumber(b:rep(32 // #b + 1):sub(1, 32), 2)
  end

  local function stage(m, i)
    local who = D.STAGE_NAMES[i]
    m.opened, m.attrs.name = true, nil
    renamed(m.title, who)
    yields(m, i == 3)
    local src, seqs = open(m, "SirenSettings"), open(m, "Sequences")
    local none = not src or empty(src)
    local full = block(plain or (upfit.siren_from_block({ name = "SirenSettings", attrs = {}, kids = {}, text = "" })))
    local have, sir = kid(full, "sirens").kids, src and open(src, "sirens")
    local items, lacks, holes, count = {}, {}, {}, 0
    local function at(n)
      if n > count then for k = count + 1, n do if not items[k] then items[k] = have[k] or dark() end end count = n end
      return items[n]
    end
    local hit = {}
    if src then over(full, src, lacks) end
    for k, it in ipairs(sir and sir.kids or {}) do
      if it.name == "Item" then
        local id = it.attrs.id
        it.attrs.id = nil
        local nums = id and sirens_of(id, math.max(#have, count), who) or { k }
        if k > MAX_SIRENS and not id then
          note(who, ": siren ", k, " is above ", MAX_SIRENS, ", left out")
          nums, it.attrs, it.kids, it.text = {}, {}, {}, ""
        end
        it.title = "siren " .. (id or k)
        for j, n in ipairs(nums) do
          hit[n] = true
          -- several sirens can share one item: each gets its own copy
          over(at(n), j < #nums and I.copy(it) or it, lacks)
        end
      end
    end
    -- without a siren list every siren plays what the car's own setting has
    if not sir or #sir.kids == 0 then for n = 1, #have do hit[n] = true at(n) end end
    for _, q in ipairs(seqs and seqs.kids or {}) do
      if q.name == "Item" and q.attrs.id and q.attrs.sequence then
        q.opened = true
        local v = tostring(steps(q.attrs.sequence, who))
        local nums = {}
        for _, p in ipairs(split(q.attrs.id)) do
          local lamp = p:match("^%a+$") and p ~= "all" and kid(full, p)
          local bits = lamp and kid(lamp, "sequencer")
          if bits then bits.attrs.value = v else nums[#nums + 1] = p end
        end
        for _, n in ipairs(sirens_of(table.concat(nums, ","), math.max(count, #have), who)) do
          hit[n] = true
          kid(kid(at(n), "flashiness"), "sequencer").attrs.value = v
        end
        q.attrs.id, q.attrs.sequence = nil, nil
      end
    end
    for n = 1, count do if not hit[n] then holes[#holes + 1] = n end end
    kid(full, "sirens").kids = items
    local from = plain and "the car's own siren setting" or "Upfit's defaults"
    if none then
      note(who, ": the file has no siren block for it", seqs and not empty(seqs) and " besides its sequences" or "", "; the rest is from ", from)
    elseif #lacks > 0 then
      note(who, ": not in the file, so filled in from ", from, ": ", table.concat(lacks, ", "))
    end
    if #holes > 0 then note(who, ": the file does not mention sirens ", table.concat(holes, ", "), "; filled in from ", from) end
    local ok, st = pcall(upfit.siren_from_block, full)
    if not ok then error(called(m) .. ": " .. short(st, 200), 0) end
    if plain and write(block(st)) == write(block(plain)) then return { source = "project" } end
    return { source = "imported", imported = st }
  end

  for i, slot in ipairs(D.STAGES) do
    local row = used[i] and stage(modes[used[i]], i) or { source = "project", empty = i > 3 or nil }
    row.slot, row.use, row.vanilla, row.lit, row.bpm = slot, used[i] ~= nil, "", "", 0
    d.stages[i] = row
  end

  -- traffic advisor ---------------------------------------------------------
  local ids, seq_of, at = {}, {}, {} -- sirens left to right; direction -> siren -> steps
  local lead = ta.left or ta.right or ta.diverge
  for _, dir in ipairs(D.TA_DIRS) do
    local m = ta[dir.id]
    if m then
      seq_of[dir.id] = {}
      for _, q in ipairs(kid(m, "Sequences").kids) do
        for _, p in ipairs(split(q.attrs.id)) do
          local n = p:match("^%d+$") and #p < 6 and tonumber(p)
          if n and n >= 1 and n <= MAX_SIRENS and q.attrs.sequence and not seq_of[dir.id][n] then
            local b = q.attrs.sequence:gsub("[^01]", "")
            seq_of[dir.id][n] = #b == 32 and b or "other"
            if m == lead then ids[#ids + 1] = n end
          end
        end
      end
    end
  end
  local function fits(n, j, siren)
    for dir, q in pairs(seq_of) do if q[siren] ~= upfit.bits(D.ta_sequence(dir, j, n)) then return false end end
    return true
  end
  -- Upfit's own arrows: with `n` heads, every siren has a place (a siren may be used for two heads)
  local heads
  for n = math.max(#ids, 1), 6 do
    local place, j, ok = {}, 0, #ids > 0
    for _, siren in ipairs(ids) do
      while ok and j < n and not fits(n, j, siren) do j = j + 1 end
      if j >= n then ok = false break end
      place[j + 1], j = siren, j + 1
    end
    if ok and place[1] and not heads then
      heads = {}
      for k = 1, n do heads[k] = place[k] or ids[1] end
    end
  end
  local own = heads ~= nil
  if not heads and #ids >= 3 then
    -- somebody else's patterns: the order of the sirens stays, the arrows become Upfit's
    local first = lead ~= ta.diverge and seq_of[lead == ta.left and "left" or "right"] or {}
    local up, down = true, true
    for k = 2, #ids do
      local a, b = first[ids[k - 1]], first[ids[k]]
      a, b = a and a:find("1", 1, true) or 0, b and b:find("1", 1, true) or 0
      up, down = up and a < b, down and a > b
    end
    heads = {}
    for k = 1, math.min(#ids, 6) do heads[k] = ids[k] end
    -- "left" starts at the right end of the car, "right" at the left end
    if (lead == ta.left and up) or (lead == ta.right and down) then
      for k = 1, #heads // 2 do heads[k], heads[#heads + 1 - k] = heads[#heads + 1 - k], heads[k] end
    end
  end
  if heads then
    d.ta_type = TYPE_OF[math.max(#heads, 3)]
    for k, h in ipairs(D.TA_HEADS[d.ta_type]) do d["ta_" .. string.lower(h)] = heads[k] end
    d.ta_diverge_only = not ta.left and not ta.right
    local is_head = {}
    for _, n in ipairs(heads) do is_head[n] = true end
    local off, equal
    for _, dir in ipairs(D.TA_DIRS) do
      local m = ta[dir.id]
      if m then
        m.opened, m.attrs.name = true, nil
        renamed(m.title, dir.name)
        yields(m, false)
        local foreign = {}
        for _, q in ipairs(open(m, "Sequences").kids) do
          if q.attrs.id and q.attrs.sequence then
            local rest = {}
            for _, p in ipairs(split(q.attrs.id)) do if not is_head[tonumber(p) or 0] then rest[#rest + 1] = p end end
            if #rest == 0 then q.opened, q.attrs.id, q.attrs.sequence = true, nil, nil else q.attrs.id = table.concat(rest, ",") end
          end
        end
        if not own then note(dir.name, ": its own patterns are replaced by Upfit's arrow for ", #heads, " heads") end
        for _, n in ipairs(heads) do if not seq_of[dir.id][n] then foreign[#foreign + 1] = n end end
        if #foreign > 0 then note(dir.name, ": sirens ", table.concat(foreign, ", "), " flash in it now too") end
        -- "off while stage N is on"
        local set, req = {}, kid(m, "Requirements")
        for _, c in ipairs(req and req.kids or {}) do
          local i = c.name == "LightMode" and slot_of[c.attrs.name or ""]
          if i and string.lower(c.attrs.active or "") == "false" then set[i] = true end
        end
        local t = {}
        for i = 1, 5 do if set[i] then t[#t + 1] = i end end
        t = table.concat(t, ", ")
        if off == nil then off, equal = t, true elseif off ~= t then equal = false end
      elseif not d.ta_diverge_only then
        note("Upfit adds the mode \"", dir.name, "\": the file has none")
      end
    end
    if off and equal then
      d.ta_auto_disable = off
      for _, m in pairs(ta) do
        local req = open(m, "Requirements")
        for k = #(req and req.kids or {}), 1, -1 do
          local c = req.kids[k]
          if c.name == "LightMode" and slot_of[c.attrs.name or ""] and string.lower(c.attrs.active or "") == "false" then table.remove(req.kids, k) end
        end
      end
    end
  end

  -- control groups ----------------------------------------------------------
  if main and next(slot_of) then
    main.opened = true
    same(main, "name", "Stages")
    keys(main, { { "cycle", "CYCLE_STAGES" }, { "rev_cycle", "REVERSE_CYCLE_STAGES" }, { "toggle", "TOGGLE_STAGES" } })
    same(main, "exclusive", "true")
    local auto = {}
    for _, r in ipairs(open(main, "Modes").kids) do
      local names = split(r.text)
      local i = slot_of[names[1] or ""]
      if i and not at[i] then
        at[i], r.opened = true, true
        if i == 3 then keys(r, { { "toggle", "TOGGLE_STAGE3" } }) end
        local rest = {}
        for k = 2, #names do
          local dir = heads and ta_dir[names[k]]
          if dir and not auto[i] and (d.ta_direction == "" or d.ta_direction == dir) then
            auto[i], d.ta_direction = true, dir
          else
            rest[#rest + 1] = names[k]
          end
        end
        r.text = ""
        if #rest > 0 then note(D.STAGE_NAMES[i], " also switched on ", table.concat(rest, ", "), "; Upfit does not write that") end
      end
    end
    local t = {}
    for i = 1, 5 do if auto[i] then t[#t + 1] = i end end
    d.ta_auto_enable = table.concat(t, ", ")
  end
  for i = 1, 5 do if used[i] and not at[i] then note(D.STAGE_NAMES[i], " is in Upfit's stage group now; in the file it was not") end end
  if heads then
    local group
    for _, g in ipairs(groups and groups.kids or {}) do
      if not group and g ~= main then for _, r in ipairs(rows(g)) do if ta_dir[r.text] then group = g end end end
    end
    if group then
      group.opened = true
      same(group, "name", "TA")
      keys(group, { { "cycle", "CYCLE_TA" }, { "rev_cycle", "REVERSE_CYCLE_TA" } })
      same(group, "exclusive", "true")
      for _, r in ipairs(open(group, "Modes").kids) do if ta_dir[r.text] and not r.opened then r.opened, r.text = true, "" end end
    else
      note("Upfit adds a control group with the traffic advisor keys: the file has none")
    end
  end

  -- what is left ------------------------------------------------------------
  local function rest(n, path)
    local here = path .. called(n)
    for _, a in ipairs(n.attr_order or {}) do
      if n.attrs[a] ~= nil then note("Not taken over: ", here, " ", a, "=\"", short(n.attrs[a], 80), "\"") end
    end
    if n.text ~= "" then note("Not taken over: ", here, " \"", short(n.text, 80), "\"") end
    for _, k in ipairs(n.kids) do
      if k.opened then
        rest(k, n == root and "" or here .. " ")
      elseif not empty(k) then
        local inside, seen = {}, {}
        for _, x in ipairs(k.kids) do if not seen[x.name] and #inside < 8 and not empty(x) then seen[x.name] = true inside[#inside + 1] = x.name end end
        local what = #inside > 0 and (" (" .. table.concat(inside, ", ") .. ")") or (k.text ~= "" and (" \"" .. short(k.text, 80) .. "\"") or "")
        if #inside == 0 and k.text == "" then
          local t = {}
          for _, a in ipairs(k.attr_order or {}) do if k.attrs[a] and #t < 6 then t[#t + 1] = a .. "=\"" .. short(k.attrs[a], 40) .. "\"" end end
          what = " " .. table.concat(t, " ")
        end
        note("Not taken over: ", n == root and "" or here .. " ", called(k), what)
      end
    end
  end
  rest(root, "")
  local pos, comments = 1, 0
  while true do
    local a = text:find("<!--", pos, true)
    local z = a and text:find("-->", a + 4, true)
    if not z then break end
    local c = text:sub(a + 4, math.min(z - 1, a + 200))
    if not c:match("^ Siren %d+ $") and not c:find("generated by Upfit", 1, true) then comments = comments + 1 end
    pos = z + 3
  end
  if comments > 0 then note("Comments in the file are not kept (", comments, ")") end
  if more > 0 then notes[#notes] = "and " .. (more + 1) .. " more" end
  d.left_out = table.concat(notes, "\n")
  return d, notes
end

function I.copy(t)
  if type(t) ~= "table" then return t end
  local o = {}
  for k, v in pairs(t) do o[k] = I.copy(v) end
  return o
end

return I
