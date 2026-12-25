-- backup_setup/README.txt: the steps a player does by hand, in plain words.

local G = {}

-- Special areas both plugins ship for local patrol, and the zones of each inside our areas.
-- Inside those zones only the special area's own list counts.
local SPECIAL = {
  LosSantosCity = { { "Los Santos Airport", "AIRP" }, { "High Crime Areas", "STRAW" }, { "San Andreas Parks", "CMSW" } },
  LosSantosCounty = { { "High Crime Areas", "DAVIS" }, { "San Andreas Parks", "LACT, TATAMO" } },
  BlaineCounty = { { "San Andreas Parks", "CANNY, MTCHIL, SANCHIA, CCREAK, MTGORDO, MTJOSE, PALFOR, NCHU" } },
}

local function path(...) return "<" .. table.concat({ ... }, "> <") .. ">" end

local function before(w, d)
  w("Before you start")
  w("  - Install the car first and check that it spawns.")
  w("  - In the GTA V folder open " .. d.folder .. "/")
  w("  - Make a copy of every file you are going to change.")
  w("  - Use Notepad or another plain text editor. Do not change anything else.")
  w("")
end

-- the README part about special areas (they exist for local patrol only)
local function special_areas(w, d, areas, type, which)
  local rows = {}
  for _, a in ipairs(areas) do
    for _, s in ipairs(SPECIAL[a] or {}) do rows[#rows + 1] = { a, s[1], s[2] } end
  end
  if #rows > 0 then
    w("")
    w("  Special areas. CustomRegions.xml has separate lists for some zones, and there")
    w("  they " .. (d.id == "pr" and "most likely " or "") .. "replace the list you just edited. Without this step the car does not")
    w("  come to:")
    for _, r in ipairs(rows) do w("    " .. r[2] .. " (zone " .. r[3] .. ", in " .. r[1] .. ")") end
    w("  To add it there, paste " .. (which or "the same block") .. " in CustomRegions.xml into:")
    local steps = { d.root, type, "CustomRegion" }
    for _, x in ipairs(d.custom_path) do steps[#steps + 1] = x end
    steps[#steps + 1] = "Vehicles"
    w("    " .. path(table.unpack(steps)))
    w("  of the area you want, once per area, and set the chances to 100 again.")
    w("  The car comes with the officers of that list (rangers in the parks).")
    w("  These are the areas the plugin ships with; yours may have others.")
  end
end

local function afterwards(w, d, i)
  w("Afterwards")
  if d.id == "pr" then
    w("  - Go off duty and on duty again. The plugin reads the files then.")
  else
    w("  - Start the game again.")
  end
  w("  - If the plugin does not start, a tag is broken: put your copy back and retry.")
  w("  - An update of the plugin may overwrite its XML files. Paste the blocks again then.")
  w("  - If you paste a newer version of a block, delete the old one first.")
  w("")
  w("Removing it (do this before you remove the car)")
  w("  Delete everything from <!-- Upfit: " .. i.model .. " begin --> to")
  w("  <!-- Upfit: " .. i.model .. " end -->, these two lines included, in every file you")
  w("  pasted into. Then set the chances of the other cars back to a total of 100.")
  w("  Do not simply put your old copy back if you changed the file since.")
  w("")
end

local function plugin(out, i, p, areas)
  local function w(s) out[#out + 1] = s or "" end
  local d = p.def
  w(("-"):rep(70))
  w(d.title:upper())
  w(("-"):rep(70))
  w("")
  w("Nothing is installed for this plugin yet. You paste one block, or both:")
  w("  1_vehicle_line.txt   the car joins the normal patrol cars")
  w("  2_special_unit.txt   the car gets its own entry in the backup menu:")
  w("                       \"" .. i.name .. "\"")
  w("Both are in backup_setup/" .. d.key .. "/. They are pieces, not complete files:")
  w("do not copy them into the plugin's folder.")
  w("")
  before(w, d)
  w("Block 1: join the normal patrol cars")
  w("  File: DefaultRegions.xml")
  w("  Go to, one inside the other:")
  for _, a in ipairs(areas) do w("    " .. path(d.root, i.type, a, d.set, "Vehicles")) end
  w("  Paste the whole text of 1_vehicle_line.txt on a new line just above the")
  w("  closing </Vehicles>." .. (#areas > 1 and " Do this once in each of the places above." or ""))
  w("  If there is more than one <" .. d.set .. ">, use the one with the usual patrol cars.")
  w("  The car then uses the officers and weapons of that <" .. d.set .. ">.")
  w("")
  w("  Then set the chances. The chance numbers of all cars in one <Vehicles> list")
  w("  must add up to 100. This car has " .. i.chance .. ", so the others share " .. (100 - i.chance) .. ".")
  if i.chance <= 97 then
    local rest = 100 - i.chance
    local each = rest // 3
    w(string.format("  Example with three other cars: %d, %d and %d.", each, each, rest - 2 * each))
  else
    w("  That leaves nothing useful for the other cars: a lower share is better.")
  end
  if i.type == "LocalPatrol" then special_areas(w, d, areas, i.type) end
  w("")
  w("Block 2: own entry in the menu")
  w("  File: SpecialUnits.xml")
  w("  Paste the whole text of 2_special_unit.txt on a new line just above the last")
  w("  line, </" .. d.root .. ">.")
  w("  The unit is defined only for the areas you ticked in Upfit. What the plugin does")
  w("  when you call it somewhere else is not known.")
  w("")
  afterwards(w, d, i)
end

function G.text(i)
  local out = {}
  local function w(s) out[#out + 1] = s or "" end
  w("Backup setup for " .. i.model)
  w("Written by Upfit. Single player (LSPDFR) only. Not tested in game yet.")
  w("")
  w("The car must be installed and must spawn. A backup entry for a car that is not")
  w("installed can crash LSPDFR.")
  w("")
  if i.stock then
    w(("-"):rep(70))
    w("STOCK LSPDFR 0.4.9")
    w(("-"):rep(70))
    w("")
    w("Nothing to do by hand. Installing this package with LML should put this file into")
    w("the GTA V folder:")
    w("  lspdfr/data/custom/agency_upfit_" .. i.model .. ".xml")
    w("If it is not there afterwards, copy it from the package's gamefiles folder.")
    w("")
    w("In game: go on duty, open the backup menu, switch the agency at the top to")
    w("\"" .. i.name .. "\" and call a patrol unit.")
    w("")
    if i.normal then
      w("You also chose \"Answer normal calls\". That adds:")
      w("  lspdfr/data/custom/backup_upfit_" .. i.model .. ".xml")
      w("This part is a guess. It is not known whether LSPDFR adds the car to the usual")
      w("police of the area or uses it instead of them. If the usual police stop coming,")
      w("delete this one file. No file of LSPDFR itself was changed.")
      if i.type == "StatePatrol" then
        w("Highways have their own entry in LSPDFR, so calls on a highway do not use this")
        w("car.")
      else
        w("Mount Chiliad has its own entry in LSPDFR, so calls there probably do not use")
        w("this car.")
      end
      w("")
    end
    w("Removing it: when you uninstall the package, look into lspdfr/data/custom and")
    w("delete the files with upfit_" .. i.model .. " in their name if they are still there.")
    w("")
  end
  for _, p in ipairs(i.plugins) do plugin(out, i, p, p.areas) end
  return table.concat(out, "\r\n")
end

-- ------------------------------------------------------------ units (since version 0.2) --

local function rule(w, title)
  w(("-"):rep(70))
  w(title)
  w(("-"):rep(70))
  w("")
end

local function cars(u)
  local out = {}
  for i, c in ipairs(u.cars) do out[i] = c.model end
  return table.concat(out, ", ")
end

local function stock_part(w, i)
  local custom = "  lspdfr/data/custom/"
  rule(w, "STOCK LSPDFR 0.4.9")
  w("Nothing to do by hand. Installing this package with LML should put these files into")
  w("the GTA V folder:")
  w(custom .. "agency_upfit_" .. i.model .. ".xml")
  if i.normal then w(custom .. "backup_upfit_" .. i.model .. ".xml") end
  if i.outfits then w(custom .. "outfits_upfit_" .. i.model .. ".xml") end
  w("If they are not there afterwards, copy them from the package's gamefiles folder.")
  w("")
  w("In game: go on duty, open the backup menu and switch the agency at the top. Then")
  w("choose the unit:")
  for _, a in ipairs(i.agencies) do
    w("  \"" .. a.name .. "\"")
    for _, u in ipairs(a.units) do
      w("    " .. u.name .. ": " .. cars(u) .. (u.t.transport and " (prisoner transport only)" or ""))
    end
  end
  w("")
  local k9, duties = false, false
  for _, u in ipairs(i.units) do k9, duties = k9 or u.t.k9, duties or u.t.duties end
  if k9 then
    w("LSPDFR itself has no K9 units. The K9 car comes as a patrol unit without a dog.")
    w("")
  end
  if i.transport then
    w("The patrol units" .. (k9 and " (not the K9 car)" or "") .. " can also be called to pick up prisoners.")
    w("")
  end
  if duties and i.ambient then
    w("The patrol units may patrol on their own.")
    if not i.normal then
      w("LSPDFR seems to pick patrols from the agencies listed for an area. This package")
      w("lists none, because \"Answer normal calls\" is off, so probably none will show up.")
    end
    w("")
  end
  if i.normal then
    w("You also chose \"Answer normal calls\" (the backup_upfit file). This part is a guess.")
    w("It is not known whether LSPDFR adds these units to the usual ones of the area or")
    w("uses them instead. If the usual units stop coming, delete this one file. No file of")
    w("LSPDFR itself was changed. Mount Chiliad and highways have their own entries, so")
    w("patrol calls there probably do not use these units.")
    w("")
  end
  w("Removing it: when you uninstall the package, look into lspdfr/data/custom and")
  w("delete the files with upfit_" .. i.model .. " in their name if they are still there.")
  w("")
end

local function plugin_part(w, i, p)
  local d = p.def
  rule(w, d.title:upper())
  w("Nothing is installed for this plugin yet. You paste blocks from backup_setup/" .. d.key .. "/.")
  w("They are pieces, not complete files: do not copy them into the plugin's folder.")
  w("")
  before(w, d)
  local special, transport, stp = false, false, false
  for _, e in ipairs(p.units) do
    special, transport = special or e.special, transport or e.transport
    stp = stp or e.transport or e.unit.t.transport
  end
  w("The blocks. For each unit choose A or B, not both" .. (special and "; C is extra." or "."))
  w("")
  w("  A. 1_vehicle_line.txt: the car joins the units the plugin already has and uses their")
  w("     officers and weapons.")
  w("     File: DefaultRegions.xml. Paste it just above the closing </Vehicles> of the")
  w("     places named below. Then set the chances: all cars in one <Vehicles> list must")
  w("     add up to 100. A block of Upfit has " .. i.chance .. ". A car without a chance needs one now.")
  w("")
  w("  B. 3_own_set.txt: a <" .. d.set .. "> of its own, with the officers, uniforms, dog and")
  w("     crew chosen in Upfit.")
  w("     File: DefaultRegions.xml. Paste it just above the closing tag of the area, for")
  w("     example </" .. p.areas[1] .. ">. Then set the chances: all <" .. d.set .. "> entries of")
  if i.chance < 100 then
    w("     one area must add up to 100. A block of Upfit has " .. i.chance .. ". If there is one other,")
    w("     write chance=\"" .. (100 - i.chance) .. "\" into its <" .. d.set .. "> line.")
  else
    w("     one area must add up to 100. A block of Upfit has 100, so others would never come.")
  end
  if special then
    w("")
    w("  C. 2_special_unit.txt: an entry of its own in the backup menu.")
    w("     File: SpecialUnits.xml. Paste it just above the last line, </" .. d.root .. ">.")
    w("     It is defined only for the areas you ticked.")
  end
  if transport then
    w("")
    w("  4_transport_line.txt: the car also picks up prisoners. Paste it like A into the")
    w("     places under \"Prisoners\".")
  end
  if stp and d.id == "ub" then
    w("")
    w("  Prisoner transport is called through the Stop The Ped plugin. Without it nothing")
    w("  uses those blocks.")
  end
  local patrol = false
  for _, e in ipairs(p.units) do
    local u = e.unit
    local head = "UNIT " .. u.index .. ": " .. u.title .. " (" .. cars(u) .. ")"
    w("")
    w(head)
    w("  Folder: backup_setup/" .. d.key .. "/" .. e.dir)
    w("  A:")
    for _, a in ipairs(p.areas) do w("    " .. path(d.root, e.element, a, d.set, "Vehicles")) end
    w("  B:")
    for _, a in ipairs(p.areas) do w("    " .. path(d.root, e.element, a)) end
    if e.transport then
      w("  Prisoners:")
      for _, a in ipairs(p.areas) do w("    " .. path(d.root, "PoliceTransport", a, d.set, "Vehicles")) end
    end
    if e.special and u.t.air then
      w("  C: the crew leaves the helicopter on a rope, so the model needs rope support.")
    elseif u.t.air then
      w("  No C: the plugin's documentation says helicopters do not work as special units.")
    elseif u.t.k9 and not e.special then
      w("  No C: this plugin's special units cannot have a dog.")
    end
    patrol = patrol or e.element == "LocalPatrol"
  end
  if patrol then
    special_areas(w, d, p.areas, "LocalPatrol", "block A of a local patrol unit")
  end
  w("")
  if #p.units > 1 then
    w("The blocks of units 2 and up have their own marks, for example")
    w("<!-- Upfit: " .. i.model .. " unit 2 begin -->. Remove those blocks too when you remove the cars.")
    w("")
  end
  afterwards(w, d, i)
end

function G.units_text(i)
  local out, others, seen = {}, {}, {}
  local function w(s) out[#out + 1] = s or "" end
  for _, u in ipairs(i.units) do
    for _, c in ipairs(u.cars) do
      if not c.own and not seen[c.model] then seen[c.model] = true; others[#others + 1] = c.model end
    end
  end
  w("Backup setup for " .. i.model)
  w("Written by Upfit. Single player (LSPDFR) only. Not tested in game yet.")
  w("")
  w("The car must be installed and must spawn. A backup entry for a car that is not")
  w("installed can crash LSPDFR.")
  if #others > 0 then
    w("These are not in this package and must be installed too:")
    for _, m in ipairs(others) do w("  " .. m) end
  end
  w("")
  if i.eup then
    w("UNIFORMS: these units wear EUP clothes. EUP is not part of this package. Install the")
    w("same EUP packs the numbers were taken from, or the officers wear wrong or invisible")
    w("clothes. Rain and snow uniforms work in the two plugins only.")
    w("")
  end
  if i.stock then stock_part(w, i) end
  for _, p in ipairs(i.plugins) do plugin_part(w, i, p) end
  return table.concat(out, "\r\n")
end

return G
