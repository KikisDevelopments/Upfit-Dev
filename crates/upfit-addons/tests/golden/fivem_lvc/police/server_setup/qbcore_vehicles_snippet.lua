-- Upfit snippet. NOT YET TESTED ON A LIVE SERVER.
-- Paste into: qb-core/shared/vehicles.lua, directly below `local Vehicles = {`
-- Entries that start with ['mycar'] = are the form before September 2023: QBCore skips them now.
local copy_only_what_is_between_the_markers = {
-- >>> copy from here
    { model = 'mycar', name = 'Cruiser', brand = 'Acme', price = 45000, category = 'emergency', type = 'automobile', shop = 'none' },
-- <<< to here
}
