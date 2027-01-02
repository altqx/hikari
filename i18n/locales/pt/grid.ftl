grid-grid = Grade

grid-editing = Edição: { $arg1 }

grid-no-document-open = Nenhum documento aberto

grid-bake-animations = Fixar animações

grid-show-subtitles-preview = Mostrar pré-visualização das legendas

grid-filtering = Filtragem

grid-filter-after-loading-subtitles = Filtrar após carregar legendas

grid-reverse-filtering = Inverter filtragem

grid-do-not-reset-previous-filtering = Não redefinir a filtragem anterior

grid-hide-lines-with-styles = Ocultar linhas com estilos

grid-start-time = Tempo inicial

grid-style = Estilo

grid-filter-hides-selected-lines = O filtro oculta linhas selecionadas

grid-hide-comments = Ocultar comentários

grid-show-unconfirmed = Mostrar não confirmadas

grid-show-untranslated = Mostrar não traduzidas

grid-filter = Filtrar

grid-turn-off-filtering = Desativar filtragem

grid-ignore-filtering-in-some-actions = Ignorar filtragem em algumas ações

grid-hide-empty-columns = Ocultar colunas vazias

grid-reset-column-widths = Redefinir larguras das colunas

grid-copy-columns = Copiar colunas

grid-paste-columns = Colar colunas

grid-select-a-line-first = Selecione uma ou mais linhas primeiro

grid-the-clipboard-has-no-text = A área de transferência não tem texto para colar

grid-delete-text = Excluir texto

grid-before = Antes

grid-after = Depois

grid-before-at-video-time = Antes, no tempo do vídeo

grid-after-at-video-time = Depois, no tempo do vídeo

grid-before-at-video-frame-time = Antes, no tempo do quadro do vídeo

grid-after-at-video-frame-time = Depois, no tempo do quadro do vídeo

grid-duplicate-line-s =
    { $count ->
        [0] Duplicar 0 linhas
        [one] Duplicar linha
       *[other] Duplicar { $count } linhas
    }

grid-paste-special = Colar especial

grid-paste-translation-from-a-file = Colar tradução de um arquivo…

grid-join = Unir

grid-keep-first = Manter primeira

grid-keep-last = Manter última

grid-split = Dividir

grid-at-video-time = No tempo do vídeo

grid-into-frames = Em quadros

grid-into-characters = Em caracteres

grid-into-words = Em palavras

grid-by-wraps = Por quebras de linha

grid-typesetting = Typesetting

grid-interpolate-across-lines = Interpolar entre linhas…

grid-select-at-least-three-lines = Selecione pelo menos três linhas: a primeira, a última e as linhas entre elas.

grid-fills-the-lines-between-the = Interpola valores de tags nas linhas entre a primeira e a última linha selecionadas

grid-swap-lines = Trocar linhas

grid-make-times-continuous = Tornar tempos contínuos

grid-with-the-previous-line = Com a linha anterior

grid-with-the-next-line = Com a próxima linha

grid-convert-aegisub-folds-to-line = Converter dobras do Aegisub em grupos de linhas

grid-select-lines-visible-on-video = Selecionar linhas visíveis no vídeo

grid-translation-matching = Correspondência de tradução

grid-delete-line-s =
    { $count ->
        [0] Excluir 0 linhas
        [one] Excluir linha
       *[other] Excluir { $count } linhas
    }

grid-no-lines-match-the-filter = Nenhuma linha corresponde ao filtro

# %1 is the translated lines; %n all the lines that aren't comments.
grid-of-line-s-translated =
    { $count ->
        [0] { $arg1 } de 0 linhas traduzidas
        [one] { $arg1 } de { $count } linha traduzida
       *[other] { $arg1 } de { $count } linhas traduzidas
    }

grid-line-group-description = Descrição do grupo de linhas

grid-rename = Renomear

grid-add-description = Adicionar descrição

grid-aegisub-folds = Dobras do Aegisub

grid-this-file-has-aegisub-folds =
    { $count ->
        [0] Este arquivo tem 0 dobras do Aegisub.
        [one] Este arquivo tem { $count } dobra do Aegisub.
       *[other] Este arquivo tem { $count } dobras do Aegisub.
    }

grid-convert-to-line-groups = Converter em grupos de linhas

grid-aegisub-folds-became-line-groups =
    { $count ->
        [0] 0 dobras do Aegisub viraram grupos de linhas.
        [one] { $count } dobra do Aegisub virou um grupo de linhas.
       *[other] { $count } dobras do Aegisub viraram grupos de linhas.
    }

