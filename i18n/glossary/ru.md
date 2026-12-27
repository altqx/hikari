# Russian (ru) glossary

Terms and conventions for `i18n/locales/ru/*.ftl`. Domain meanings follow
`CONTEXT.md`.

## Style and conventions

- **Register and tone:** Clear, standard Russian desktop UI prose. Address the
  user politely with lowercase `вы` (`вы`, `вам`, `ваш`) inside sentences;
  capitalize `Вы` only at the beginning of a sentence.
- **Commands, menus, and buttons:** Use the infinitive for menu items and
  standalone commands (`Открыть`, `Сохранить`, `Сохранить как…`, `Удалить
  строки`, `Собрать шрифты…`), or concise action nouns where idiomatic
  (`Отмена`, `Настройки`). Use the imperative only in direct prompts asking the
  user to take an action (`Повторите попытку.`, `Выберите папку.`).
- **Descriptions, tooltips, and settings:** Use the third-person singular or
  clear declarative sentences (`Открывает…`, `Сохраняет…`). Settings checkboxes
  use infinitives (`Показывать…`, `Открывать…`, `Автоматически сохранять…`).
- **Sentence case:** Capitalize only the first word and proper nouns, matching
  the English source. Never use English-style Title Case.
- **Punctuation:** Use guillemets `«»` for quotes (`«{ $arg1 }»`), the em-dash
  `—` surrounded by spaces for clauses/separators, and `…` where the English
  source uses `…`. Keep trailing colons only where the source has them.
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $count }`,
  etc.) verbatim. In `automation-gettext.ftl`, preserve `%1`, `%d`, `%s` and
  HTML tags verbatim.
- **Accelerators:** Place `&` before a Russian letter of the command word,
  preferring the first letter when unique (`&Файл`, `&Правка`, `&Сохранить`).
  Use `&&` for a literal `&`.
- **Plurals (CLDR `ru`):** Russian uses `PluralRule::OneFewManyOther` with four
  Fluent variants:
  - `[one]` — integers ending in 1 except 11 (`1, 21, 31, 101…`): `1 строка`, `21 строка`
  - `[few]` — integers ending in 2–4 except 12–14 (`2, 3, 4, 22, 23, 24…`): `2 строки`, `22 строки`
  - `[many]` — `0`, `5–20`, `25–30`, `111–114`…: `0 строк`, `5 строк`, `11 строк`
  - `*[other]` — required Fluent default fallback (also matched by fractional numbers like `1.5 строки`).

  Example:
  ```ftl
  grid-lines-count =
      { $count ->
          [one] { $count } строка
          [few] { $count } строки
          [many] { $count } строк
         *[other] { $count } строки
      }
  ```
- **Keep Latin/technical tokens intact:** `HikariSub`, `Aegisub`, `ASS`, `SRT`,
  `MKV`, `HSS`, `CPS`, `FPS`, `libass`, `VSFilter`, `VSFilterMod`, `FFMS2`,
  `FFmpeg`, `Lua`, `MoonScript`, `Hunspell`, `Harper`, `MeCab`,
  `DependencyControl`, `GitHub`, `GitLab`, `Forgejo`, `MCP`, `mkvmerge`, keys
  (`Ctrl`, `Shift`, `Alt`), ASS tags (`\k`, `\pos`, `\fax`, `\fay`), and
  templater keywords (`template`, `code`, `syl`, `pre-line`, `noblank`, `loop`).
  Units use standard Russian abbreviations where natural (`мс`, `с`, `мин`,
  `пикс.`, `кадр/с` or `FPS`, `%`).
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Russian | Notes |
|---|---|---|
| Line | строка (мн. строки / строк) | A subtitle line; never линия (линия is a drawn geometric line) |
| ASS event | событие ASS | Dialogue or Comment record in an ASS document |
| Line group | группа строк | Nested expandable group; never дерево |
| Line wrap | перенос строки | Grid column: Переносы |
| Line editor | редактор строки | |
| Document | документ | Subtitle content being edited |
| Document tab | вкладка документа | |
| Tab | вкладка | |
| Untitled | Безымянный | Or Без названия for documents |
| Session | сеанс | Restorable set of open documents |
| Project (folder opened with Open folder…) | проект | "Close project" Закрыть проект |
| Project file | файл проекта | `.hikari/project.toml` |
| Project tier / Yours | Проект / Личные | Two tiers for shared settings and styles |
| Workspace | рабочее пространство | Panel arrangement of a tab |
| Side bar | боковая панель | Left/right icon strip and panel column |
| Panel | панель | |
| Grid (subtitle grid) | таблица субтитров (кратко: таблица) | "Grid filter" Фильтр таблицы |
| Editing target | цель редактирования | |
| Tool target | цель инструмента | |
| Protected reference | защищённый эталон | Short form: эталон / сравнение |
| Style | стиль | Never тема |
| Style manager | менеджер стилей | |
| Style catalogue | каталог стилей | |
| Font | шрифт | |
| Font catalogue | каталог шрифтов | |
| Collect fonts | собрать шрифты | Command and window; Сбор шрифтов while running |
| Cloud style | облачный стиль | |
| Attachment | вложение | |
| Script properties | свойства скрипта | Document-level ASS metadata |
| ASS override tag | тег ASS (кратко: тег) | |
| Override block | блок тегов | |
| Visual tool | визуальный инструмент | |
| Visual tool names | Указатель позиции, Позиционирование текста, Перемещение текста, Масштабирование текста, Вращение текста по оси Z, Вращение текста по осям X / Y, Прямоугольная обрезка, Векторная обрезка, Векторный рисунок, Сдвиг позиций, Hydra, Перспектива | Consistent across rail, toolbar, and Hotkeys |
| Clip / vector clip | обрезка / векторная обрезка | |
| Drawing / shape | рисунок / фигура | |
| Quad (Perspective) | четырёхугольник | Outer / inner quad: внешний / внутренний четырёхугольник |
| Shear (`\fax`, `\fay`) | наклон (сдвиг) | |
| Ink bounds | границы отрисовки | Tight pixel bounds drawn by the renderer |
| Render check | проверка рендеринга | |
| Keyframe | ключевой кадр | |
| Frame | кадр | |
| Frame rate (FPS) | частота кадров | |
| Characters per second (CPS) | символов в секунду (CPS) | |
| Timing (activity) | тайминг | |
| Time shift | сдвиг времени | Window: Сдвиг времени |
| Timing postprocessor | постобработка тайминга | |
| Lead-in / lead-out | опережение / задержка | |
| Start time / end time / duration | время начала / время окончания / длительность | Short columns: Начало / Конец / Длит. |
| Tap to time / tapping | тайминг нажатиями / отбивка | "Tap latency" Задержка нажатия |
| Beep (calibration) | звуковой сигнал | |
| Vocal onsets | начало вокала | |
| Karaoke | караоке | |
| Syllable | слог | |
| Karaoke block | блок караоке | In `.hss` files |
| Karaoke line | строка караоке | `\k` line in `.ass` |
| Karaoke templater | шаблонизатор караоке | |
| Template / Template editor | шаблон / редактор шаблонов | |
| Template line / code line | строка шаблона / строка кода | |
| Pre-line template | шаблон до строки | |
| Modifier (template) | модификатор | Keep keyword names in Latin |
| Node effect | нодовый эффект | |
| Node effects mode | режим нодовых эффектов | |
| Effect block | блок эффекта | In `.hss` files |
| Generated line | сгенерированная строка | Read-only output of templates/nodes/effects |
| Rules level | уровень правил | `engine:` header in `.hss` |
| Bake | запечь | Convert generated lines into ordinary lines |
| Compile | скомпилировать | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | исходный файл HikariSub | `.hss` |
| Block | блок | Record in a HikariSub Source File |
| Mux / Mux recipe | муксинг / рецепт муксинга | MKV muxing via `mkvmerge` (verb: собрать MKV / муксировать) |
| Chapter | глава | |
| Typesetting | тайпсеттинг | Standard Russian fansub term |
| Kanji / Furigana / Romaji | кандзи / фуригана / ромадзи | |
| Kanji timer | таймер кандзи | |
| Translation mode | режим перевода | |
| Original text / Translated text | оригинал / перевод | |
| Unconfirmed | не подтверждено | Review flag on a line |
| Run (Translation mode) | фрагмент | "Place run 1" Вставить фрагмент 1 |
| Run (macro/script) | запуск | "Repeat last run" Повторить последний запуск |
| Automation | автоматизация | |
| Automation macro / macro | макрос автоматизации / макрос | |
| Automation script | скрипт автоматизации | |
| Autoload | автозагрузка | |
| Export filter | фильтр экспорта | |
| Hikari API | Hikari API | |
| Plugin | плагин | `.hikariplugin` |
| Data-only plugin | плагин данных | |
| Plugin marketplace | каталог плагинов | |
| Install link | ссылка установки | `hikarisub://plugin/install?id=<id>` |
| Pinned key | закреплённый ключ | |
| Unverified | непроверенный | Sideloaded plugin |
| Program (plugin manifest) | программа | |
| Problem | проблема | Finding in the problems list |
| Operation | операция | Hikari API entry |
| AI tool | ИИ-инструмент | |
| Skill | навык | Folder with `SKILL.md` |
| Attached Document | прикреплённый документ | Document referenced with `@` in AI |
| MCP server | MCP-сервер | |
| File / Folder | файл / папка | |
| User folder | папка пользователя | |
| Settings / Options | настройки / параметры | Window/menu: Настройки; choice list: Параметры |
| Hotkey / shortcut | горячая клавиша (мн. горячие клавиши) | |
| Audio | аудио | |
| Volume | громкость | |
| Spectrum / waveform | спектр / осциллограмма | |
| Video | видео | |
| Dummy video | фиктивное видео | |
| Subtitles | субтитры | |
| Actor | персонаж | Or актёр; prefer персонаж / говорящий consistently: use `Персонаж` |
| Effect (ASS field) | эффект | |
| Layer | слой | |
| Comment (line state) | комментарий | |
| Dialogue | диалог | |
| Margin | отступ | |
| Alignment | выравнивание | |
| Primary / secondary / outline / shadow colour | основной / вторичный / цвет контура / цвет тени | |
| Colour | цвет | |
| Border / outline | рамка / контур | |
| Scale / rotation | масштаб / поворот | |
| Resolution | разрешение | |
| Resample (subtitles) | пересчитать разрешение | |
| Aspect ratio | соотношение сторон | |
| Encoding | кодировка | |
| Renderer | рендерер | |
| Render | рендеринг | |
| Spell check / spellchecker | проверка орфографии / корректор | |
| Grammar check | проверка грамматики | |
| Dictionary | словарь | |
| Find / replace / replace all | найти / заменить / заменить всё | |
| Undo / redo | отменить / повторить | |
| Cut / copy / paste / duplicate | вырезать / копировать / вставить / дублировать | |
| Commit (a line edit) | применить | |
| Autosave / Recovery | автосохранение / восстановление | |
| Theme / accent colour | тема / акцентный цвет | Light / Dark / High contrast: Светлая / Тёмная / Высокая контрастность |
| Notice / toast | уведомление | |
| Log | журнал | |
| Crash report / freeze report | отчёт о сбое / отчёт о зависании | |
| Update / Pre-release | обновление / предварительная версия | |
| Release notes / What's new | примечания к выпуску / что нового | |
| Home (page) | главная | |
| Recent files | недавние файлы | |
| Layout | раскладка | Built-in layouts: Редактирование, Тайминг, Перевод, Тайпсеттинг, Караоке |
| Dock / undock / float | закрепить / открепить / плавающее окно | |
| Dismiss / Discard / Revert | закрыть / отбросить / вернуть | |
| Reset / restore | сбросить / восстановить | |
| Default | по умолчанию | |
| Preset | пресет | |
| Cache | кэш | |
| Dialog | диалог | |
| Legacy (HikariSub legacy) | прежняя версия | "Import legacy settings" Импорт настроек прежней версии |
| Getting started | начало работы | |
| Inspector bar | панель инспектора | |
| Active line | активная строка | |
| Bookmark | закладка | |
| Snap | привязка | |
| Zoom | масштаб | |
| Regular expression | регулярное выражение | |
| Repository | репозиторий | Git working tree |
| Host / Host instance | хостинг / сервер хостинга | GitHub, GitLab, Forgejo |
| Account (Host account) | учётная запись | |
| HikariSub account | учётная запись HikariSub | |
| Pull request | запрос на слияние | On GitHub/Forgejo: пул-реквест or запрос на включение; use `запрос на слияние` consistently (natural for GitLab and GitHub alike) |
| Check (Source control) | проверка | |

## Hotkeys

- Hotkey command names match their menu item without `&`: `Find and replace` →
  `Найти и заменить`, `Collect fonts…` → `Собрать шрифты…`.
- Alternate bindings ending in `" alt"` append ` (доп.)`: `Commit alt` →
  `Применить (доп.)`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` → `Скрыть столбец «Персонаж»`.
- Hotkey scopes: `Global` Глобальные, `Subtitles` Таблица субтитров, `Editor` Редактор, `Video` Видео, `Audio` Аудио.
