# Write your first plugin

This guide makes a small plugin in four steps: a command, then a panel, then an edit to the subtitles, then AI tools. Then it shows how to run it from its folder while you work, and explains the manifest, permissions and tiers, and how to sign and publish a plugin.

[Plugins](plugins.md) is the full contract, and the [Hikari API reference](api-reference.md) lists every operation and event. The finished plugin is [`plugin-sdk/examples/first-plugin`](../plugin-sdk/examples/first-plugin/), and CI runs its tests.

## Before you start

- **Software.** You need HikariSub, a text editor, a zip tool and [Rust](https://rustup.rs/) with its WebAssembly target:

  ```sh
  rustup target add wasm32-wasip2
  ```

- **A plugin is a WebAssembly component** and a manifest, `hikari-plugin.json`. The guest SDK, `hikari-plugin-api`, is for Rust. Another language works too when it can build a component for [the plugin interface](../src/plugin-protocol/wit/hikari-plugin.wit).
- **Older plugins.** HikariSub no longer runs plugins written in Lua, or plugins whose `main` is a program. Lua macros and the Lua code of [node-effects nodes](plugins.md#nodes) still run.
- **Packages.** To install a plugin, you zip its manifest and its component into a `.hikariplugin` file.

## Step 1: a command

Make a library with `cargo new --lib first-plugin`, and give it this `Cargo.toml`:

```toml
[package]
name = "first-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
hikari-plugin-api = { git = "https://github.com/altqx/hikari" }
```

Make a folder `package` in it for the files HikariSub loads, and add the manifest there, `package/hikari-plugin.json`:

```json
{
  "id": "com.example.first-plugin",
  "name": "First plugin",
  "version": "0.1.0",
  "api": 1,
  "wasm": "plugin.wasm",
  "authors": ["Your name"],
  "license": "MIT",
  "contributes": {
    "commands": [{"id": "count", "title": "Count lines"}]
  }
}
```

- **`id`** is reverse-DNS and lowercase. It names the plugin's folders, so don't change it later.
- **`api`** is the lowest Hikari API version the plugin needs. A HikariSub with an older API refuses the plugin, and the message names both numbers.
- **`hikari`** (optional) names the oldest stable HikariSub release the plugin needs, as `>=MAJOR.MINOR.PATCH` (for example `>=0.1.0`, never a pre-release tag), when the plugin uses operations added after `0.1.0` while `api` stays `1`. Check the "First in" column of [the API reference](api-reference.md) to find which stable release introduced an operation.
- **`wasm`** is the component's file in the plugin's folder.
- **`contributes.commands`** declares each command that the plugin adds.
- **`$schema`** (optional) lets an editor check the file. Point it at your copy of [the published schema](schemas/hikari-plugin.schema.json).

Then write `src/lib.rs`:

```rust
use hikari_plugin_api::{
    ApiError, HikariPlugin, InitContext, Value, call, export_plugin, json, notify_info,
};

struct FirstPlugin;

impl HikariPlugin for FirstPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["count".to_owned()])
    }

    fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
        match id {
            "count" => count(),
            _ => Err(format!("unknown command {id}")),
        }
    }
}

fn count() -> Result<Value, String> {
    let file = call("documents.get", json!({})).map_err(text)?;
    let lines = &file["lineCount"];
    let title = file["title"].as_str().unwrap_or_default();
    notify_info(true, &format!("{title} has {lines} lines."));
    Ok(Value::Null)
}

fn text(error: ApiError) -> String {
    error.message
}

export_plugin!(FirstPlugin);
```

- **`init`** runs once when the plugin starts. It returns the ids of the commands the plugin answers.
- **`run_command`** answers a command from the manifest. An `Err` shows as a toast.
- **`call`** calls a Hikari API operation, here [`documents.get`](api-reference.md#documentsget). An error has a `code`, a `message` and sometimes `data_json`.
- **`notify_info`** writes a Log panel entry under the plugin's name, and shows a toast too when its first argument is `true`.

To try it:

1. Build the component and put it beside the manifest. The package folder stays apart from the code, because HikariSub checks every file in it:

   ```sh
   cargo build --target wasm32-wasip2 --release
   cp target/wasm32-wasip2/release/first_plugin.wasm package/plugin.wasm
   ```

2. Zip the contents of `package`, not the folder itself. On Linux or macOS:

   ```sh
   cd package && zip -r ../first-plugin.hikariplugin .
   ```

   On Windows, in a terminal in that folder:

   ```powershell
   tar --format zip -cf ..\first-plugin.hikariplugin *
   ```

3. In HikariSub, choose Automation › Plugins…, then Install from file…, and choose the package.
4. Open a subtitle file, then choose Automation › First plugin › Count lines.

After a change, raise `version` and choose Update from file… in the plugin's details. If the plugin fails to start, its details show the error.

## Step 2: a panel

A panel is drawn from a tree of widgets that the plugin renders. Declare it in the manifest's `contributes`:

```json
    "panels": [{"id": "summary", "title": "Summary", "area": "right"}]
```

Then draw it:

```rust
const PANEL: &str = "summary";

fn draw() -> Result<(), String> {
    let file = call("documents.get", json!({})).map_err(text)?;
    let tree = json!({ "kind": "column", "children": [
        { "kind": "label", "style": "heading", "text": format!("{} lines", file["lineCount"]) },
    ]});
    call("panels.render", json!({ "panel": PANEL, "tree": tree })).map_err(text)?;
    Ok(())
}
```

Draw it again whenever the subtitles change. Ask for the events in `init`, and answer them in `on_event`, beside `run_command`. Add `events` to the names from `hikari_plugin_api`:

```rust
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        events::subscribe("panel.event")?;
        events::subscribe("document.changed")?;
        Ok(vec!["count".to_owned()])
    }

    fn on_event(_name: &str, _data: Value) -> Result<(), String> {
        draw()
    }
```

- **`panel.event`** brings what happens in the plugin's panels. The first one, `show`, comes when the user opens the panel.
- **[`document.changed`](api-reference.md#documentchanged)** is a Hikari API event. It comes after every edit, undo and redo.
- **`panels.render`** is a [plugin service](api.md#plugin-services): `call` reaches it by name, as it does an operation.

A plugin panel stays closed until the user opens it from View › Panels. Then it docks in the manifest's `area` and behaves like HikariSub's own panels. [Widgets](plugins.md#widgets) lists every kind of widget.

## Step 3: an edit

The last step adds a command and a button that join the line breaks (`\N`) in the selected lines. Add the command to the manifest's `commands`, and its id to the list that `init` returns:

```json
      {"id": "unbreak", "title": "Join line breaks in the selected lines"}
```

Read the selected lines, and apply the change with [`document.apply`](api-reference.md#documentapply):

```rust
fn unbreak() -> Result<Value, String> {
    let selection = call("selection.get", json!({})).map_err(text)?;
    let selected = selection["selected"].as_array().cloned();
    let mut edits = Vec::new();
    let mut revision = Value::Null;
    for ids in selected.unwrap_or_default().chunks(5000) {
        let found = call("lines.get", json!({ "ids": ids, "fields": ["text"] })).map_err(text)?;
        for line in found["lines"].as_array().into_iter().flatten() {
            let broken = line["text"].as_str().unwrap_or_default();
            if broken.contains("\\N") {
                let fields = json!({ "text": broken.replace("\\N", " ") });
                edits.push(json!({ "op": "set_line", "line": line["id"], "fields": fields }));
            }
        }
        if revision.is_null() {
            revision = found["revision"].clone();
        }
    }
    if edits.is_empty() {
        notify_info(true, "The selected lines have no line breaks.");
        return Ok(json!({ "joined": 0 }));
    }
    let joined = edits.len();
    let change = json!({ "name": "Join line breaks", "revision": revision, "edits": edits });
    call("document.apply", change).map_err(text)?;
    Ok(json!({ "joined": joined }))
}
```

- **One undo step.** HikariSub applies the edits as one undo step, named "First plugin: Join line breaks".
- **Line ids.** Lines are named by their `id`, which survives edits and moves. A row number doesn't.
- **A page at a time.** `lines.get` takes at most 5000 ids, so a longer selection is read in parts.
- **A stale revision.** If the user changes the subtitles after the plugin read them, nothing is applied, and the error is `stale_revision`.

Give the command its line in `run_command`:

```rust
            "unbreak" => unbreak(),
```

Then add the button to the panel's `children`, and answer its click:

```rust
        { "kind": "button", "id": "unbreak", "text": "Join line breaks", "style": "primary" },
```

```rust
    fn on_event(name: &str, data: Value) -> Result<(), String> {
        if name == "panel.event" && data["kind"] == "click" && data["widget"] == "unbreak" {
            unbreak()?;
        }
        draw()
    }
```

Every widget that sends events needs an `id`. Each event says which panel and widget sent it, in `panel` and `widget`.

## Step 4: AI tools

The AI agent can run your commands as tools. Give each command it may run an entry in `contributes.aiTools`:

```json
    "aiTools": [
      {
        "command": "count",
        "description": "Counts the lines of the open subtitle file.",
        "parameters": {"type": "object", "properties": {}, "additionalProperties": false},
        "result": {
          "type": "object",
          "properties": {"lineCount": {"type": "integer"}},
          "required": ["lineCount"]
        },
        "mark": "read"
      },
      {
        "command": "unbreak",
        "description": "Joins the line breaks in the selected lines.",
        "parameters": {"type": "object", "properties": {}, "additionalProperties": false},
        "mark": "write"
      }
    ]
```

- **`command`** names a command from `contributes.commands`. The AI sees the plugin's name, then `description`.
- **`parameters`** is a JSON Schema for what the AI passes. Its root is an object with `additionalProperties: false`, and `run_command` gets it as `args`.
- **`result`**, when given, is a JSON Schema for what the command returns. HikariSub checks the answer against it before the AI sees it.
- **`mark`** is `read` for a tool that only reads, and `write` for one that changes something.

What `run_command` returns is the tool's answer. `context` says who ran the command: its `via` is `ai` when the AI did, so the count skips its toast then. Pass `&context` on to `count`:

```rust
fn count(context: &Value) -> Result<Value, String> {
    let file = call("documents.get", json!({})).map_err(text)?;
    let lines = &file["lineCount"];
    if context["via"] != "ai" {
        let title = file["title"].as_str().unwrap_or_default();
        notify_info(true, &format!("{title} has {lines} lines."));
    }
    Ok(json!({ "lineCount": lines }))
}
```

- **Asking.** Until the user turns on **Trust tool marks from First plugin** in the plugin's details, every tool counts as a change: it asks or runs by the thread's mode. After that, a `read` tool runs without asking.
- **A read is held to it.** While a `read` tool runs, the plugin's edits, network requests, file writes and setting changes are refused with the reason `read_tool`.
- **Your grants.** The tool runs as your plugin, with its permissions, never with more.

See [AI tools and MCP servers](plugins.md#ai-tools-and-mcp-servers).

## Work on it in place

Packing a zip after every change is slow. Instead, build and copy the component as in step 1, and load `package` as a dev plugin:

1. In the plugin manager's ⋯ menu, choose **Install dev plugin…** and pick the `package` folder.
2. Answer the install question. The plugin runs from the folder, with a **Dev** badge.
3. Change the code, then build and copy the component again. HikariSub reloads the plugin within a second. If the new files break a rule, it keeps the last good ones running and shows why in the plugin's details and the Log panel. If they ask for more permissions, the change waits until you choose **Review…**.

A dev plugin has its own data, settings and folders, so it never touches an installed copy of the same plugin. While it's loaded, it stands in for that copy. **Unload…** in its details returns to the installed copy and leaves your folder alone. See [Developer tools](plugins.md#developer-tools).

## Test it

`hikarisub --test-plugin` runs your plugin against a subtitle file with no window, and says which steps failed. Put a test subtitle file and a `tests.jsonl` beside `package`, one step per line:

```json
{"call": "documents.get", "params": {}, "expect": {"lineCount": 2}}
{"select": [1]}
{"run": "unbreak", "expect": {"joined": 1}}
{"expectDocument": "joined.ass"}
```

```sh
hikarisub --test-plugin package tests.jsonl --document episode.ass
```

- **The run.** It loads your folder as a dev plugin in a throwaway user folder, so your own settings and plugins are never touched. It gives the plugin every permission the manifest asks for, without asking, and lists them first.
- **What a command returns** is checked with `expect`. That's also what an AI tool answers.
- **The result.** It prints a line for each failed step, with its line in `tests.jsonl`, and exits with 0 when all passed, 1 when one failed, and 2 when the tests couldn't run. `--json` prints a report for other tools instead.
- **Prompts.** A command that asks the user gets its answer from the `answer` step before it.
- **A stuck step.** Each step has 10 seconds, or `--timeout <ms>`.

[The test harness](plugins.md#developer-tools) lists every step.

**In your CI.** The harness needs no display, so it runs on any Linux or Windows runner with HikariSub installed. On Linux, run the command as above, from the AppImage or the installed package. On Windows, install it silently for the current user with `/S /CURRENTUSER`. `hikarisub.exe` is a windowed program, so pipe its output to let PowerShell wait for it and keep what it prints:

```powershell
& "$env:LOCALAPPDATA\Programs\HikariSub\hikarisub.exe" --test-plugin package tests.jsonl --document episode.ass | Write-Output
exit $LASTEXITCODE
```

## The manifest

[The manifest](plugins.md#the-manifest) lists every field. Besides the fields above:

- **`description`, `homepage`.** Shown in the plugin manager.
- **`contributes.settings`.** Settings that the user changes in Settings › Plugins and that the plugin reads with `settings::get`.
- **`permissions`.** What the plugin asks for, each with a reason that the install question shows. See below.
- **`summary`, `icon`, `screenshots`.** What the marketplace shows. A `README.md` in the package is its page.
- **Translations.** `i18n/<locale>.json` files are read by `i18n::t`. A manifest text written as `%key%`, such as a command's `"title": "%count.title%"`, takes its text from them too, and `i18n/en.json` must hold every key. See [Translated manifest text](plugins.md#translated-manifest-text).
- **`contributes.nodes`.** Lua nodes for node effects. Each names its `file`, its `inputs` and `outputs`, and the node joins the Add node list under your plugin's name. Its code runs in the node sandbox, apart from your plugin's component, so it can't call HikariSub. See [Nodes](plugins.md#nodes) and the [Zigzag](examples/zigzag/) example.

## Permissions and tiers

A plugin gets only what its manifest asks for. The user sees each request in the install question, and again when an update asks for more.

- **The active document.** Every plugin can read and edit the subtitle file that's active. `documents.all` lets it see the other tabs too.
- **Files.** A plugin has its own data and cache folders, and the `project` place: the folder of the Project the user works in, once the user trusts it. It can open files that the user picks or drops on its panel, and folders that it names in `permissions.files`, after the user chooses them. It gets handles, never paths. See [Files](plugins.md#files).
- **Network.** HikariSub makes each request for the plugin, over HTTPS, and only to the hosts in `permissions.network`. See [Network](plugins.md#network).
- **Restricted, the default tier.** The component reaches no files, network or environment of the computer, only HikariSub's interface. Its process runs in the operating system's sandbox where one is available.
- **Full trust.** `"tier": "unrestricted"` lets the plugin draw [web view panels](plugins.md#web-view-panels), pages of its own. Its component is held to the same limits. The user must agree to it in the install question. Ask for it only when the restricted tier can't do the job.

A call that needs a permission the plugin doesn't have fails with the error `not_granted`. [The Hikari API](api.md#calls-callers-and-errors) lists every error code.

## Sign it

A signature tells users and HikariSub that a package comes from you, and lets updates prove they come from the same author.

1. Make a [minisign](https://jedisct1.github.io/minisign/) key once. Keep the secret key safe: you can't change keys without asking the marketplace.

   ```sh
   minisign -G -p you.pub -s ~/.minisign/you.key
   ```

2. Put the public key, the base64 line of `you.pub`, in the manifest as `publicKey`.
3. Sign each package. Ship the `.minisig` file beside the package, with the same name plus `.minisig`.

   ```sh
   minisign -S -s ~/.minisign/you.key -m first-plugin.hikariplugin
   ```

HikariSub checks a signed package against its `publicKey` at the first install, then pins that key. A later update signed by another key needs the user to trust the new key.

## Publish it

The marketplace lists plugins from [altqx/hikari-plugins](https://github.com/altqx/hikari-plugins). Its README is the full process.

1. **The id.** It starts with your GitHub handle, for example `alice.line-tools`.
2. **What a listing needs.** A `summary`, an SPDX `license` and a `README.md` at the package root.
3. **The listing.** Open a pull request there that adds `plugins/<id>.json`, with your public key. The first listing is reviewed by hand.
4. **Releases.** Publish a GitHub release with `<id>-<version>.hikariplugin` and its `.minisig`. The registry checks it, publishes it within half an hour, and uses the release notes as its changelog. Users who installed it from the marketplace get the update automatically.
5. **More permissions.** An update that asks for more permissions waits for review. The users who installed the plugin then confirm the new permissions.

## Next

- **[Plugins](plugins.md).** Dialogs, events, files, the network, web view panels and the plugin manager.
- **[Hikari API reference](api-reference.md).** Every operation, event and type, with its parameters and results. It is generated from HikariSub itself.
- **[The official plugins](../plugin-sdk/).** Six plugins built on the same SDK: tag completion and hover, a glossary check, EBU-STL files, Git line marks, keyframes and macro chains.
- **[Zigzag](examples/zigzag/).** A plugin without code of its own that adds one node-effects node.
