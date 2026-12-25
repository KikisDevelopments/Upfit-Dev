-- Upfit snippet. NOT YET TESTED ON A LIVE SERVER.
-- Paste into: qbx_core/shared/vehicles.lua, directly below `return {`
-- The `name` in backticks is FiveM's own Lua; other Lua tools call it an error.
local copy_only_what_is_between_the_markers = {
-- >>> copy from here
    mycar = {
        name = 'Cruiser',
        brand = 'Acme',
        model = 'mycar',
        price = 45000,
        category = 'emergency',
        type = 'automobile',
        hash = `mycar`,
    },
-- <<< to here
}
