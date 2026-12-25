-- Text of the files in lvc_addon/.

local stock = #require("tones").STOCK

local W = {}

local UNTESTED = "NOT YET TESTED ON A LIVE SERVER"

local function lq(s)
  return "'" .. s:gsub("[\\']", "\\%0") .. "'"
end

local function row(c)
  return "{ Name = " .. lq(c.name) .. ", String = " .. lq(c.string) .. ", Ref = " .. (c.ref ~= "" and lq(c.ref) or "0") .. " }"
end

local function plugin(c, short)
  local key = "SIREN_ASSIGNMENTS[" .. lq(c.key) .. "]"
  local t = {
    "-- Upfit: LVC siren tones for " .. c.model .. " (gameName " .. c.game_name .. "). Remove this folder to undo.",
    "-- " .. UNTESTED .. ".",
  }
  if short then t = { "-- " .. c.model .. " (gameName " .. c.game_name .. ")" } end
  local function p(s) t[#t + 1] = s end
  local guard = "if SIREN_ASSIGNMENTS and " .. key .. " == nil"
  for _, w in ipairs(c.wildcards) do guard = guard .. " and SIREN_ASSIGNMENTS[" .. lq(w) .. "] == nil" end
  p(guard .. " then  -- the owner's own entry wins")
  local names = {}
  if #c.used > 0 then
    for _, b in ipairs(c.banks) do p("  RequestScriptAudioBank(" .. lq(b) .. ", false)") end
    p("  -- number of a tone in SIRENS; adds the tone when the table does not have it yet")
    p("  local function tone(new)")
    p("    for i, old in ipairs(SIRENS) do")
    p("      if old.String == new.String and old.Ref == new.Ref then return i end")
    p("    end")
    p("    SIRENS[#SIRENS + 1] = new")
    p("    return #SIRENS")
    p("  end")
    for i, u in ipairs(c.used) do
      names[u] = "custom" .. i
      p("  local custom" .. i .. " = tone(" .. row(u) .. ")")
    end
  end
  local list = {}
  for i, x in ipairs(c.list) do list[i] = x.stock and tostring(x.stock) or names[x.custom] end
  p("  " .. key .. " = { " .. table.concat(list, ", ") .. " }")
  p("end")
  return table.concat(t, "\n") .. "\n"
end

local function readme(c, folder)
  local t = {}
  local function p(s) t[#t + 1] = s or "" end
  p("# Siren tones of `" .. c.model .. "` for Luxart Vehicle Control v3")
  p()
  p("**" .. UNTESTED .. ".** This follows LVC's public code (3.2.x), but nobody has run it yet.")
  p()
  p("It is for LVC v3, the resource named `lvc`. It does not work with LVC:Fleet, ELS Clicks or the original `lux_vehcontrol`.")
  p()
  p("## Install")
  p()
  p("1. Copy the folder `PLUGINS/" .. folder .. "` into the `PLUGINS` folder of your `lvc` resource. You get `lvc/PLUGINS/" .. folder .. "/cl_" .. folder .. ".lua`.")
  p("2. In the server console: `refresh`, then `restart lvc`")
  p()
  p("To undo it, delete that folder and restart `lvc`. No LVC file is changed. If your `SIRENS.lua` already has an entry for `" .. c.key .. "`"
    .. (#c.wildcards > 0 and " (or `" .. table.concat(c.wildcards, "`, `") .. "`)" or "") .. ", your entry is used and this file does nothing.")
  p()
  p("## Linux servers with the no-globbing version of LVC")
  p()
  p("That version lists every file by name in `lvc/fxmanifest.lua`, so a new folder is not loaded. Add this line at the end of `client_scripts`, or use the next section:")
  p()
  p("```lua")
  p("'PLUGINS/" .. folder .. "/cl_" .. folder .. ".lua',")
  p("```")
  p()
  p("## Instead of the folder: paste into SIRENS.lua")
  p()
  local list, ids = {}, {}
  for i, u in ipairs(c.used) do ids[u] = stock + i end
  for i, x in ipairs(c.list) do list[i] = tostring(x.stock or ids[x.custom]) end
  if #c.used > 0 then
    if #c.banks > 0 then
      p("At the top of `lvc/SIRENS.lua`:")
      p()
      p("```lua")
      for _, b in ipairs(c.banks) do p("RequestScriptAudioBank(" .. lq(b) .. ", false)") end
      p("```")
      p()
    end
    p("At the end of the table `SIRENS`:")
    p()
    p("```lua")
    for _, u in ipairs(c.used) do p(row(u) .. ", --" .. ids[u]) end
    p("```")
    p()
    p("The numbers after `--` are right for the stock table with " .. stock .. " tones. If yours is longer, count on from its last number, and change the numbers from " .. (stock + 1) .. " up in the next line too.")
    p()
  end
  p("Inside `SIREN_ASSIGNMENTS = {`:")
  p()
  p("```lua")
  p("[" .. lq(c.key) .. "] = { " .. table.concat(list, ", ") .. " },")
  p("```")
  p()
  p("The first number is the air horn, the rest are the main tones in order.")
  p()
  p("## If the car has the wrong tones")
  p()
  p("- LVC finds the car by the `gameName` in `vehicles.meta` (here `" .. c.game_name .. "`), not by its spawn name. Upper and lower case must match. `/lvcdebug` in the game shows the name LVC sees.")
  p("- The numbers are those of the stock `SIRENS.lua`. If you changed that table, a number may play another sound.")
  p("- Players can save their own tone choices in LVC's menu. Those stay on their computer.")
  if #c.used > 0 then
    p("- Custom tones need their siren pack on the server. LVC's documentation says a server can load 7 audio banks.")
  end
  return table.concat(t, "\n") .. "\n"
end

function W.files(c)
  local folder = "upfit_" .. c.model:gsub("[^%w_]", "_")
  return {
    { path = "lvc_addon/README.md", contents = readme(c, folder) },
    { path = "lvc_addon/PLUGINS/" .. folder .. "/cl_" .. folder .. ".lua", contents = plugin(c) },
  }
end

-- One plugin folder for all cars of a pack.
function W.pack(pack, cars)
  local folder = "upfit_" .. pack.name:lower():gsub("[^%w_]", "_")
  local code = { "-- Upfit: LVC siren tones for the cars of " .. pack.name:gsub("%c", " ") .. ". Remove this folder to undo.\n-- " .. UNTESTED .. ".\n" }
  local t = {}
  local function p(s) t[#t + 1] = s or "" end
  p("# Siren tones of the pack `" .. pack.name .. "` for Luxart Vehicle Control v3")
  p()
  p("**" .. UNTESTED .. ".** This follows LVC's public code (3.2.x), but nobody has run it yet.")
  p()
  p("It is for LVC v3, the resource named `lvc`. It does not work with LVC:Fleet, ELS Clicks or the original `lux_vehcontrol`.")
  p()
  p("## Install")
  p()
  p("1. Copy the folder `PLUGINS/" .. folder .. "` into the `PLUGINS` folder of your `lvc` resource. You get `lvc/PLUGINS/" .. folder .. "/cl_" .. folder .. ".lua`.")
  p("2. In the server console: `refresh`, then `restart lvc`")
  p()
  p("This one file is for every car below. To undo it, delete the folder and restart `lvc`. No LVC file is changed. A car your `SIRENS.lua` already has an entry for keeps your entry.")
  p()
  p("| car | gameName | entry |")
  p("|---|---|---|")
  local banks, seen = 0, {}
  for _, c in ipairs(cars) do
    code[#code + 1] = plugin(c, true)
    p("| `" .. c.model .. "` | `" .. c.game_name .. "` | `" .. c.key .. "`" .. (#c.wildcards > 0 and (" (or your `" .. table.concat(c.wildcards, "`, `") .. "`)") or "") .. " |")
    for _, b in ipairs(c.banks) do if not seen[b] then seen[b], banks = true, banks + 1 end end
  end
  p()
  p("## Linux servers with the no-globbing version of LVC")
  p()
  p("That version lists every file by name in `lvc/fxmanifest.lua`, so a new folder is not loaded. Add this line at the end of `client_scripts`:")
  p()
  p("```lua")
  p("'PLUGINS/" .. folder .. "/cl_" .. folder .. ".lua',")
  p("```")
  p()
  p("## If a car has the wrong tones")
  p()
  p("- LVC finds a car by the `gameName` in `vehicles.meta`, not by its spawn name. Upper and lower case must match. `/lvcdebug` in the game shows the name LVC sees.")
  p("- The numbers are those of the stock `SIRENS.lua`. If you changed that table, a number may play another sound.")
  p("- Players can save their own tone choices in LVC's menu. Those stay on their computer.")
  if banks > 0 then p("- Custom tones need their siren pack on the server. LVC's documentation says a server can load 7 audio banks; these cars use " .. banks .. ".") end
  return {
    { path = "lvc_addon/README.md", contents = table.concat(t, "\n") .. "\n" },
    { path = "lvc_addon/PLUGINS/" .. folder .. "/cl_" .. folder .. ".lua", contents = table.concat(code, "\n") },
  }, banks
end

return W
