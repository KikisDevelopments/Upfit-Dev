-- The siren recipe of "Make this light flash". `motion`, `blank_row`, `setting_or_new` and `fill_row`
-- are copied from addons/tool_light_flash/main.lua, and the steps of `finish` follow its `make`:
-- change them there first. (Add-ons cannot share a library yet.)

local scene = upfit.scene
local L = require("lib")
local F = {}

F.ALTERNATE = { 2863311530, 1431655765 } -- 1010... and 0101...
F.SIZES = {
  { value = "100", label = "1/100, scaleFactor 100 (hidden when off)" },
  { value = "10", label = "1/10, scaleFactor 10" },
  { value = "2", label = "1/2, scaleFactor 2 (bends less when the car is hit)" },
}

local function motion(delta, sequencer)
  return { delta = delta, start = 0, speed = 1, sequencer = sequencer, multiples = 1, direction = false, sync_to_bpm = true }
end

local function blank_row()
  return {
    rotation = motion(0, 0), flashiness = motion(0, 0), corona = { intensity = 50, size = 0.8, pull = 0.15, face_camera = false },
    color = 0xFFFF0000, intensity = 1, light_group = 0, rotate = false, scale = true, scale_factor = 2, flash = true,
    light = true, spot_light = true, cast_shadows = false,
  }
end

-- The project's setting, or a dark one with the game's own lamp values and an id Upfit picks (0).
function F.setting_or_new()
  local s = L.setting()
  if s then return s, false end
  s = upfit.vanilla_siren(1)
  s.id, s.name, s.sirens = 0, "", {}
  for _, k in ipairs({ "left_head_light", "right_head_light", "left_tail_light", "right_tail_light" }) do s[k] = 0 end
  for i = 1, 20 do s.sirens[i] = blank_row() end
  return s, true
end

function F.fill_row(setting, n, delta, colour, factor, step)
  while #setting.sirens < n do setting.sirens[#setting.sirens + 1] = blank_row() end
  local r = blank_row()
  r.flashiness = motion(delta, F.ALTERNATE[(step - 1) % 2 + 1])
  r.color = 0xFF000000 | tonumber(colour:sub(2), 16)
  r.scale_factor = factor
  setting.sirens[n] = r
end

function F.dark(r)
  return not r or (r.flash and r.flashiness.sequencer == 0) or (not r.flash and r.rotate and r.rotation.sequencer == 0)
end

-- `id` holds only light faces: name it, clear its light ID, origin to the lens, axes straight, lens
-- turned to the front (the game turns it back by delta), shrunk. The row is the caller's.
function F.finish(id, n, yaw, factor)
  local name, zm = "siren" .. n, scene.info().space == "zmodeler" and 1 or -1
  for _, k in ipairs(scene.node(id).children) do
    local c = scene.node(k)
    if c.mesh and c.level and c.level ~= "COL" then
      scene.rename(k, name .. "_" .. c.level)
      -- 0 = no lamp of the car switches these faces
      scene.set_prop(k, "upfit.vertex_ids", scene.mesh(k).vertices .. ":0")
      scene.set_prop(k, "upfit.light_id", nil)
    elseif c.kind == "bone" and not c.level then
      scene.set_prop(k, "upfit.light_id", nil)
    end
  end
  scene.set_prop(id, "upfit.light_id", nil)
  scene.reset_axis(id)
  scene.center_axis(id)
  if yaw ~= 0 then
    scene.rotate(id, "y", zm * yaw, "world")
    scene.reset_axis(id)
  end
  scene.scale(id, 1 / factor)
end

return F
