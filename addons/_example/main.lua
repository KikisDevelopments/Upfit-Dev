-- Hello-world Upfit add-on (docs/addons.md walks through this file).
-- The script returns a table: static declarations (forms, actions, importers) plus
-- functions the host calls with `ctx` (host API v1, read-only) and `data` (this add-on's
-- stored form data, defaults filled in).

local M = {}

M.forms = {
  {
    id = "hello",
    title = "Hello",
    sections = {
      {
        id = "main", title = "Greeting",
        fields = {
          { id = "greeting", label = "Greeting", type = "text", default = "Hello", max_len = 40 },
          { id = "loud", label = "Shout", type = "bool" },
          { id = "lamp", label = "Lamp extra", type = "extra", help = "Shown lit in the preview." },
        },
      },
    },
  },
}

M.actions = {
  { id = "reset", label = "Reset greeting", form = "hello" },
}

M.importers = {
  { id = "txt", label = "Import greeting from text", extensions = { "txt" } },
}

local function message(ctx, d)
  local s = (d.greeting or "Hello") .. ", " .. ctx.model_name .. "!"
  if d.loud then s = string.upper(s) end
  return s
end

function M.validate(ctx, data)
  local d = data.hello
  local out = {}
  if d.lamp ~= nil then
    local found = false
    for _, e in ipairs(ctx.extras) do if e.number == d.lamp then found = true end end
    if not found then
      out[#out + 1] = { severity = "error", code = "HELLO/E1", message = "extra " .. d.lamp .. " is not on the model", form = "hello", field = "lamp" }
    end
  end
  upfit.log("validated", #out, "finding(s)")
  return out
end

function M.export(ctx, data, layout)
  local files = { { path = "hello/hello.txt", contents = message(ctx, data.hello) .. "\n" } }
  if layout == "fivem" then
    files[1].fxmanifest = { "-- hello add-on was here" }
  end
  return files
end

function M.preview_states(ctx, data)
  local on = {}
  if data.hello.lamp ~= nil then on = { data.hello.lamp } end
  return { { id = "lamp", label = "Lamp on", extras_on = on } }
end

function M.action(id, ctx, data)
  if id == "reset" then
    data.hello.greeting = "Hello"
    return { data = data, messages = { { severity = "info", message = "greeting reset" } } }
  end
end

function M.import(importer_id, text, ctx)
  return { hello = { greeting = (text:gsub("%s+$", "")) } }
end

return M