grid-folds-were-skipped-they-overlap =
    { $count ->
        [0] 0 dobras foram ignoradas porque se sobrepõem a um grupo de linhas ou não têm par.
        [one] { $count } dobra foi ignorada porque se sobrepõe a um grupo de linhas ou não tem par.
       *[other] { $count } dobras foram ignoradas porque se sobrepõem a um grupo de linhas ou não têm par.
    }

grid-this-would-leave-lines-outside = Isso deixaria linhas fora do grupo de linhas

grid-nothing-was-changed = Nada foi alterado.

grid-this-would-break-the-line = Isso quebraria o grupo de linhas "{ $arg1 }".

grid-nothing-was-changed-remove-the = Nada foi alterado. Remover o grupo exclui sua linha de descrição. Remova-o e tente novamente, ou cancele.

grid-cancel = Cancelar

grid-line-group = Grupo de linhas

grid-columns = Colunas

grid-add-selected-line-s =
    { $count ->
        [0] Adicionar 0 linhas selecionadas
        [one] Adicionar linha selecionada
       *[other] Adicionar { $count } linhas selecionadas
    }

grid-copy-line-group = Copiar grupo de linhas

grid-select-the-group-s-lines = Selecionar as linhas do grupo

grid-change-description = Alterar descrição…

grid-ungroup = Desagrupar

grid-insert = Inserir

grid-make-line-group = Criar grupo de linhas

grid-cut = Recortar

grid-remove-group = Remover grupo

grid-subtitle-lines = Linhas de legenda

grid-line = Linha { $arg1 }

# disambiguation: A plugin's mark on a Grid row: the plugin's name, then what the mark means
grid-text-9c9b054a = { $arg1 }: { $arg2 }

grid-layer = Camada

grid-end-time = Tempo final

grid-actor = Ator

grid-speaker = Falante

grid-left-margin = Margem esquerda

grid-right-margin = Margem direita

grid-vertical-margin = Margem vertical

grid-effect = Efeito

# A Line's place in the work, a column of .hss files with the five values below
grid-status = Status

grid-status-draft = Rascunho

grid-status-translated = Traduzida

grid-status-edited = Editada

grid-status-checked = Revisada

grid-status-final = Final

# The menu with a line's speaker, status, forced and sound description marks, in .hss files
grid-line-details = Detalhes da linha

grid-set-style = Definir estilo

grid-set-style-ask = Definir estilo…

grid-show-notes = Mostrar notas

grid-speaker-ask = Falante…

grid-line-speaker = Quem fala nas linhas selecionadas

grid-new-speaker = Novo falante…

grid-uses-the-actor = Usa o ator

# A subtitle that is shown even with subtitles turned off
grid-forced = Forçada

# A line that describes a sound, for viewers who can't hear it
grid-sound-description = Descrição de som

grid-show-only = Mostrar apenas

grid-show-all-lines = Mostrar todas as linhas

# $values: the statuses that are shown, such as "Draft, Edited"
grid-shown-statuses = Status: { $values }

# $values: the speakers whose lines are shown
grid-shown-speakers = Falante: { $values }

# $filter: one of the two texts above
grid-stop-showing-only = Desativar "{ $filter }"

# The kanji line of a karaoke block, before its style's name
grid-karaoke-kanji = Kanji

grid-text-de40cea7 = Texto

grid-text-without-tags = Texto sem tags

grid-text-into-original = Texto para o original

grid-text-into-translation = Texto para a tradução

grid-start-tag-block = Bloco de tags inicial

grid-clip-clip-or-iclip = Recorte (\clip ou \iclip)

grid-only-these-tags = Apenas estas tags

grid-changed = alterada

grid-changed-saved = alterada, salva

grid-unconfirmed = não confirmada

grid-bookmarked = marcada

grid-qc-note-s =
    { $count ->
        [0] 0 notas de QC
        [one] { $count } nota de QC
       *[other] { $count } notas de QC
    }

grid-note-s =
    { $count ->
        [0] 0 notas
        [one] { $count } nota
       *[other] { $count } notas
    }

# Said for a line that belongs to an included file
grid-read-only = somente leitura

grid-marked-by = marcada por { $arg1 }

grid-uncommitted = não aplicada

grid-runs-not-placed = trechos não inseridos

grid-selected-hidden =
    { $count ->
        [0] 0 selecionadas, { $arg1 } ocultas
        [one] { $count } selecionada, { $arg1 } oculta
       *[other] { $count } selecionadas, { $arg1 } ocultas
    }

grid-selected =
    { $count ->
        [0] 0 selecionadas
        [one] { $count } selecionada
       *[other] { $count } selecionadas
    }

grid-original-text = Texto original

grid-l = C.

grid-start = Início

grid-end = Fim

grid-left = Esq.

grid-right = Dir.

grid-vert = Vert.

grid-cps = CPS

grid-wraps = Quebras

grid-translation = Tradução

