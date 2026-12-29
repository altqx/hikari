# Localisation

Interface text lives in Fluent catalogues (`.ftl`), which the app carries inside its binary ([ADR 0040](adr/0040-the-app-is-rust-on-gpui.md)). They were converted once from the earlier catalogues; there is no synchronisation with legacy's PO files.

## Catalogues

- **Layout.** `i18n/locales/<locale>/<surface>.ftl` holds one surface's messages for one locale, and `en` is the source. Every message id starts with its file's name, such as `grid-filtering` in `grid.ftl`; only `automation-gettext.ftl` uses `gettext-`.
- **Contexts.** `i18n/contexts.tsv` names each surface. A string belongs to the surface it appears on, not to the crate that draws it. A new surface adds a row and a file.
- **Adding or changing a string.** Edit the message in `en` and translate it in every other locale in the same PR. `i18n/glossary/` has the terms for each language. Keep placeholders (`{ $name }`) the same in every locale, and use Fluent's plural selectors for counts.
- **Fallback.** A message a locale lacks shows the English text.
- **Checks.** `cargo nextest run -p hikari-i18n` checks the syntax, the contexts, the placeholders and the [text style](ux/text-style.md); `tools/rust/check-fluent-ids.py` finds ids the code uses that `en` lacks; `tools/rust/check-ui-strings.py` finds interface text written in the code.
- **Exceptions.** `i18n/text-style-allow.tsv` and `i18n/ui-strings-allow.tsv` list them, each with its reason.

## Lua compatibility

Keep the public `aegisub.gettext` entry point and its existing argument conversion/error behavior, UTF-8 string results and untranslated-source fallback. The [current implementation](https://github.com/altqx/hikari/blob/20d647c4c769ab7f5d383cf3c1c33f03876a94e9/HikariSub/Automation.cpp#L83-L88) passes one source string to wx translation lookup; registration is [unchanged at the script boundary](https://github.com/altqx/hikari/blob/20d647c4c769ab7f5d383cf3c1c33f03876a94e9/HikariSub/Automation.cpp#L590-L600).

The `automation-gettext.ftl` catalogues (the context `HikariSub.Automation.Gettext`) hold these entries, keyed by the original literals reachable through that legacy lookup. Keep this namespace independent of the interface contexts. Do not expose previously context-only messages through an invented context-free match, invent a plural argument, or interpret placeholders in the lookup. A script may pass the returned `%s`/`%d` text to its own formatter; changing it to a Fluent placeholder would break the script. No Rust code names these keys, so do not delete one as unused.

## Document data

UI language and layout direction must not alter ASS/SRT serialization, decimal separators in document data, time/frame calculations, subtitle text or its bidi behavior. Test RTL/pseudolocalized UI layouts separately from mixed-direction subtitle content. Mirroring video coordinates or a time axis is a separate UX choice, not a consequence of installing a translation.

## Runtime policy (O5)

`hikari_i18n::I18n` (`src/i18n/src/runtime.rs`) resolves the interface language; the application drives it from `program.language` (legacy PROGRAM_LANGUAGE).

* **Selection and fallback.** `""`, `"en"` and the legacy values `"0"`/`"1"` (rewritten to `""` at start, as legacy does) are English. Otherwise the tag's own catalogue, else one of the same language (`ko` and `ko_KP` use `ko-KR`, `pl_PL` uses `pl`, `th` uses `th-TH`, `ta_IN` uses `ta`, and `zh` tags use `zh-Hant` or `zh-Hans` by script or region). A tag with no catalog of its language leaves English and logs "Cannot find translation, language change failed" on every platform (legacy showed a message box on Windows only). The stored tag is never rewritten by the fallback.
* **First start.** With no settings file yet and a Polish first system interface language, `program.language` and `editor.dictionaryLanguage` become `pl`.
* **Persistence and switching.** The language follows the setting whenever it is written, without a restart ([O5-language-label](compatibility-decisions.md)). Messages already shown (the log, a finished operation's result) keep their language, as strings a script already received do.
* **Layout direction.** The catalogue's `main-window-layout-direction` message sets the application's direction. The panel arrangement and the subtitle content are not mirrored.
* **Pseudolocales.** `HIKARI_PSEUDOLOCALE=accents` or `rtl` shows every message accented and about a third longer inside brackets, or the same as right-to-left text with a right-to-left layout. Placeholders, accelerators, markup and file patterns are kept.
* **Locale and document data.** The language never changes the process locale; number parsing and formatting, collation and the Document's bytes, times and text are the same before and after a switch.
* **Lua.** `aegisub.gettext` asks the application on every call, at the top level as in a run. The application converts the bytes as wx did (`wxConvUTF8`: bytes that are not strict UTF-8 become the empty string, which is never translated), looks the text up in `HikariSub.Automation.Gettext` only, and returns the source when there is no translation; a source with a NUL never matches. The helper keeps `check_string`'s argument handling and `lua_pushstring`'s result, which ends at the first NUL. Lookups after a switch read the new catalog. Script names, macro names and descriptions registered at load keep the language they were registered in until the script is reloaded (Automation manager: Reload); no script is rerun implicitly.
* **Program font.** `program.font` at `program.fontSize` points (Noto Sans and 10 when unset or 0) is the application's font from the start and follows a change at once.
