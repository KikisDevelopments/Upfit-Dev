-- Upfit: LVC siren tones for mycar (gameName MYCAR). Remove this folder to undo.
-- NOT YET TESTED ON A LIVE SERVER.
if SIREN_ASSIGNMENTS and SIREN_ASSIGNMENTS['MYCAR'] == nil then  -- the owner's own entry wins
  RequestScriptAudioBank('DLC_WMSIRENS\\SIRENPACK_ONE', false)
  -- number of a tone in SIRENS; adds the tone when the table does not have it yet
  local function tone(new)
    for i, old in ipairs(SIRENS) do
      if old.String == new.String and old.Ref == new.Ref then return i end
    end
    SIRENS[#SIRENS + 1] = new
    return #SIRENS
  end
  local custom1 = tone({ Name = 'It\'s "A"', String = 'SIREN_ALPHA', Ref = 'DLC_WMSIRENS_SOUNDSET' })
  local custom2 = tone({ Name = 'Bravo', String = 'SIREN_BRAVO', Ref = 'DLC_WMSIRENS_SOUNDSET' })
  local custom3 = tone({ Name = 'Slow', String = 'RESIDENT_VEHICLES_SIREN_WAIL_03', Ref = 0 })
  SIREN_ASSIGNMENTS['MYCAR'] = { custom1, 2, custom2, custom3, custom2 }
end