grid-characters-per-second = Caracteres por segundo

grid-line-wraps = Quebras de linha

grid-fold-generated-lines = Recolher linhas geradas

# A switch in the Grid's header, on while the lines that templates, graphs and effects make are shown
grid-show-generated-lines = Mostrar linhas geradas

grid-generated-lines =
    { $count ->
        [0] 0 linhas geradas
        [one] { $count } linha gerada
       *[other] { $count } linhas geradas
    }

# In the Text cell of a generated line that has no words
grid-drawing = Desenho

grid-folded = recolhido

grid-unfolded = expandido

grid-paste-the-clipboard-into-these-a30b0dbe = Colar nestas colunas da linha selecionada

grid-paste-the-clipboard-into-these-bf955ccc = Colar nestas colunas das { $arg1 } linhas selecionadas

grid-columns-to-copy-from-the-e239d240 = Colunas para copiar da linha selecionada

grid-columns-to-copy-from-the-3dde3264 = Colunas para copiar das { $arg1 } linhas selecionadas

grid-tags = Tags

grid-paste-puts-each-tag-into = Colar coloca cada tag no bloco inicial e substitui qualquer tag existente do mesmo tipo.

grid-select-all = Selecionar tudo

grid-none = Nenhuma

grid-paste = Colar

grid-copy = Copiar

grid-at-tag-blocks = Nos blocos de tags

grid-every-n-frames-or-seconds = A cada N quadros ou segundos…

grid-split-every = Dividir a cada

grid-every = A cada

grid-piece-length = Duração da parte

grid-frames = Quadros

grid-seconds = Segundos

grid-unit = Unidade

grid-frames-need-a-video = Requer um vídeo aberto.

grid-no-line-is-longer-than-a-piece = Nenhuma linha selecionada é mais longa que um trecho.

grid-save-audio-of-selected-lines = Salvar áudio das linhas selecionadas…

grid-snap-to-the-scene = Encaixar na cena

grid-error-s =
    { $count ->
        [0] 0 erros
        [one] { $count } erro
       *[other] { $count } erros
    }

grid-warning-s =
    { $count ->
        [0] 0 avisos
        [one] { $count } aviso
       *[other] { $count } avisos
    }

grid-info =
    { $count ->
        [0] 0 informações
        [one] { $count } informação
       *[other] { $count } informações
    }

grid-hint-s =
    { $count ->
        [0] 0 dicas
        [one] { $count } dica
       *[other] { $count } dicas
    }

# disambiguation: A Grid row's problems: how many, then of each severity
grid-problem-s-cd0372f4 =
    { $count ->
        [0] 0 problemas: { $arg1 }
        [one] { $count } problema: { $arg1 }
       *[other] { $count } problemas: { $arg1 }
    }

grid-filter-the-grid = Filtrar a grade

grid-move-lines-up = Mover linhas para cima

grid-move-lines-down = Mover linhas para baixo

grid-delete-text-keep-tags = Excluir texto, manter tags

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-show = Tags na grade: Mostrar

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-replace = Tags na grade: Substituir por símbolo

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-hide = Tags na grade: Ocultar

grid-as-karaoke = Como karaokê

grid-by-karaoke-syllables = Por sílabas de karaokê

grid-keep-layout = Manter layout

grid-open-a-subtitle-file-to-start = Abra um arquivo de legendas para começar a editar.

grid-clear-or-adjust-the-active-filter = Limpe ou ajuste o filtro ativo para mostrar linhas.

# $name is a branch, a tag or a commit
grid-marks-since = Marcas: { $name }
grid-stop-marks-since = Marcar alterações desde o último commit em vez de { $name }

# At the end of a line in a .hss while its template, graph or effect runs
grid-making-lines = Gerando…

# At the end of a line in a .hss after the user stopped its template, graph or effect
grid-stopped-making-lines = Interrompido

# At the end of a line in a .hss: how many lines were made from it, and what made them, as in “52 · template syl”
grid-made-lines = { $count } · { $by }

# At the end of a line in a .hss when no lines could be made from it. $reason is a short sentence
grid-couldnt-make-lines = ! { $reason }

# Tooltip of a line's generated lines after their eye was closed
grid-hidden-in-the-preview = Ocultas na pré-visualização; ainda incluídas nas exportações

# In the menu of a generated line that was changed by hand
grid-undo-this-change = Desfazer esta alteração

# What made lines, after their number. $class is a template keyword such as “syl”
grid-made-by-template = modelo { $class }

grid-made-by-graph = grafo { $name }

grid-made-by-gradient = gradiente

grid-made-by-layers = camadas

grid-made-by-frames = quadros

grid-made-by-motion = movimento

grid-ask-ai-about-selection = Perguntar à IA sobre a seleção…
