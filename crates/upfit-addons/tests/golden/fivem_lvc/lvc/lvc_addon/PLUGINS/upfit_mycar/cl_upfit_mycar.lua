-- Upfit: LVC siren tones for mycar (gameName MYCAR). Remove this folder to undo.
-- NOT YET TESTED ON A LIVE SERVER.
if SIREN_ASSIGNMENTS and SIREN_ASSIGNMENTS['MYCAR'] == nil then  -- the owner's own entry wins
  SIREN_ASSIGNMENTS['MYCAR'] = { 1, 2, 3, 4 }
end
