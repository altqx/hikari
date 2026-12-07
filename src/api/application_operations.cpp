#include "operations.h"

#include "hikari/application/hotkeys.h"

#include <algorithm>
#include <cctype>

namespace hikari::api::detail {

Json panelJson(const PanelState &panel)
{
    return Json::object({{"panel", Json(panel.id)},
                         {"title", Json(panel.title)},
                         {"open", Json(panel.open)},
                         {"floating", Json(panel.floating)},
                         {"focused", Json(panel.focused)}});
}

std::string lowerAscii(std::string_view s)
{
    std::string out(s);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) { return char(std::tolower(c)); });
    return out;
}

namespace {

Result apiVersion(const Context &, const Json &)
{
    return Json::object({{"version", Json(kApiVersion)}});
}

std::string macroCommand(std::string_view file, int ordinal)
{
    return "macro:" + std::string(file) + ":" + std::to_string(ordinal);
}

Result commandsList(const Context &context, const Json &params)
{
    if (!context.host.commands)
        return fail(errors::kUnavailable, "No commands are available.");
    const Json *window = params.find("window");
    const std::string query = params.find("query") ? lowerAscii(params.find("query")->asString()) : std::string();
    Json list = Json::array();
    for (const application::HotkeyAction &action : application::hotkeyActions()) {
        const std::string name = application::hotkeyName(action.id);
        if (name.empty() || application::isRetiredHotkey(action.id))
            continue;
        const std::string windowName = lowerAscii(application::hotkeyWindowName(application::hotkeyType(action.id)));
        if (window && window->asString() != windowName)
            continue;
        if (!query.empty() && lowerAscii(action.symbol).find(query) == std::string::npos &&
            lowerAscii(name).find(query) == std::string::npos)
            continue;
        const auto state = context.host.commands->state(action.symbol);
        if (!state)
            continue;
        Json keys = Json::array();
        for (const std::string &k : state->keys)
            keys.push(Json(k));
        Json entry = Json::object({{"command", Json(action.symbol)},
                                   {"name", Json(name)},
                                   {"window", Json(windowName)},
                                   {"enabled", Json(state->enabled)},
                                   {"keys", keys}});
        if (!state->enabled && !state->disabledReason.empty())
            entry["disabledReason"] = Json(state->disabledReason);
        entry["kind"] = Json("hotkey");
        list.push(std::move(entry));
    }
    const bool global = !window || window->asString() == "global";
    const auto matches = [&](std::string_view command, std::string_view name) {
        return query.empty() || lowerAscii(command).find(query) != std::string::npos ||
               lowerAscii(name).find(query) != std::string::npos;
    };
    if (global && context.host.macros)
        for (const MacroInfo &m : context.host.macros->macros()) {
            const std::string command = macroCommand(m.file, m.ordinal);
            if (!matches(command, m.macro))
                continue;
            Json entry = Json::object({{"command", Json(command)},
                                       {"name", Json(m.macro)},
                                       {"window", Json("global")},
                                       {"enabled", Json(m.enabled)},
                                       {"keys", Json::array()},
                                       {"kind", Json("macro")},
                                       {"file", Json(m.file)},
                                       {"macro", Json(m.macro)}});
            if (!m.enabled && !m.disabledReason.empty())
                entry["disabledReason"] = Json(m.disabledReason);
            list.push(std::move(entry));
        }
    if (global && context.host.plugins)
        for (const PluginState &plugin : context.host.plugins->plugins())
            for (const PluginCommand &c : plugin.commands)
                if (matches(c.command, c.title)) {
                    Json entry = Json::object({{"command", Json(c.command)},
                                               {"name", Json(c.title)},
                                               {"window", Json("global")},
                                               {"enabled", Json(c.enabled)},
                                               {"keys", Json::array()},
                                               {"kind", Json("plugin")}});
                    if (!c.enabled && !c.disabledReason.empty())
                        entry["disabledReason"] = Json(c.disabledReason);
                    list.push(std::move(entry));
                }
    return Json::object({{"commands", list}});
}

Result panelsList(const Context &context, const Json &)
{
    if (!context.host.panels)
        return fail(errors::kUnavailable, "No panels are available.");
    Json list = Json::array();
    for (const PanelState &panel : context.host.panels->panels())
        list.push(panelJson(panel));
    return Json::object({{"panels", list}});
}

Json settingJson(const application::SettingValue &value)
{
    return std::visit(
        [](const auto &v) -> Json {
            using T = std::decay_t<decltype(v)>;
            if constexpr (std::is_same_v<T, std::vector<std::string>>) {
                Json list = Json::array();
                for (const std::string &s : v)
                    list.push(Json(s));
                return list;
            } else {
                return Json(v);
            }
        },
        value);
}

std::string_view typeName(application::SettingType type)
{
    switch (type) {
    case application::SettingType::Bool: return "boolean";
    case application::SettingType::Int: return "integer";
    case application::SettingType::String: return "string";
    case application::SettingType::StringList: return "stringList";
    }
    return "string";
}

const application::SettingDefinition *offered(std::string_view id)
{
    const auto *definition = application::findSetting(id);
    if (!definition || definition->disposition != application::SettingDisposition::Mapped ||
        std::ranges::contains(application::unreadSettings(), id))
        return nullptr;
    return definition;
}

bool keptFrom(const Caller &caller, std::string_view id)
{
    return caller.reviewed && (id.starts_with("privacy.") || id.starts_with("recent."));
}

constexpr std::string_view kPluginSettingPrefix = "plugin.";

std::string pluginSettingId(const PluginSettingState &setting)
{
    return std::string(kPluginSettingPrefix) + setting.plugin + "." + setting.setting;
}

std::string_view pluginTypeName(std::string_view type)
{
    if (type == "boolean" || type == "integer" || type == "number")
        return type;
    return type == "list" ? "stringList" : "string";
}

std::vector<PluginSettingState> pluginSettings(const Context &context)
{
    return context.host.settingsWindow ? context.host.settingsWindow->pluginSettings() : std::vector<PluginSettingState>{};
}

std::optional<PluginSettingState> findPluginSetting(const Context &context, std::string_view id)
{
    if (!id.starts_with(kPluginSettingPrefix))
        return std::nullopt;
    for (PluginSettingState &setting : pluginSettings(context))
        if (pluginSettingId(setting) == id)
            return std::move(setting);
    return std::nullopt;
}

Result secretRefused(std::string_view id)
{
    return fail(errors::kRefused, "\"" + std::string(id) + "\" is a secret; only its plugin reads it.",
                Json::object({{"setting", Json(std::string(id))}, {"reason", Json("private")}}));
}

Result settingsList(const Context &context, const Json &params)
{
    if (!context.host.settings)
        return fail(errors::kUnavailable, "No settings are available.");
    const std::string prefix = params.find("prefix") ? params.find("prefix")->asString() : std::string();
    Json list = Json::array();
    for (const application::SettingDefinition &definition : application::settingDefinitions()) {
        if (!offered(definition.id) || !definition.id.starts_with(prefix) || keptFrom(context.caller, definition.id))
            continue;
        Json entry = Json::object({{"setting", Json(definition.id)},
                                   {"type", Json(typeName(definition.type))},
                                   {"scope", Json(application::scopeName(definition.scope))},
                                   {"default", settingJson(definition.defaultValue)},
                                   {"value", settingJson(context.host.settings->value(definition.id))},
                                   {"source", Json("app")},
                                   {"projectable", Json(definition.projectable)}});
        if (context.host.settingsWindow)
            if (std::string title = context.host.settingsWindow->title(definition.id); !title.empty())
                entry["title"] = Json(std::move(title));
        list.push(std::move(entry));
    }
    for (const PluginSettingState &setting : pluginSettings(context)) {
        const std::string id = pluginSettingId(setting);
        if (!id.starts_with(prefix) || setting.type == "secret")
            continue;
        Json entry = Json::object({{"setting", Json(id)},
                                   {"type", Json(pluginTypeName(setting.type))},
                                   {"scope", Json("profile")},
                                   {"title", Json(setting.title)},
                                   {"source", Json(setting.plugin)},
                                   {"projectable", Json(setting.projectable)},
                                   {"default", setting.defaultValue},
                                   {"value", setting.value}});
        list.push(std::move(entry));
    }
    return Json::object({{"settings", list}});
}

Result settingsGet(const Context &context, const Json &params)
{
    if (!context.host.settings)
        return fail(errors::kUnavailable, "No settings are available.");
    Json values = Json::object();
    for (const Json &id : params.find("settings")->asArray()) {
        if (const auto plugin = findPluginSetting(context, id.asString())) {
            if (plugin->type == "secret")
                return secretRefused(id.asString());
            values[id.asString()] = plugin->value;
            continue;
        }
        if (!offered(id.asString()))
            return fail(errors::kNotFound, "No setting is named \"" + id.asString() + "\".",
                        Json::object({{"setting", id}}));
        if (keptFrom(context.caller, id.asString()))
            return fail(errors::kRefused, "AI callers can't read \"" + id.asString() + "\": privacy.* and recent.* settings stay private.",
                        Json::object({{"setting", id}, {"reason", Json("private")}}));
        values[id.asString()] = settingJson(context.host.settings->value(id.asString()));
    }
    return Json::object({{"values", values}});
}

Result settingsOpen(const Context &context, const Json &params)
{
    if (!context.host.settingsWindow)
        return fail(errors::kUnavailable, "The Settings window isn't available.");
    const std::string id = params.find("setting") ? params.find("setting")->asString() : std::string();
    if (!id.empty()) {
        if (!findPluginSetting(context, id) && !offered(id))
            return fail(errors::kNotFound, "No setting is named \"" + id + "\".", Json::object({{"setting", Json(id)}}));
        if (keptFrom(context.caller, id))
            return fail(errors::kRefused, "AI callers can't open \"" + id + "\": privacy.* and recent.* settings stay private.",
                        Json::object({{"setting", Json(id)}, {"reason", Json("private")}}));
    }
    const Json *scope = params.find("scope");
    context.host.settingsWindow->open(id, scope && scope->asString() == "project");
    return Json::object({{"opened", Json(true)}});
}

Result commandsRun(const Context &context, const Json &params)
{
    if (!context.host.commands)
        return fail(errors::kUnavailable, "No commands are available.");
    const std::string &command = params.find("command")->asString();
    const auto ran = Json::object({{"command", Json(command)}, {"ran", Json(true)}});
    const auto notFound = [&] {
        return fail(errors::kNotFound, "No command is named \"" + command + "\".", Json::object({{"command", Json(command)}}));
    };
    if (command.starts_with("macro:")) {
        if (!context.host.macros)
            return notFound();
        for (const MacroInfo &m : context.host.macros->macros())
            if (macroCommand(m.file, m.ordinal) == command) {
                if (!m.enabled)
                    return fail(errors::kRefused, m.disabledReason.empty() ? "The macro is disabled." : m.disabledReason,
                                Json::object({{"reason", Json("disabled")}}));
                switch (context.host.macros->runMacro(MacroRequest{m.file, m.macro, {}, false}, [](LuaRun) {})) {
                case MacroStart::Started:
                    return ran;
                case MacroStart::Busy:
                    return fail(errors::kBusy, "Another macro is running; try again when it ends.");
                default:
                    return fail(errors::kRefused, "The command did not run.", Json::object({{"reason", Json("not_run")}}));
                }
            }
        return notFound();
    }
    if (command.starts_with("plugin.")) {
        const std::size_t dot = command.rfind('.');
        if (!context.host.plugins || dot <= 7)
            return notFound();
        const std::string plugin = command.substr(7, dot - 7);
        if (context.caller.id == "plugin:" + plugin)
            return fail(errors::kRefused, "A plugin can't run its own command through commands.run.",
                        Json::object({{"reason", Json("self")}}));
        switch (context.host.plugins->run(plugin, command.substr(dot + 1), viaOf(context.caller))) {
        case PluginRun::Ran:
            return ran;
        case PluginRun::Disabled:
            return disabled(*context.host.plugins, command);
        case PluginRun::NotRunning:
            return fail(errors::kRefused, "The plugin isn't running.", Json::object({{"reason", Json("disabled")}}));
        default:
            return notFound();
        }
    }
    const int id = application::hotkeyIdOf(command);
    const auto state = id && !application::isRetiredHotkey(id) ? context.host.commands->state(command) : std::nullopt;
    if (!state)
        return notFound();
    if (!state->enabled)
        return fail(errors::kRefused, state->disabledReason.empty() ? "The command is disabled." : state->disabledReason,
                    Json::object({{"reason", Json("disabled")}}));
    if (!context.host.commands->run(command))
        return fail(errors::kRefused, "The command did not run.", Json::object({{"reason", Json("not_run")}}));
    return ran;
}

std::optional<PanelState> panelNamed(const PanelHost &panels, std::string_view id)
{
    for (const PanelState &panel : panels.panels())
        if (panel.id == id)
            return panel;
    return std::nullopt;
}

SyncHandler panelChange(std::function<bool(PanelHost &, std::string_view)> change)
{
    return [change = std::move(change)](const Context &context, const Json &params) -> Result {
        if (!context.host.panels)
            return fail(errors::kUnavailable, "No panels are available.");
        const std::string &id = params.find("panel")->asString();
        if (!panelNamed(*context.host.panels, id) || !change(*context.host.panels, id))
            return fail(errors::kNotFound, "No panel is named \"" + id + "\".", Json::object({{"panel", Json(id)}}));
        return panelJson(*panelNamed(*context.host.panels, id));
    };
}

bool fitsType(const Json &value, application::SettingType type)
{
    switch (type) {
    case application::SettingType::Bool: return value.isBool();
    case application::SettingType::Int: return value.isInt();
    case application::SettingType::String: return value.isString();
    case application::SettingType::StringList:
        return value.isArray() && std::all_of(value.asArray().begin(), value.asArray().end(), [](const Json &v) { return v.isString(); });
    }
    return false;
}

application::SettingValue settingValue(const Json &value)
{
    if (value.isBool())
        return value.asBool();
    if (value.isInt())
        return value.asInt();
    if (value.isString())
        return value.asString();
    std::vector<std::string> list;
    for (const Json &item : value.asArray())
        list.push_back(item.asString());
    return list;
}

Result settingsSet(const Context &context, const Json &params)
{
    if (!context.host.settings)
        return fail(errors::kUnavailable, "No settings are available.");
    const std::string &id = params.find("setting")->asString();
    if (const auto plugin = findPluginSetting(context, id)) {
        if (plugin->type == "secret")
            return secretRefused(id);
        if (const auto refused = context.host.settingsWindow->setPluginSetting(plugin->plugin, plugin->setting,
                                                                                *params.find("value")))
            return fail(errors::kInvalidParams, "Parameter /value: " + *refused, Json::object({{"pointer", Json("/value")}}));
        return Json::object({{"setting", Json(id)}, {"value", findPluginSetting(context, id)->value}});
    }
    const auto *definition = offered(id);
    if (!definition)
        return fail(errors::kNotFound, "No setting is named \"" + id + "\".", Json::object({{"setting", Json(id)}}));
    if (context.caller.reviewed && id == "ai.exclude")
        return fail(errors::kRefused, "AI callers can't change ai.exclude; only the user decides what is never sent.",
                    Json::object({{"setting", Json(id)}, {"reason", Json("private")}}));
    const Json &value = *params.find("value");
    if (!fitsType(value, definition->type))
        return fail(errors::kInvalidParams, "Parameter /value: expected " + std::string(typeName(definition->type)) + ".",
                    Json::object({{"pointer", Json("/value")}}));
    if (!context.host.settings->set(id, settingValue(value)))
        return fail(errors::kRefused, "The setting cannot be changed.", Json::object({{"reason", Json("refused")}}));
    return Json::object({{"setting", Json(id)}, {"value", settingJson(context.host.settings->value(id))}});
}

void write(Registry &registry, std::string name, std::string summary, std::string_view params, std::string_view result,
           SyncHandler handler)
{
    registry.add(Operation{std::move(name), Access::Write, std::move(summary), schema(params), schema(result), 1,
                           std::nullopt, now(std::move(handler))});
}

constexpr std::string_view kPanelParams = R"({"type": "object", "properties": {"panel": {"type": "string",
    "description": "A panel id from panels.list."}}, "required": ["panel"], "additionalProperties": false})";
