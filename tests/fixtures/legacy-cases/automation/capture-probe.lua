script_name = "Hikari capture probe"
script_description = "Legacy automation capture (S3)"
script_author = "hikari"
script_version = "1"

local function out(record)
    local path = os.getenv("HIKARI_CAPTURE_OUT")
    local f = assert(io.open(path, "a"))
    f:write(record, "\n")
    f:close()
end

local json
local function str(s)
    return '"' .. s:gsub('[%c"\\]', function(c)
        local map = { ['"'] = '\\"', ['\\'] = '\\\\', ['\n'] = '\\n', ['\r'] = '\\r', ['\t'] = '\\t' }
        return map[c] or string.format("\\u%04x", c:byte())
    end) .. '"'
end
json = function(v)
    local t = type(v)
    if v == nil then return "null"
    elseif t == "boolean" then return tostring(v)
    elseif t == "number" then
        if v ~= v or v == math.huge or v == -math.huge then return str(tostring(v)) end
        return string.format("%.17g", v)
    elseif t == "string" then return str(v)
    elseif t == "table" then
        local n = #v
        local keys = {}
        for k in pairs(v) do keys[#keys + 1] = k end
        if #keys == n then
            local parts = {}
            for i = 1, n do parts[i] = json(v[i]) end
            return "[" .. table.concat(parts, ",") .. "]"
        end
        table.sort(keys, function(a, b) return tostring(a) < tostring(b) end)
        local parts = {}
        for _, k in ipairs(keys) do parts[#parts + 1] = str(tostring(k)) .. ":" .. json(v[k]) end
        return "{" .. table.concat(parts, ",") .. "}"
    end
    return str("<" .. t .. ">")
end

local function typed(v)
    return { type = type(v), value = (type(v) == "number" or type(v) == "string" or type(v) == "boolean") and v or nil }
end

local modules = { "aegisub.re", "aegisub.unicode", "aegisub.lfs", "lfs", "lpeg", "luabins", "ffi", "bit",
                  "aegisub.util", "aegisub.clipboard", "karaskel", "utils", "unicode", "re", "clipboard",
                  "moonscript", "l0.DependencyControl", "json" }

local function load_runs()
    local path = os.getenv("HIKARI_CAPTURE_RUNS")
    if path == nil or path == "" then return {} end
    local f = assert(io.open(path, "rb"))
    local text = f:read("*a")
    f:close()
    local by_script = {}
    for _, run in ipairs(require("json").decode(text).runs) do
        by_script[run.script] = by_script[run.script] or {}
        table.insert(by_script[run.script], run)
    end
    return by_script
end

local function events_of(subs)
    local idx = {}
    for i = 1, #subs do
        if subs[i].class == "dialogue" then idx[#idx + 1] = i end
    end
    return idx
end

local function dump_document(subs)
    local events, header = {}, {}
    for i = 1, #subs do
        local l = subs[i]
        if l.class == "dialogue" then
            events[#events + 1] = { comment = l.comment, layer = l.layer, start_time = l.start_time,
                end_time = l.end_time, style = l.style, actor = l.actor, margin_l = l.margin_l,
                margin_r = l.margin_r, margin_t = l.margin_t, effect = l.effect, text = l.text,
                extra = type(l.extra) == "table" and next(l.extra) ~= nil and l.extra or nil }
        elseif l.class == "style" then
            header[#header + 1] = "style " .. tostring(l.name)
        elseif l.class == "info" then
            header[#header + 1] = "info " .. tostring(l.key) .. "=" .. tostring(l.value)
        end
    end
    return { events = events, header = header }
end

local function answer_dialog(run, record)
    local n = 0
    return function(controls, buttons, ids)
        n = n + 1
        local request = { buttons = buttons or {}, controls = {} }
        for _, c in ipairs(controls) do
            request.controls[#request.controls + 1] = tostring(c.class) .. ":" .. tostring(c.name or "")
        end
        record.dialogs[#record.dialogs + 1] = request
        local answer = run.dialogs and run.dialogs[n]
        if not answer then error("probe: no answer for dialog " .. n) end
        local values = {}
        for _, c in ipairs(controls) do
            if c.name then
                local class = tostring(c.class):lower()
                local v
                if class == "edit" or class == "textbox" then v = c.text or c.value or ""
                elseif class == "checkbox" then v = c.value and true or false
                elseif class == "intedit" or class == "floatedit" then v = tonumber(c.value) or 0
                elseif class == "color" and not c.value then v = "#000000"
                elseif class == "coloralpha" and not c.value then v = "#00000000"
                else v = c.value or c.text or "" end
                values[c.name] = v
            end
        end
        for k, v in pairs(answer.values or {}) do values[k] = v end
        local button = answer.button
        if buttons == nil or #buttons == 0 then button = (button == "OK") end
        return button, values
    end
end

local function run_macro(subs, run, procs)
    local record = { macro = run.macro, selection = run.selection, active = run.active, dialogs = {}, log = {} }
    local proc = procs[run.macro]
    if not proc then
        record.ok = false
        record.error = "probe: the script registered no macro named " .. run.macro
        return record
    end
    local saved = {}
    for i = 1, #subs do saved[i] = subs[i] end
    local first = events_of(subs)
    local sel = {}
    for _, o in ipairs(run.selection) do sel[#sel + 1] = first[o] end
    local real_display, real_log = aegisub.dialog.display, aegisub.log
    aegisub.dialog.display = answer_dialog(run, record)
    aegisub.log = function(...)
        local parts = {}
        for i = 1, select("#", ...) do parts[i] = tostring((select(i, ...))) end
        record.log[#record.log + 1] = table.concat(parts, "|")
    end
    local ok, a, b = xpcall(function() return proc(subs, sel, first[run.active]) end, debug.traceback)
    aegisub.dialog.display, aegisub.log = real_display, real_log
    record.ok = ok
    if not ok then
        record.error = tostring(a):match("[^\n]*")
    else
        local after = events_of(subs)
        local base = (after[1] or (#subs + 1)) - 1
        if type(a) == "table" then
            record.returned_selection = {}
            for _, i in ipairs(a) do record.returned_selection[#record.returned_selection + 1] = i - base end
        end
        if type(b) == "number" then record.returned_active = b - base end
    end
    record.document = dump_document(subs)
    local now = events_of(subs)
    if #now > 0 then subs.deleterange(now[1], #subs) end
    for i = first[1] or (#saved + 1), #saved do subs.append(saved[i]) end
    return record
end

local function capture_corpus(subs)
    local runs = subs and load_runs() or {}
    local result = { case = "corpus", lua_version = _VERSION, jit = jit and jit.version or nil,
                     package_path = package.path, package_cpath = package.cpath, modules = {}, scripts = {},
                     shared_package_loaded = true }
    -- The LuaJIT build's Lua 5.2 extensions (LUAJIT_ENABLE_LUA52COMPAT: the
    -- legacy Windows build has them, the Linux package's distribution LuaJIT
    -- does not) and string.buffer (LUAJIT_DISABLE_BUFFER on legacy Windows).
    local ipairs_meta = false
    pcall(function()
        for _ in ipairs(setmetatable({}, { __ipairs = function() ipairs_meta = true; return function() end end })) do end
    end)
    result.lua_features = { table_pack = type(table.pack), ipairs_metamethod = ipairs_meta,
                            break_anywhere = loadstring("repeat break; local x = 1 until true") ~= nil,
                            string_buffer = (pcall(require, "string.buffer")) }
    local api = {}
    for k, v in pairs(aegisub) do api[#api + 1] = k .. ":" .. type(v) end
    table.sort(api)
    result.aegisub_api = api
    for _, m in ipairs(modules) do
        local ok, mod = pcall(require, m)
        result.modules[m] = { ok = ok, type = type(mod), error = (not ok) and tostring(mod):match("[^\n]*") or nil }
    end
    result.stubs = {}
    for _, fn in ipairs({ "set_undo_point", "progress", "debug", "cancel" }) do
        result.stubs[fn] = type(aegisub[fn])
    end
    local ok_undo, undo = pcall(function() return aegisub.set_undo_point("probe") end)
    result.stubs.set_undo_point_call = { ok = ok_undo, result = typed(undo) }

    local list = assert(io.open(os.getenv("HIKARI_CAPTURE_CORPUS")))
    local real_macro, real_filter = aegisub.register_macro, aegisub.register_filter
    for path in list:lines() do
        if path ~= "" then
            local rec = { file = path:match("[^/\\]+$"), registrations = {} }
            local procs = {}
            -- Each legacy script has a Lua state of its own; here a script runs
            -- in the real globals (modules such as DependencyControl read
            -- script_* from them), cleared of the probe's own script_* and
            -- restored afterwards.
            local saved = {}
            for k, v in pairs(_G) do saved[k] = v end
            script_name, script_description, script_author, script_version, script_namespace = nil, nil, nil, nil, nil
            aegisub.register_macro = function(name, desc, proc, valid, active)
                if type(name) == "string" then procs[name] = proc end
                rec.registrations[#rec.registrations + 1] = { kind = "macro", name = typed(name), description = typed(desc),
                    processing = type(proc), validation = type(valid), is_active = type(active) }
            end
            aegisub.register_filter = function(name, desc, prio, proc, cfg)
                rec.registrations[#rec.registrations + 1] = { kind = "filter", name = typed(name), description = typed(desc),
                    priority = typed(prio), processing = type(proc), configuration = type(cfg) }
            end
            local chunk, err
            if path:match("%.moon$") then
                local okm, ms = pcall(require, "moonscript.base")
                if okm then chunk, err = ms.loadfile(path) else chunk, err = nil, "moonscript unavailable: " .. tostring(ms) end
            else
                -- The host removes loadfile (legacy replaces it with include):
                -- read the file and compile it under its own name, BOM skipped.
                local f, openErr = io.open(path, "rb")
                if not f then
                    chunk, err = nil, openErr
                else
                    local text = f:read("*a")
                    f:close()
                    if text:sub(1, 3) == "\239\187\191" then text = text:sub(4) end
                    chunk, err = loadstring(text, "@" .. path)
                end
            end
            if not chunk then
                rec.loaded = false
                rec.error = tostring(err)
            else
                local ok, e = xpcall(chunk, debug.traceback)
                rec.loaded = ok
                rec.error = (not ok) and tostring(e) or nil
            end
            rec.script_name = typed(rawget(_G, "script_name"))
            rec.script_description = typed(rawget(_G, "script_description"))
            rec.script_author = typed(rawget(_G, "script_author"))
            rec.script_version = typed(rawget(_G, "script_version"))
            rec.script_namespace = typed(rawget(_G, "script_namespace"))
            if runs[rec.file] then
                rec.runs = {}
                for _, run in ipairs(runs[rec.file]) do
                    if rec.loaded then
                        rec.runs[#rec.runs + 1] = run_macro(subs, run, procs)
                    else
                        rec.runs[#rec.runs + 1] = { macro = run.macro, ok = false, error = "probe: the script did not load" }
                    end
                end
            end
            for k in pairs(_G) do
                if saved[k] == nil then rawset(_G, k, nil) end
            end
            for k, v in pairs(saved) do rawset(_G, k, v) end
            result.scripts[#result.scripts + 1] = rec
        end
    end
    list:close()
    aegisub.register_macro, aegisub.register_filter = real_macro, real_filter
    out(json(result))
end

aegisub.register_macro("Capture corpus", "corpus", function(subs)
    local ok, err = pcall(capture_corpus, subs)
    if not ok then out(json({ case = "corpus", ok = false, error = tostring(err) })) end
end)

if os.getenv("HIKARI_CAPTURE_AT_LOAD") then
    local ok, err = pcall(capture_corpus)
    if not ok then out(json({ case = "corpus", ok = false, error = tostring(err), at_load = true })) end
end
