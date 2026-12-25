-- Safe versions of the standard functions whose C code can loop without the VM hook seeing it.
-- Runs once per add-on, before any of its own code.
-- check() stops the script when its time is over.
local check, find, match, gmatch_start, gmatch_step, gsub = ...

local type, select, error, rawget, tostring, setmt = type, select, error, rawget, tostring, setmetatable
local tointeger, tonumber = math.tointeger, tonumber
local concat, sort, rep = table.concat, table.sort, string.rep

-- a finalizer runs inside the garbage collector, where Lua switches the hook off
function setmetatable(t, mt)
  if type(mt) == "table" and rawget(mt, "__gc") ~= nil then
    error("setmetatable: `__gc` is not available to add-ons", 2)
  end
  return setmt(t, mt)
end

string.find, string.match, string.gsub = find, match, gsub

function string.gmatch(s, p, init)
  s, p = tostring(s), tostring(p)
  local pos, last = gmatch_start(s, init), nil
  local function step(e, ...)
    if e == nil then return nil end
    pos, last = e, e
    return ...
  end
  return function()
    if pos == nil then return nil end
    local at = pos
    pos = nil -- an iterator that failed stays finished
    return step(gmatch_step(s, p, at, last))
  end
end

-- ("").rep("", 2^62) copies nothing 2^62 times
function string.rep(s, n, sep)
  if s == "" and (sep == nil or sep == "") then return "" end
  check()
  return rep(s, n, sep)
end

-- one call of these can be slow for a huge text: look at the clock before each
local BIG = 65536
local function timed(f)
  return function(s, ...)
    if type(s) == "string" and #s > BIG then check() end
    return f(s, ...)
  end
end
for _, k in ipairs({ "upper", "lower", "reverse", "byte", "unpack" }) do string[k] = timed(string[k]) end
for _, k in ipairs({ "len", "codepoint", "offset" }) do utf8[k] = timed(utf8[k]) end

local format = string.format
function string.format(f, ...)
  for i = 1, select("#", ...) do
    local v = (select(i, ...))
    if type(v) == "string" and #v > 4194304 then error("string.format: a text longer than 4 MiB", 2) end
    if i > 250 then error("string.format: more than 250 values", 2) end
  end
  return format(f, ...)
end

-- the table functions trust #t, which a metatable can set to 2^62
local function whole(v, what)
  local i = tointeger(tonumber(v))
  if i == nil then error(what .. " (number expected, got " .. type(v) .. ")", 3) end
  return i
end

function table.insert(t, ...)
  local n = select("#", ...)
  local e = #t + 1
  if n == 1 then
    t[e] = (...)
    return
  end
  if n ~= 2 then error("wrong number of arguments to 'insert'", 2) end
  local pos, v = ...
  pos = whole(pos, "bad argument #2 to 'insert'")
  if pos < 1 or pos > e then error("bad argument #2 to 'insert' (position out of bounds)", 2) end
  for i = e, pos + 1, -1 do t[i] = t[i - 1] end
  t[pos] = v
end

function table.remove(t, pos)
  local size = #t
  if pos == nil then
    pos = size
  else
    pos = whole(pos, "bad argument #2 to 'remove'")
    if pos ~= size and (pos < 1 or pos > size + 1) then error("bad argument #2 to 'remove' (position out of bounds)", 2) end
  end
  local v = t[pos]
  for i = pos, size - 1 do t[i] = t[i + 1] end
  if pos < size then pos = size end
  t[pos] = nil
  return v
end

function table.move(a, f, e, t, b)
  f, e, t = whole(f, "bad argument #2 to 'move'"), whole(e, "bad argument #3 to 'move'"), whole(t, "bad argument #4 to 'move'")
  if b == nil then b = a end
  if e >= f then
    if not (f > 0 or e < math.maxinteger + f) then error("bad argument #3 to 'move' (too many elements to move)", 2) end
    if t > math.maxinteger - (e - f + 1) + 1 then error("bad argument #4 to 'move' (destination wrap around)", 2) end
    if t > e or t <= f or b ~= a then
      for i = 0, e - f do b[t + i] = a[f + i] end
    else
      for i = e - f, 0, -1 do b[t + i] = a[f + i] end
    end
  end
  return b
end

local MOST = 5000000 -- more cannot fit in an add-on's memory
function table.concat(t, sep, i, j)
  i = i == nil and 1 or whole(i, "bad argument #3 to 'concat'")
  j = j == nil and #t or whole(j, "bad argument #4 to 'concat'")
  if j >= i and (j - i > MOST or j - i < 0) then error("table.concat: too many values", 2) end
  check()
  return concat(t, sep, i, j)
end

-- a comparison written in Lua is where the hook can stop a sort
function table.sort(t, f)
  if f == nil then return sort(t, function(a, b) return a < b end) end
  if type(f) ~= "function" then error("bad argument #2 to 'sort' (function expected, got " .. type(f) .. ")", 2) end
  return sort(t, function(a, b) return (f(a, b)) end)
end