constexpr std::string_view kPanelResult = R"({"type": "object", "properties": {
    "panel": {"type": "string"}, "title": {"type": "string"}, "open": {"type": "boolean"},
    "floating": {"type": "boolean"}, "focused": {"type": "boolean"}},
    "required": ["panel", "title", "open", "floating", "focused"], "additionalProperties": false})";

void read(Registry &registry, std::string name, std::string summary, std::string_view params, std::string_view result,
          SyncHandler handler)
{
    registry.add(Operation{std::move(name), Access::Read, std::move(summary), schema(params), schema(result), 1,
                           std::nullopt, now(std::move(handler))});
}

}

void addApplicationOperations(Registry &registry)
{
    read(registry, "api.version", "The API version: it grows by one with each release that adds to the API.",
         R"({"type": "object", "additionalProperties": false})",
         R"({"type": "object", "properties": {"version": {"type": "integer", "minimum": 0}},
             "required": ["version"], "additionalProperties": false})",
         apiVersion);
    read(registry, "commands.list", "The commands of menus, toolbars and shortcuts, with their enabled state and keys.",
         R"({"type": "object", "properties": {
             "window": {"enum": ["global", "subtitles", "editor", "video", "audio", "node graph"]},
             "query": {"type": "string", "description": "A case-insensitive part of the command id or its name."}},
             "additionalProperties": false})",
         R"({"type": "object", "properties": {"commands": {"type": "array", "items": {"type": "object", "properties": {
             "command": {"type": "string", "description": "The stable command id, e.g. GLOBAL_SAVE_SUBS."},
             "name": {"type": "string", "description": "The English name the shortcut editor shows."},
             "window": {"enum": ["global", "subtitles", "editor", "video", "audio", "node graph"]},
             "enabled": {"type": "boolean"},
             "disabledReason": {"type": "string"},
             "keys": {"type": "array", "items": {"type": "string"}},
             "kind": {"enum": ["hotkey", "macro", "plugin"],
                 "description": "Always given: a HikariSub command, an Automation macro (macro:<file>:<ordinal>) or a plugin's (plugin.<id>.<command>)."},
             "file": {"type": "string", "description": "A macro's script file name."},
             "macro": {"type": "string", "description": "A macro's name."}},
             "required": ["command", "name", "window", "enabled", "keys"], "additionalProperties": false}}},
             "required": ["commands"], "additionalProperties": false})",
         commandsList);
    read(registry, "panels.list", "The workspace panels and whether each is open, floating or focused.",
         R"({"type": "object", "additionalProperties": false})",
         R"({"type": "object", "properties": {"panels": {"type": "array", "items": {"type": "object", "properties": {
             "panel": {"type": "string"}, "title": {"type": "string"}, "open": {"type": "boolean"},
             "floating": {"type": "boolean"}, "focused": {"type": "boolean"}},
             "required": ["panel", "title", "open", "floating", "focused"], "additionalProperties": false}}},
             "required": ["panels"], "additionalProperties": false})",
         panelsList);
    read(registry, "settings.list", "Settings with their type, scope, default and current value, plugins' settings as plugin.<plugin id>.<setting id>.",
         R"({"type": "object", "properties": {"prefix": {"type": "string", "description": "Only ids starting with it, e.g. grid."}},
             "additionalProperties": false})",
         R"({"type": "object", "properties": {"settings": {"type": "array", "items": {"type": "object", "properties": {
             "setting": {"type": "string"},
             "type": {"enum": ["boolean", "integer", "number", "string", "stringList"]},
             "scope": {"enum": ["profile", "collections", "workspace"]},
             "default": {"$ref": "#/$defs/SettingValue"},
             "value": {"$ref": "#/$defs/SettingValue"},
             "title": {"type": "string", "description": "The name the Settings window shows, in the UI language."},
             "source": {"type": "string", "description": "app, or the id of the plugin whose setting it is."},
             "projectable": {"type": "boolean", "description": "Whether a Project can override it on the Project tab."}},
             "required": ["setting", "type", "scope", "default", "value"], "additionalProperties": false}}},
             "required": ["settings"], "additionalProperties": false})",
         settingsList);
    read(registry, "settings.get", "The current values of the settings named.",
         R"({"type": "object", "properties": {"settings": {"type": "array", "items": {"type": "string"}, "minItems": 1,
             "description": "Setting ids from settings.list; any other id answers not_found."}},
             "required": ["settings"], "additionalProperties": false})",
         R"({"type": "object", "properties": {"values": {"type": "object", "additionalProperties": {"$ref": "#/$defs/SettingValue"}}},
             "required": ["values"], "additionalProperties": false})",
         settingsGet);
    write(registry, "commands.run", "Runs an enabled command as its menu item, toolbar button or shortcut would.",
          R"({"type": "object", "properties": {"command": {"type": "string", "minLength": 1,
              "description": "A command id from commands.list."}}, "required": ["command"], "additionalProperties": false})",
          R"({"type": "object", "properties": {"command": {"type": "string"}, "ran": {"const": true}},
              "required": ["command", "ran"], "additionalProperties": false})",
          commandsRun);
    write(registry, "panels.open", "Opens a panel where the layout keeps it.", kPanelParams, kPanelResult,
          panelChange([](PanelHost &panels, std::string_view id) { return panels.setOpen(id, true); }));
    write(registry, "panels.close", "Closes a panel.", kPanelParams, kPanelResult,
          panelChange([](PanelHost &panels, std::string_view id) { return panels.setOpen(id, false); }));
    write(registry, "panels.focus", "Opens a panel if needed and gives it the keyboard focus.", kPanelParams, kPanelResult,
          panelChange([](PanelHost &panels, std::string_view id) { return panels.focus(id); }));
    write(registry, "settings.open", "Opens the Settings window at a setting, on the Yours or Project tab; it changes no setting.",
          R"({"type": "object", "properties": {
              "setting": {"type": "string", "pattern": "^[A-Za-z0-9_.-]{1,200}$",
                  "description": "A setting id from settings.list, such as appearance.theme or plugin.<plugin id>.<setting id>."},
              "scope": {"enum": ["yours", "project"], "description": "The tab; yours when omitted."}},
              "additionalProperties": false})",
          R"({"type": "object", "properties": {"opened": {"const": true}}, "required": ["opened"], "additionalProperties": false})",
          settingsOpen);
    write(registry, "settings.set", "Changes a setting; the value must have the setting's type.",
          R"({"type": "object", "properties": {"setting": {"type": "string",
              "description": "A setting id from settings.list; any other id answers not_found."},
              "value": {"$ref": "#/$defs/SettingValue"}},
              "required": ["setting", "value"], "additionalProperties": false})",
          R"({"type": "object", "properties": {"setting": {"type": "string"}, "value": {"$ref": "#/$defs/SettingValue"}},
              "required": ["setting", "value"], "additionalProperties": false})",
          settingsSet);
}

}
