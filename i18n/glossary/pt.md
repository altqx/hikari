# Portuguese (pt — pt-BR) glossary

Terms and conventions for `i18n/locales/pt/*.ftl` (Brazilian Portuguese,
`pt-BR`). Domain meanings follow `CONTEXT.md`.

> **Variant:** Always use standard Brazilian Portuguese (`pt-BR`) vocabulary
> and grammar: `salvar` (not `guardar`), `arquivo` (not `ficheiro`), `tela`
> (not `ecrã`), `excluir` (not `eliminar`), `pasta` (not `diretório`), `aba`
> (not `separador`), `baixar` (not `descarregar`), `redefinir` (not `repor`),
> `mouse` (not `rato`).

## Style and conventions

- **Register and tone:** Clear, natural Brazilian Portuguese desktop copy.
  Commands, menu items, and buttons use the infinitive (`Abrir`, `Salvar`,
  `Salvar como…`, `Excluir linhas`, `Coletar fontes…`). Descriptions, tooltips,
  and notices use direct, helpful sentences (`Não foi possível salvar o arquivo.`,
  `Deseja salvar as alterações?`). Use `você` naturally when addressing the user
  in prose.
- **Sentence case:** Capitalize only the first word and proper nouns, matching
  the English source.
- **Punctuation:** Use straight double quotes (`"{ $arg1 }"`) matching the
  source, and `…` where the source has `…`. Keep trailing colons only where the
  source has them.
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $count }`,
  etc.) verbatim. In `automation-gettext.ftl`, preserve `%1`, `%d`, `%s` and
  HTML tags verbatim.
- **Plurals (CLDR `pt` — watch `0`!):**
  In CLDR `pt` (`PluralRule::ZeroOneOther`), **both `0` and `1` match `[one]`**,
  while `2+` match `*[other]`. In natural Brazilian Portuguese, however, zero
  takes the plural (`0 linhas`, never `0 linha`) or a dedicated phrasing
  (`Nenhuma linha`).
  **Rule:** Whenever `$count` can be `0`, ALWAYS include an explicit `[0]`
  branch so zero never renders with the singular `[one]` form!

  Example:
  ```ftl
  grid-selected-lines =
      { $count ->
          [0] Nenhuma linha selecionada
          [one] { $count } linha selecionada
         *[other] { $count } linhas selecionadas
      }
  ```
  Or, when displaying the literal numeral `0`:
  ```ftl
  grid-lines-count =
      { $count ->
          [0] 0 linhas
          [one] { $count } linha
         *[other] { $count } linhas
      }
  ```
- **Accelerators:** Place `&` before a natural letter of the Portuguese label,
  preferring the first letter when unique (`&Arquivo`, `&Editar`, `&Salvar`).
  Use `&&` for a literal `&`.
- **Keep Latin/technical tokens intact:** `HikariSub`, `Aegisub`, `ASS`, `SRT`,
  `MKV`, `HSS`, `CPS`, `FPS`, `libass`, `VSFilter`, `VSFilterMod`, `FFMS2`,
  `FFmpeg`, `Lua`, `MoonScript`, `Hunspell`, `Harper`, `MeCab`,
  `DependencyControl`, `GitHub`, `GitLab`, `Forgejo`, `MCP`, `mkvmerge`, units
  (`ms`, `cs`, `px`, `fps`, `Hz`), key names (`Ctrl`, `Shift`, `Alt`), ASS tags
  (`\k`, `\pos`, `\fax`, `\fay`), and templater keywords (`template`, `code`,
  `syl`, `pre-line`, `noblank`, `loop`).
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Portuguese (pt-BR) | Notes |
|---|---|---|
| Line | linha | A subtitle line; "selected lines" linhas selecionadas |
| ASS event | evento ASS | Dialogue or Comment record in an ASS document |
| Line group | grupo de linhas | Nested expandable group; never árvore |
| Line wrap | quebra de linha | Grid column: Quebras |
| Line editor | editor de linha | |
| Document | documento | Subtitle content being edited |
| Document tab | aba do documento | |
| Tab | aba | Never separador |
| Untitled | Sem título | |
| Session | sessão | Restorable set of open documents |
| Project (folder opened with Open folder…) | projeto | "Close project" Fechar projeto |
| Project file | arquivo de projeto | `.hikari/project.toml` |
| Project tier / Yours | Projeto / Seu | Two tiers for shared settings and styles |
| Workspace | área de trabalho | Panel arrangement of a tab |
| Side bar | barra lateral | Left/right icon strip and panel column |
| Panel | painel | |
| Grid (subtitle grid) | grade de legendas (curto: grade) | "Grid filter" Filtro da grade |
| Editing target | alvo de edição | |
| Tool target | alvo da ferramenta | |
| Protected reference | referência protegida | Short form: referência |
| Style | estilo | Never tema |
| Style manager | gerenciador de estilos | |
| Style catalogue | catálogo de estilos | |
| Font | fonte | |
| Font catalogue | catálogo de fontes | |
| Collect fonts | coletar fontes | Command and window; Coletando fontes while running |
| Cloud style | estilo na nuvem | |
| Attachment | anexo | |
| Script properties | propriedades do script | Document-level ASS metadata |
| ASS override tag | tag ASS (curto: tag) | |
| Override block | bloco de tags | |
| Visual tool | ferramenta visual | |
| Visual tool names | Ponteiro de posição, Posicionamento de texto, Movimento de texto, Escala de texto, Rotação Z do texto, Rotação X / Y do texto, Recorte retangular, Recorte vetorial, Desenho vetorial, Deslocamento de posição, Hydra, Perspectiva | Consistent across rail, toolbar, and Hotkeys |
| Clip / vector clip | recorte / recorte vetorial | |
| Drawing / shape | desenho / forma | |
| Quad (Perspective) | quadrilátero | Outer / inner quad: quadrilátero externo / interno |
| Shear (`\fax`, `\fay`) | inclinação | |
| Ink bounds | limites de tinta | Tight pixel bounds drawn by the renderer |
| Render check | verificação de renderização | |
| Keyframe | quadro-chave | |
| Frame | quadro | |
| Frame rate (FPS) | taxa de quadros | |
| Characters per second (CPS) | caracteres por segundo (CPS) | |
| Timing (activity) | temporização | |
| Time shift | deslocamento de tempo | Window: Deslocar tempos |
| Timing postprocessor | pós-processador de temporização | |
| Lead-in / lead-out | antecipação / prolongamento | |
| Start time / end time / duration | tempo inicial / tempo final / duração | Short columns: Início / Fim / Duração |
| Tap to time / tapping | temporizar por toque / marcação por toque | "Tap latency" Latência do toque |
| Beep (calibration) | bipe | |
| Vocal onsets | inícios vocais | |
| Karaoke | karaokê | |
| Syllable | sílaba | |
| Karaoke block | bloco de karaokê | In `.hss` files |
| Karaoke line | linha de karaokê | `\k` line in `.ass` |
| Karaoke templater | gerador de modelos de karaokê | |
| Template / Template editor | modelo / editor de modelos | |
| Template line / code line | linha de modelo / linha de código | |
| Pre-line template | modelo pré-linha | |
| Modifier (template) | modificador | Keep keyword names in Latin |
| Node effect | efeito de nós | |
| Node effects mode | modo de efeitos de nós | |
| Effect block | bloco de efeito | In `.hss` files |
| Generated line | linha gerada | Read-only output of templates/nodes/effects |
| Rules level | nível de regras | `engine:` header in `.hss` |
| Bake | fixar | Convert generated lines into ordinary lines |
| Compile | compilar | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | Arquivo-fonte HikariSub | `.hss` |
| Block | bloco | Record in a HikariSub Source File |
| Mux / Mux recipe | mux / receita de mux | MKV muxing via `mkvmerge` |
| Chapter | capítulo | |
| Typesetting | typesetting | Widely used in Brazilian fansubbing |
| Kanji / Furigana / Romaji | kanji / furigana / romaji | |
| Kanji timer | temporizador de kanji | |
| Translation mode | modo de tradução | |
| Original text / Translated text | texto original / tradução | |
| Unconfirmed | não confirmada | Review flag on a line |
| Run (Translation mode) | trecho | "Place run 1" Inserir trecho 1 |
| Run (macro/script) | execução | Verb: executar; "Repeat last run" Repetir última execução |
| Automation | automação | |
| Automation macro / macro | macro de automação / macro | |
| Automation script | script de automação | |
| Autoload | carregamento automático | |
| Export filter | filtro de exportação | |
| Hikari API | Hikari API | |
| Plugin | plugin | `.hikariplugin` |
| Data-only plugin | plugin somente de dados | |
| Plugin marketplace | loja de plugins | |
| Install link | link de instalação | `hikarisub://plugin/install?id=<id>` |
| Pinned key | chave fixada | |
| Unverified | não verificado | Sideloaded plugin |
| Program (plugin manifest) | programa | |
| Problem | problema | Finding in the problems list |
| Operation | operação | Hikari API entry |
| AI tool | ferramenta de IA | |
| Skill | habilidade | Folder with `SKILL.md` |
| Attached Document | documento anexado | Document referenced with `@` in AI |
| MCP server | servidor MCP | |
| File / Folder | arquivo / pasta | Never ficheiro / diretório |
| User folder | pasta do usuário | |
| Settings / Options | configurações / opções | Window/menu: Configurações; choice list: Opções |
| Hotkey / shortcut | atalho (pl. atalhos) | |
| Audio | áudio | |
| Volume | volume | |
| Spectrum / waveform | espectro / forma de onda | |
| Video | vídeo | |
| Dummy video | vídeo fictício | |
| Subtitles | legendas | Singular: legenda |
| Actor | ator | |
| Effect (ASS field) | efeito | |
| Layer | camada | |
| Comment (line state) | comentário | |
| Dialogue | diálogo | |
| Margin | margem | |
| Alignment | alinhamento | |
| Primary / secondary / outline / shadow colour | cor primária / secundária / da borda / da sombra | |
| Colour | cor | |
| Border / outline | borda / contorno | |
| Scale / rotation | escala / rotação | |
| Resolution | resolução | |
| Resample (subtitles) | reamostrar resolução | |
| Aspect ratio | proporção | |
| Encoding | codificação | |
| Renderer | renderizador | |
| Render | renderização | Verb: renderizar |
| Spell check / spellchecker | verificação ortográfica / corretor ortográfico | |
| Grammar check | verificação gramatical | |
| Dictionary | dicionário | |
| Find / replace / replace all | localizar / substituir / substituir tudo | |
| Undo / redo | desfazer / refazer | |
| Cut / copy / paste / duplicate | recortar / copiar / colar / duplicar | |
| Commit (a line edit) | aplicar | |
| Autosave / Recovery | salvamento automático / recuperação | |
| Theme / accent colour | tema / cor de destaque | Light / Dark / High contrast: Claro / Escuro / Alto contraste |
| Notice / toast | aviso | |
| Log | registro | |
| Crash report / freeze report | relatório de falha / relatório de travamento | |
| Update / Pre-release | atualização / pré-lançamento | |
| Release notes / What's new | notas de lançamento / novidades | |
| Home (page) | início | |
| Recent files | arquivos recentes | |
| Layout | layout | Built-in layouts: Edição, Temporização, Tradução, Typesetting, Karaokê |
| Dock / undock / float | encaixar / desencaixar / flutuar | |
| Dismiss / Discard / Revert | fechar / descartar / reverter | |
| Reset / restore | redefinir / restaurar | |
| Default | padrão | |
| Preset | predefinição | |
| Cache | cache | |
| Dialog | caixa de diálogo | |
| Screen / Fullscreen | tela / tela cheia | Never ecrã |
| Delete | excluir | Never eliminar |
| Legacy (HikariSub legacy) | legado (ou versão anterior) | "Import legacy settings" Importar configurações da versão anterior |
| Getting started | primeiros passos | |
| Inspector bar | barra do inspetor | |
| Active line | linha ativa | |
| Bookmark | marcador | |
| Snap | encaixar | "Snap to keyframes" Encaixar nos quadros-chave |
| Zoom | zoom | |
| Regular expression | expressão regular | |
| Repository | repositório | Git working tree |
| Host / Host instance | serviço de hospedagem / instância | GitHub, GitLab, Forgejo |
| Account (Host account) | conta | |
| HikariSub account | conta HikariSub | |
| Pull request | pull request | On GitLab: merge request (standard pt-BR developer usage) |
| Check (Source control) | verificação | |

## Hotkeys

- Hotkey command names match their menu item without `&`: `Find and replace` →
  `Localizar e substituir`, `Collect fonts…` → `Coletar fontes…`.
- Alternate bindings ending in `" alt"` append ` (alternativo)`: `Commit alt` →
  `Aplicar (alternativo)`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` → `Ocultar coluna ator`.
- Hotkey scopes: `Global` Global, `Subtitles` Grade de legendas, `Editor` Editor, `Video` Vídeo, `Audio` Áudio.
