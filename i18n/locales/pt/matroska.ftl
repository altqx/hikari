matroska-loading-subtitles-from = Carregando legendas de { $arg1 }

matroska-cancel = Cancelar

matroska-load-subtitles-from-an-mkv = Carregar legendas de um arquivo MKV/OGM

matroska-the-file-does-not-contain = Este arquivo não contém faixas de legenda.

matroska-choose-the-subtitle-track = Escolher a faixa de legenda

matroska-load-subtitles-from-mkv = Carregar legendas de MKV

matroska-save-the-changes-to-first = Salvar as alterações em "{ $arg1 }" primeiro?

matroska-the-subtitles-from-replace-this = As legendas de { $arg1 } substituirão o conteúdo desta aba.

matroska-save-and-load = Salvar e carregar

matroska-load-without-saving = Carregar sem salvar

matroska-time-elapsed = Tempo decorrido: { $arg1 }

matroska-indexing-error-occurred = Erro de indexação: { $arg1 }

matroska-the-media-helper-stopped = O auxiliar de mídia não está em execução. Se isso acontecer novamente, reinstale o HikariSub.

matroska-mux-queue-title = Fila de mux
matroska-mux-chapters-title = Capítulos
matroska-mux-window-title = Mux para MKV
matroska-mux-view-simple = Simples
matroska-mux-view-advanced = Avançado
matroska-mux-step-video = Vídeo
matroska-mux-step-subtitles = Legendas
matroska-mux-step-chapters = Capítulos
matroska-mux-step-output = Saída
matroska-mux-browse = Procurar…
matroska-mux-add-files = Adicionar arquivos…
matroska-mux-append-files = Anexar na sequência…
matroska-mux-appended = Depois { $file }
matroska-mux-export-recipe = Exportar receita…
matroska-mux-save-template = Salvar como modelo…
matroska-mux-add-to-queue = Adicionar à fila
matroska-mux-start = Fazer mux
matroska-mux-edit-in-place = Editar este arquivo no local…
matroska-mux-all = Fazer mux de todos
matroska-mux-changed = Fazer mux dos alterados
matroska-mux-clear-finished = Limpar concluídos
matroska-mux-queue-empty = Nenhuma tarefa de mux na fila ainda
matroska-mux-retry = Tentar novamente
matroska-mux-edit = Editar
matroska-mux-show-log = Mostrar registro
matroska-mux-chapters-empty = Este arquivo não tem capítulos
matroska-mux-add-chapter-here = Adicionar capítulo aqui
matroska-mux-edit-chapters = Editar capítulos…
matroska-mux-tab-output = Saída
matroska-mux-tab-attachments = Anexos
matroska-mux-tab-chapters = Capítulos
matroska-mux-chapters-hss = Capítulos do .hss
matroska-mux-chapters-video = Capítulos do vídeo
matroska-mux-chapters-none = Nenhum
matroska-mux-state-pending = Pendente
matroska-mux-state-running = Em execução
matroska-mux-state-done = Concluído
matroska-mux-state-done-with-warnings = Concluído com avisos
matroska-mux-state-failed = Falhou
matroska-mux-state-cancelled = Cancelado
matroska-mux-chapter-hidden = Oculto
matroska-mux-full = Mux completo
matroska-mux-none-value = (nenhum)
matroska-mux-field-name = Nome
matroska-mux-field-language = Idioma
matroska-mux-field-flags = Sinalizadores
matroska-mux-flag-default = Padrão
matroska-mux-flag-forced = Forçada
matroska-mux-flag-commentary = Comentário
matroska-mux-select-track = Selecione uma faixa para editar suas propriedades
matroska-mux-attachments-count = Anexos
matroska-mux-error-no-video = Sem vídeo
matroska-mux-error-choose-output = Escolha um arquivo de saída
matroska-mux-error-output-replaces-input = O arquivo de saída não pode sobrescrever um arquivo de entrada.

matroska-mux-fonts-all-found =
    { $count ->
        [0] 0 fontes, todas encontradas
        [one] { $count } fonte, todas encontradas
       *[other] { $count } fontes, todas encontradas
    }

matroska-mux-fonts-missing =
    { $count ->
        [0] 0 fontes ausentes
        [one] { $count } fonte ausente
       *[other] { $count } fontes ausentes
    }

matroska-mux-fonts-substituted =
    { $count ->
        [0] 0 fontes substituídas
        [one] { $count } fonte substituída
       *[other] { $count } fontes substituídas
    }

matroska-mux-needs-project = Abra um projeto primeiro
matroska-mux-batch-looking = Procurando episódios…
matroska-mux-batch-looking-at = Analisando { $file }…
matroska-mux-batch-never-made =
    { $count ->
        [0] 0 ainda não muxados
        [one] { $count } ainda não muxado
       *[other] { $count } ainda não muxados
    }
matroska-mux-batch-not-queued =
    { $count ->
        [0] 0 não enfileirados; consulte o registro
        [one] { $count } não enfileirado; consulte o registro
       *[other] { $count } não enfileirados; consulte o registro
    }
matroska-mux-episodes-not-queued = Alguns episódios não foram enfileirados
matroska-mux-episodes-unsaved = Alguns episódios têm edições não salvas que não foram incluídas
matroska-mux-episodes-chapters-left-out = Capítulos de arquivos incluídos não foram adicionados a alguns episódios
matroska-mux-episodes-fonts-differ = Alguns episódios podem ficar diferentes: confira as fontes na janela de mux
matroska-mux-not-queued-no-video = Sem vídeo. Faça o mux uma vez na janela de mux para escolher um.
matroska-mux-not-queued-choices-left-out = Algumas configurações de mux salvas não podem ser usadas. Abra a janela de mux para revisá-las.
matroska-mux-not-queued-not-ours = { $file } não foi criado pelo HikariSub e não será sobrescrito.
matroska-mux-cli-exists =
    { $count ->
        [0] Estes arquivos já existem: { $file }. Use --force para substituí-los.
        [one] { $file } já existe. Use --force para substituí-lo.
       *[other] Estes arquivos já existem: { $file }. Use --force para substituí-los.
    }
matroska-mux-cli-no-lines = Este arquivo não tem linhas para fazer mux.
matroska-mux-cli-no-preset = Não existe a predefinição "{ $name }".
matroska-mux-cli-no-video = Sem vídeo. Indique um com --video ou com "video:" no cabeçalho do .hss.
matroska-mux-cli-up-to-date = Atualizado, ignorado
matroska-mux-not-queued-same-output = Outro episódio grava no mesmo arquivo de saída. Escolha um caminho de saída diferente.
matroska-mux-not-queued-series-missing = Arquivo de série incluído não encontrado: { $file }
matroska-mux-not-queued-series-unreadable = Um arquivo de série incluído não pôde ser usado. Abra este arquivo e confira Problemas para ver detalhes.
matroska-mux-project-file-unreadable = Não foi possível ler { $file }: { $reason }
matroska-mux-cli-no-folder = Pasta não encontrada.
matroska-mux-cli-no-recipes = Nada para fazer mux: nenhum arquivo .hss aqui tem uma receita. Faça mux de um arquivo uma vez na janela de mux com "Lembrar estas escolhas" ou adicione um bloco [mux] a ele.
matroska-mux-cli-none-muxed-before = Nada para fazer mux: nenhum arquivo .hss com receita aqui passou por mux antes. Use --all para incluir esses também.
matroska-mux-cli-font-restricted = { $font } não foi anexada: a licença não permite incorporação.
matroska-mux-not-queued-twice = Outro mux na fila já grava neste arquivo de saída.
matroska-mux-batch-summary = { $arg1 }: { $arg2 } na fila · { $arg3 } atualizados, ignorados

matroska-mux-chapter-number = Capítulo { $arg1 }
matroska-add-chapter = Adicionar capítulo
matroska-go-to-chapter = Ir para o capítulo
matroska-rename-chapter = Renomear capítulo
matroska-hide-chapter = Ocultar capítulo
matroska-show-chapter = Mostrar capítulo
matroska-delete-chapter = Excluir capítulo
matroska-chapter-name = Nome do capítulo
matroska-chapter-starts-here-already = Já existe um capítulo começando neste quadro.
matroska-chapters-not-changed = Não foi possível alterar os capítulos
matroska-chapters-file-is-read-only = Este arquivo é somente leitura.
matroska-chapters-cant-be-kept = Esta alteração não pode ser armazenada em um arquivo .hss.
matroska-chapter-cant-be-kept = Não é possível armazenar o capítulo "{ $name }" em { $time } em um arquivo .hss. Ele pode ter nomes duplicados para o mesmo idioma.
matroska-chapters-edition-is-ordered = A edição padrão é ordenada, portanto novos capítulos precisam de tempo final e posição.
matroska-too-many-chapters = Um arquivo pode ter até { $count } capítulos.
matroska-lines-not-deleted = Não foi possível excluir as linhas
matroska-chapters-left-out =
    { $count ->
        [0] 0 capítulos não foram adicionados: outros já começam ali.
        [one] { $count } capítulo não foi adicionado: outro já começa ali.
       *[other] { $count } capítulos não foram adicionados: outros já começam ali.
    }
matroska-import-chapters = Importar capítulos
matroska-import-chapter-file = Importar arquivo de capítulos…
matroska-chapter-files = Arquivos de capítulos
matroska-chapters-from-the-video = Do vídeo
matroska-chapters-from-marked-lines = Das linhas marcadas como capítulos
matroska-chapters-every-n-minutes = A cada N minutos…
matroska-chapters-minutes = Intervalo em minutos
matroska-chapters-names = Nomes
matroska-chapters-names-help = { "{n}" } é o número do capítulo.
matroska-chapters-add = Adicionar
matroska-chapters-not-read = Não foi possível ler os capítulos
matroska-no-chapters-found = Nenhum capítulo encontrado
matroska-chapters-already-here = Importar capítulos
matroska-file-has-chapters =
    { $count ->
        [0] Este arquivo já tem 0 capítulos.
        [one] Este arquivo já tem { $count } capítulo.
       *[other] Este arquivo já tem { $count } capítulos.
    }
matroska-default-edition-has-chapters =
    { $count ->
        [0] A edição padrão já tem 0 capítulos. Outras edições permanecem como estão.
        [one] A edição padrão já tem { $count } capítulo. Outras edições permanecem como estão.
       *[other] A edição padrão já tem { $count } capítulos. Outras edições permanecem como estão.
    }
matroska-chapters-keep-both = Manter ambos
matroska-chapters-in-another-edition = Os capítulos estão armazenados em outra edição. Abra Editar capítulos para vê-los.
matroska-chapters-replace = Substituir
matroska-chapters-delete-marked-lines =
    { $count ->
        [0] Capítulos adicionados. Excluir as 0 linhas de origem?
        [one] Capítulo adicionado. Excluir a { $count } linha de origem?
       *[other] Capítulos adicionados. Excluir as { $count } linhas de origem?
    }
matroska-delete-lines = Excluir linhas
matroska-keep-lines = Manter linhas
matroska-edit-chapters-title = Editar capítulos
matroska-edit-chapters-title-of = Editar capítulos · { $name }
matroska-edition-number = Edição { $arg1 }
matroska-edition-default = Padrão
matroska-edition-ordered = Ordenada
matroska-chapter-start = Início
matroska-chapter-end = Fim
matroska-chapter-enabled = Ativado
matroska-add-edition = Adicionar edição
matroska-nest-chapter = Aninhar
matroska-move-chapter-out = Desaninhar
matroska-delete = Excluir
matroska-add-language = Adicionar idioma
matroska-remove-language = Remover
matroska-chapters-renumber = Renumerar nomes…
matroska-chapters-shift = Deslocar tempos…
matroska-chapters-snap = Encaixar nos quadros
matroska-chapters-shift-by = Deslocar por
matroska-chapters-shift-help = Desloca capítulos em todas as edições. Use um valor negativo para deslocar mais cedo.
matroska-chapters-shift-too-far = Alguns capítulos ficariam travados em 0:00 e se sobreporiam.
matroska-chapters-renumber-help = Renomeia os capítulos na edição selecionada. Use { "{n}" } para o número do capítulo.
matroska-chapters-apply = Aplicar
matroska-chapters-save = Salvar
matroska-chapters-discard = Descartar
matroska-chapters-save-changes = Salvar alterações nos capítulos?
matroska-chapters-delete-edition =
    { $count ->
        [0] Excluir esta edição com seus 0 capítulos?
        [one] Excluir esta edição com seu { $count } capítulo?
       *[other] Excluir esta edição com seus { $count } capítulos?
    }
matroska-show-chapter-fault = Mostrar
matroska-chapter-time-not-read = Use o formato 0:01:30.090.
matroska-chapter-language-not-read = Cada nome precisa de um código de idioma, como en ou pt-BR.
matroska-chapter-ends-before-start = Cada capítulo precisa terminar depois de começar.
matroska-chapter-needs-end = Cada capítulo em uma edição ordenada precisa de um tempo final.
matroska-chapter-two-names = Dois nomes têm o mesmo idioma.
matroska-chapters-file-closed = Este arquivo está fechado, portanto seus capítulos não podem ser salvos.
matroska-chapters-changed-since = Os capítulos do arquivo mudaram no disco. Sobrescrever com suas alterações?

matroska-mux-preset = Predefinição
matroska-mux-preset-this-project = Este projeto
matroska-mux-preset-default = Padrão
matroska-mux-preset-yours = Seu
matroska-mux-preset-of-yours = { $name } (seu)
matroska-mux-preset-options-left-out = Opções adicionais da predefinição ignoradas porque este projeto não é confiável.
matroska-mux-preset-output-left-out = Projeto não confiável: a predefinição não pode salvar fora da pasta do projeto.
matroska-mux-preset-unreadable = Não foi possível ler a predefinição "{ $name }": { $reason }
matroska-mux-hss-making = Compilando { $file }…
matroska-mux-hss-problem = Não é possível fazer mux de { $file } (linha { $row }): { $why }
matroska-mux-hss-no-frame-times = Não é possível fazer mux de { $file }: a linha { $row } exige os tempos de quadro do vídeo. Abra o arquivo e seu vídeo no HikariSub e faça o mux por lá.
matroska-mux-hss-lua-not-allowed = Não é possível fazer mux de { $file }: a linha { $row } executa código Lua não permitido. Confie na pasta para permitir ou use --trust na linha de comando.
matroska-mux-hss-read-only = Não é possível fazer mux de { $file }: ele exige uma versão mais recente do HikariSub e está aberto como somente leitura.
matroska-mux-hss-not-saveable = Não é possível fazer mux de { $file }: algumas alterações não podem ser armazenadas em um arquivo .hss. Salve o arquivo para ver os detalhes.
matroska-mux-picks-options-left-out = Opções adicionais salvas foram ignoradas porque este arquivo não está em um projeto confiável.
matroska-mux-picks-files-left-out = Projeto não confiável: não é possível acessar arquivos fora desta pasta.
matroska-mux-picks-unreadable = Não foi possível ler as configurações de mux salvas: { $reason }
matroska-mux-remember-in-file = Lembrar estas escolhas em { $file }
matroska-mux-remember-in-project = Lembrar estas escolhas no projeto
matroska-mux-remember-undo = Escolhas de mux
matroska-mux-picks-video-outside = Este arquivo referencia um vídeo fora da sua pasta. Como o projeto não é confiável, escolha o vídeo manualmente.
matroska-mux-picks-video-missing = O vídeo deste arquivo não foi encontrado: { $file }
matroska-mux-picks-set-more = Este arquivo também define opções, tags, sinalizadores ou divisões que esta janela não mostra.
matroska-mux-picks-unknown-fields = Campos de faixa não reconhecidos: { $fields }
matroska-mux-picks-unknown-name-parts = Saída ou título ignorados por usar espaços reservados não reconhecidos: { $parts }
matroska-mux-not-remembered = Não foi possível salvar as configurações de mux
matroska-mux-not-remembered-closed = O arquivo foi fechado.
matroska-mux-not-remembered-changed = As configurações foram modificadas em outro lugar desde que esta janela foi aberta.
matroska-mux-not-remembered-would-lose-text = Não é possível atualizar project.toml sem perder formatação ou comentários. Edite-o manualmente.
matroska-mux-not-remembered-unwritten = Não foi possível gravar no arquivo.
matroska-mux-error-picked-tracks-gone = Não encontrado neste vídeo: { $tracks }
matroska-mux-leave-out-gone = Deixar de fora
matroska-mux-hss-included-chapters-left-out = Um arquivo incluído tem capítulos. Eles não são adicionados.
matroska-mux-export = Exportar…
matroska-mux-export-recipe-file = Receita (.mux.hss), para outros episódios incluírem
matroska-mux-export-options-file = Opções para mkvmerge (.options.json)
matroska-mux-export-command-file = Linha de comando (.command.txt)
matroska-mux-export-powershell-file = Linha de comando para PowerShell (.command.txt)
matroska-mux-export-paths = As opções e a linha de comando incluem caminhos completos de arquivo, que podem conter seu nome de usuário.
matroska-mux-export-exists = Estes arquivos já existem
matroska-mux-choose-export = Exportar a receita como
matroska-mux-hss-files = Arquivos HikariSub
matroska-mux-json-files = Arquivos JSON
matroska-mux-text-files = Arquivos de texto
matroska-mux-exporting = Exportando a receita…
matroska-mux-exported = Receita exportada
matroska-mux-copy-command = Copiar comando
matroska-mux-import-settings = Importar configurações do MKVToolNix…
matroska-mux-choose-settings = Escolher um arquivo de configurações do MKVToolNix
matroska-mux-mtxcfg-files = Configurações do MKVToolNix
matroska-mux-not-imported-appended = Não importado: arquivos anexados na sequência a faixas que não são de vídeo ou segmentos parciais.
matroska-mux-not-imported-emphasis = Não importado: ênfase de áudio.
matroska-mux-not-imported-chapter-file = Arquivo de capítulos mantido como está nas opções adicionais.
matroska-mux-not-imported-generation = Capítulos gerados mantidos nas opções adicionais.
matroska-mux-not-imported-playlist = Não importado: listas de reprodução não são suportadas.
matroska-mux-imported-file = Importado de fora de { $folder }: { $file }
matroska-mux-imported-options = Opções importadas para mkvmerge: { $options }
matroska-mux-not-imported-file = Não importado: { $file } não pode ser usado a partir daqui.
matroska-mux-template-replace = Substituir "{ $name }"
matroska-mux-template-new = Novo modelo
matroska-mux-template-name = Nome
matroska-mux-template-place = Salvar em
matroska-mux-template-save = Salvar
matroska-mux-template-name-taken = Já existe uma predefinição com este nome.
matroska-mux-template-bad-name = Nome de arquivo inválido.
matroska-mux-template-would-lose-text = Isso removeria comentários da predefinição. Salve como um novo modelo.
matroska-mux-template-not-saved = Não foi possível salvar o modelo: { $reason }

matroska-mux-no-video-selected = Nenhum vídeo selecionado

matroska-mux-video-summary = { $arg1 } · { $arg2 } vídeo mantido

matroska-mux-video-audio-summary = { $arg1 } · { $arg2 } vídeo, { $arg3 } áudio ({ $arg4 }) mantido

matroska-mux-subtitles-summary =
    { $count ->
        [0] 0 faixas de legenda · { $arg1 }
        [one] { $count } faixa de legenda · { $arg1 }
       *[other] { $count } faixas de legenda · { $arg1 }
    }

matroska-mux-chapters-from-hss =
    { $count ->
        [0] 0 capítulos do .hss
        [one] { $count } capítulo do .hss
       *[other] { $count } capítulos do .hss
    }

matroska-mux-chapters-from-video =
    { $count ->
        [0] 0 capítulos do vídeo
        [one] { $count } capítulo do vídeo
       *[other] { $count } capítulos do vídeo
    }

matroska-mux-no-chapters = Sem capítulos

matroska-mux-output-replaces-existing = { $arg1 } · substitui existente

matroska-mux-output-already-exists = { $arg1 } · já existe

matroska-mux-output-new-file = { $arg1 } · novo arquivo

matroska-mux-error-hss-forbidden = Não é possível anexar um arquivo .hss diretamente. Adicione-o como faixa de legenda para fazer mux do ASS compilado.

matroska-mux-no-title = (sem título)

matroska-mux-window-title-of = Mux para MKV · { $arg1 }
matroska-mux-reading = Lendo { $file }…
matroska-mux-choose-video = Escolher um vídeo
matroska-mux-choose-output = Salvar o MKV como
matroska-mux-tools-found = MKVToolNix { $version } · { $folder }
matroska-mux-install-command = Instale com: { $command }
matroska-mux-install-website = Baixe o MKVToolNix em mkvtoolnix.download.
matroska-mux-choose-mkvtoolnix = Escolher a pasta do MKVToolNix
matroska-mux-mkv-files = Arquivos MKV
matroska-mux-locate = Localizar MKVToolNix…
matroska-mux-close = Fechar
matroska-mux-replace = Substituir
matroska-mux-stop = Parar
matroska-mux-stop-question = Parar o mux? O arquivo de saída incompleto será excluído.
matroska-mux-keep-muxing = Continuar mux
matroska-mux-back = Voltar
matroska-mux-show-in-folder = Mostrar na pasta
matroska-mux-checking = Verificando o arquivo…
matroska-mux-done = { $file } está pronto
matroska-mux-done-with-warnings = { $file } está pronto (com avisos do MKVToolNix)
matroska-mux-needs-full-mux = Exige um mux completo
matroska-mux-in-place-no-tool = mkvpropedit não foi encontrado
matroska-mux-in-place-no-changes = Nenhuma alteração no vídeo ainda
matroska-mux-edit-in-place-question = Modificar { $file } no local?
matroska-mux-edit-in-place-copy = As alterações são aplicadas em uma cópia e verificadas antes, exigindo { $size } MB de espaço livre.
matroska-mux-edit-in-place-other-names = Este arquivo tem outro hard link, que manterá a versão anterior.
matroska-mux-edit-in-place-yes = Editar no local
matroska-mux-editing-in-place = Editando { $file }…
matroska-mux-edited-in-place = { $file } atualizado
matroska-mux-edited-in-place-with-warnings = { $file } atualizado (com avisos do MKVToolNix)
matroska-mux-edited-in-place-failed = Não foi possível atualizar { $file }
matroska-mux-change-title = Novo título: { $title }
matroska-mux-change-no-title = Título removido
matroska-mux-change-track-name = Faixa { $number }, novo nome: { $name }
matroska-mux-change-no-track-name = Faixa { $number }, nome removido
matroska-mux-change-track-language = Faixa { $number }, novo idioma: { $language }
# { $flag } is a flag's name such as "Forced", and { $value } is "on" or "off".
matroska-mux-change-track-flag = Faixa { $number }, { $flag }: { $value }
matroska-mux-change-no-chapters = Capítulos removidos
matroska-mux-change-chapters = Capítulos substituídos pelos capítulos do documento
matroska-mux-change-attachment-removed = Anexo removido: { $name }
matroska-mux-change-attachment-added = Anexo adicionado: { $name } ({ $file })
matroska-mux-done-parts =
    { $count ->
        [0] 0 arquivos estão prontos
        [one] { $count } arquivo está pronto
       *[other] { $count } arquivos estão prontos
    }
matroska-mux-failed = Não foi possível criar { $file }
matroska-mux-partial-kept = O arquivo incompleto foi mantido; nenhum arquivo existente foi sobrescrito.
matroska-mux-partial-parts-kept = Arquivos incompletos mantidos (nada sobrescrito): { $files }
matroska-mux-old-parts = Arquivos remanescentes de um mux interrompido: { $files }
# Files beside the parts of a split output, with the names of further parts.
matroska-mux-other-parts = Não são deste mux: { $files }
matroska-mux-fonts-checking = Verificando as fontes…
matroska-mux-fonts-not-checked = As fontes não foram verificadas. As fontes existentes no vídeo serão mantidas.
matroska-mux-fonts-none-used = nenhuma fonte usada
matroska-mux-fonts-left-out = Uma fonte usada pelas legendas foi deixada de fora
matroska-mux-fonts-look-different = As legendas ficam diferentes usando apenas estas fontes
matroska-mux-fonts-show = Mostrar
matroska-mux-fonts-hide = Ocultar
matroska-mux-font-not-on-this-computer = Não está neste computador
matroska-mux-font-drawn-with-another = Renderizada com outra fonte
matroska-mux-font-has-no-characters = Não tem { $characters }
matroska-mux-font-unused = Não usada
matroska-mux-font-restricted = A licença proíbe incorporação
matroska-mux-font-in-the-video = No vídeo
matroska-mux-font-for-subtitles = Para as legendas
matroska-mux-font-subset = Apenas os caracteres em uso
matroska-mux-font-not-subset = Não é possível criar subconjunto; anexada por inteiro
matroska-mux-fonts-whole = Anexadas por inteiro: { $fonts }
matroska-mux-error-no-renderer = O renderizador de legendas não está disponível.
matroska-mux-error-not-drawable = O renderizador de legendas não consegue ler estas legendas.
matroska-mux-check-fonts = A faixa { $number } renderiza diferente usando apenas as fontes deste arquivo.
matroska-mux-from-this-file = Este arquivo
matroska-mux-from-an-earlier-mux = De um mux anterior · substituída
matroska-mux-chapters-need-hss = Converta para .hss para manter os capítulos junto às legendas
matroska-mux-video-has-no-chapters = Nenhum capítulo no vídeo
matroska-mux-field-track = Faixa
matroska-mux-field-file = Arquivo
matroska-mux-field-title = Título
matroska-mux-field-type = Tipo
matroska-mux-field-codec = Codec
matroska-mux-type-video = Vídeo
matroska-mux-type-audio = Áudio
matroska-mux-type-subtitles = Legendas
matroska-mux-type-buttons = Botões
matroska-mux-flag-enabled = Ativada
matroska-mux-flag-hearing-impaired = Deficiência auditiva
matroska-mux-flag-visual-impaired = Deficiência visual
matroska-mux-flag-text-descriptions = Descrições em texto
matroska-mux-flag-original = Original
matroska-mux-flag-on = ativado
matroska-mux-flag-off = desativado

matroska-mux-subtitle-tracks =
    { $count ->
        [0] 0 faixas de legenda
        [one] { $count } faixa de legenda
       *[other] { $count } faixas de legenda
    }

matroska-mux-error-language = "{ $tag }" não é um código de idioma
matroska-mux-view = Exibição
matroska-mux-tracks = Faixas
matroska-mux-add-subtitles = Adicionar legendas…
matroska-mux-remove-file = Remover
matroska-mux-choose-files = Escolher arquivos
matroska-mux-track-files = Arquivos de vídeo, áudio e legenda
matroska-mux-all-files = Todos os arquivos
matroska-mux-attachment-from = De { $file }
matroska-mux-add-attachment = Adicionar anexo…
matroska-mux-field-mime = Tipo MIME
matroska-mux-field-description = Descrição
matroska-mux-picks-attachments-gone = Estes anexos não foram encontrados ou mudaram, por isso foram deixados de fora: { $names }
matroska-mux-legacy-font-types = Tipos MIME antigos para fontes, para reprodutores antigos
matroska-mux-subset-fonts = Criar subconjunto de fontes
matroska-mux-field-split = Divisão
matroska-mux-field-split-places = Onde dividir
matroska-mux-split-none = Não dividir
matroska-mux-split-size = Após um tamanho
matroska-mux-split-duration = Após uma duração
matroska-mux-split-timestamps = Em marcas de tempo
matroska-mux-split-parts = Somente partes, por marcas de tempo
matroska-mux-split-parts-frames = Somente partes, por quadros
matroska-mux-split-frames = Após quadros
matroska-mux-split-chapters = Antes de capítulos
matroska-mux-legacy-font-types-need = Tipos antigos de fonte exigem MKVToolNix { $version } ou mais recente
matroska-mux-webm = Modo WebM
matroska-mux-stop-after-video = Parar quando o vídeo terminar
matroska-mux-by-mkvmerge = Escolhido pelo MKVToolNix
matroska-mux-yes = Sim
matroska-mux-no = Não
matroska-mux-group-general = Geral
matroska-mux-group-timing = Temporização
matroska-mux-group-colour = Cor
matroska-mux-group-projection = Projeção
matroska-mux-group-miscellaneous = Diversos
matroska-mux-field-global-tags = Arquivo de tags globais
matroska-mux-field-segment-info = Arquivo de informações de segmento
matroska-mux-field-segment-uid = UID do segmento
matroska-mux-field-previous-uid = UID do segmento anterior
matroska-mux-field-next-uid = UID do próximo segmento
matroska-mux-field-options = Opções adicionais
matroska-mux-field-tags = Arquivo de tags
matroska-mux-field-compression = Compressão
matroska-mux-field-delay = Atraso (ms)
matroska-mux-field-stretch = Esticar
matroska-mux-field-default-duration = Duração padrão ou FPS
matroska-mux-field-timestamps = Arquivo de timecodes
matroska-mux-field-character-set = Conjunto de caracteres
matroska-mux-field-cues = Cues
matroska-mux-field-display-size = Tamanho de exibição
matroska-mux-field-aspect-ratio = Proporção
matroska-mux-field-aspect-factor = Fator de proporção
matroska-mux-field-cropping = Corte
matroska-mux-field-field-order = Ordem de campos
matroska-mux-field-stereo-mode = Modo estéreo
matroska-mux-field-fix-timing = Corrigir temporização do fluxo de bits
matroska-mux-field-colour-matrix = Coeficientes de matriz
matroska-mux-field-colour-bits = Bits por canal
matroska-mux-field-chroma-subsampling = Subamostragem de croma
matroska-mux-field-cb-subsampling = Subamostragem de Cb
matroska-mux-field-chroma-siting = Posicionamento de croma
matroska-mux-field-colour-range = Intervalo
matroska-mux-field-colour-transfer = Características de transferência
matroska-mux-field-colour-primaries = Primárias
matroska-mux-field-max-content-light = Luz máxima do conteúdo
matroska-mux-field-max-frame-light = Luz máxima do quadro
matroska-mux-field-chromaticity = Coordenadas de cromaticidade
matroska-mux-field-white-point = Ponto branco
matroska-mux-field-max-luminance = Luminância máxima
matroska-mux-field-min-luminance = Luminância mínima
matroska-mux-field-projection-type = Tipo de projeção
matroska-mux-field-projection-data = Dados privados
matroska-mux-field-projection-yaw = Guinada (yaw)
matroska-mux-field-projection-pitch = Inclinação (pitch)
matroska-mux-field-projection-roll = Rolagem (roll)
matroska-mux-field-aac-sbr = AAC é SBR
matroska-mux-field-reduce-to-core = Reduzir ao núcleo
matroska-mux-field-remove-dialogue-gain = Remover ganho de normalização de diálogo
matroska-mux-cues-iframes = Apenas quadros-chave
matroska-mux-cues-all = Todos os quadros
matroska-mux-range-unspecified = Não especificado
matroska-mux-range-broadcast = Transmissão
matroska-mux-range-full = Completo
matroska-mux-range-by-matrix = Pela matriz e transferência
matroska-mux-projection-rectangular = Retangular
matroska-mux-projection-equirectangular = Equiretangular
matroska-mux-projection-cubemap = Mapa cúbico
matroska-mux-projection-mesh = Malha
matroska-mux-compression-zlib = zlib
matroska-mux-error-chooser = O seletor de arquivos não abriu: { $reason }
matroska-mux-error-tool-missing = Fazer mux exige MKVToolNix 54.0 ou mais recente. Instale-o ou localize uma instalação existente.
matroska-mux-error-tool-too-old = O MKVToolNix { $found } é antigo demais; é necessária a versão { $needed } ou mais recente.
matroska-mux-error-tool-not-started = Não foi possível iniciar { $tool }: { $reason }
matroska-mux-error-tool-failed = { $tool } falhou: { $said }
matroska-mux-error-tool-timed-out = { $tool } excedeu o tempo limite.
matroska-mux-error-output-exists = { $file } já existe.
matroska-mux-error-outputs-exist = Estes arquivos já existem: { $files }
matroska-mux-error-part-is-link = { $file } é um link simbólico, que a saída dividida não segue. Remova-o ou escolha outro nome.
matroska-mux-error-number-in-name = O MKVToolNix interpreta "%d" em { $file } como número da parte. Escolha um caminho sem "%d".
matroska-mux-error-not-put-back = Não foi possível restaurar os arquivos originais ({ $reason }). Eles continuam em: { $files }
matroska-mux-error-video-changed = { $file } mudou desde que foi aberto aqui. Escolha-o novamente.
matroska-mux-error-video-in-queue = Um mux na fila usa { $file }. Edite-o quando esse mux terminar.
matroska-mux-error-video-in-use = { $file } está em uso pelo HikariSub ou outro programa. Feche o vídeo primeiro.
matroska-mux-error-stretch-appended = O MKVToolNix não consegue esticar uma faixa de vídeo com arquivos anexados na sequência. Remova o esticamento ou os arquivos.
matroska-mux-error-not-enough-space = Espaço em disco insuficiente: precisa de { $needed } GB, há apenas { $free } GB disponíveis.
matroska-mux-error-unsupported-source = O MKVToolNix não consegue ler { $file }.
matroska-mux-error-unreadable = Não foi possível ler { $file }: { $reason }
matroska-mux-error-not-writable = Não foi possível gravar { $file }: { $reason }
matroska-mux-error-unknown-name-part = Parte de nome desconhecida { $part }
matroska-mux-error-bad-split = O MKVToolNix não consegue dividir a saída em "{ $split }".
matroska-mux-error-chapter-without-end = O capítulo { $time } não tem tempo final. Todo capítulo em uma edição ordenada precisa de um.
matroska-mux-error-messages-redirected = Opções adicionais não podem redirecionar as mensagens do MKVToolNix para um arquivo.
matroska-mux-error-unknown-track-property = Propriedade de faixa desconhecida { $name }
matroska-mux-error-bad-chapters = Não foi possível ler os capítulos: { $reason }
matroska-mux-error-bad-recipe = Não foi possível ler as configurações de mux: { $reason }
matroska-mux-error-not-nameable = { $file } está em outra unidade, portanto não é possível armazenar um caminho relativo.
matroska-mux-error-bad-mtxcfg = Não foi possível ler o arquivo de configurações do MKVToolNix: { $reason }
matroska-mux-error-mtxcfg-version = A versão { $version } de configurações do MKVToolNix não é suportada.
matroska-mux-error-output-busy = Outro mux está gravando { $file } no momento.
matroska-mux-error-output-is-subtitles = { $file } tem uma extensão de legenda. Escolha um nome terminado em .mkv.
matroska-mux-error-leads-outside = { $file } aponta para fora da pasta do projeto não confiável.
matroska-mux-error-queue-elsewhere = A fila de mux está rodando em outra janela do HikariSub.
matroska-mux-error-crashed = O mux parou inesperadamente.
matroska-mux-error-output-in-queue = { $file } está na fila de mux. Escolha outro nome ou adicione este mux à fila.
matroska-mux-outputs-are-queued = Outro mux na fila também grava estes arquivos. Sobrescrevê-los quando este mux rodar?
matroska-mux-part-and-others = { $file } e suas outras partes
matroska-mux-output-is-queued = Outro mux na fila também grava { $file }. Sobrescrevê-lo quando este mux rodar?
matroska-mux-queue-jobs-unreadable =
    { $count ->
        [0] 0 muxes na fila não puderam ser lidos. O arquivo de fila anterior foi mantido.
        [one] { $count } mux na fila não pôde ser lido. O arquivo de fila anterior foi mantido.
       *[other] { $count } muxes na fila não puderam ser lidos. O arquivo de fila anterior foi mantido.
    }
matroska-mux-queue-not-saved = Não foi possível salvar a fila de mux
matroska-mux-close-the-window-first = Outro mux está aberto. Feche-o primeiro.
matroska-mux-job-not-opened = Não foi possível reabrir o mux
matroska-mux-error-bad-queue = Não foi possível ler a fila de mux: { $reason }
matroska-mux-error-bad-argument = Argumento desconhecido { $argument }
matroska-mux-error-bad-jobs = --jobs aceita um número de 1 a { $max }, não "{ $value }".
matroska-mux-error-missing-argument = Falta um valor depois de { $after }
matroska-mux-error-cancelled = O mux foi cancelado.

matroska-mux-check-not-possible = Não foi possível verificar o arquivo de saída: { $reason }
matroska-mux-check-title = Título: esperado "{ $expected }", encontrado "{ $found }".
matroska-mux-check-track-count = Faixas: esperado { $expected }, encontrado { $found }.
matroska-mux-check-edition-count = Edições de capítulo: esperado { $expected }, encontrado { $found }.
matroska-mux-check-track = Faixa { $number }, { $what }: esperado "{ $expected }", encontrado "{ $found }".
matroska-mux-check-attachment-missing = O anexo { $name } está ausente.
matroska-mux-check-attachment-differs = O anexo { $name } não corresponde ao tipo ou tamanho esperado.
matroska-mux-check-attachment-not-left-out = O anexo { $name } deveria ter sido excluído.
matroska-mux-check-edition = A edição de capítulo { $number } não corresponde aos nomes, tempos ou títulos esperados.
matroska-mux-check-input-hash = Metadados de soma de verificação de entrada ausentes.

matroska-mux-language-search = Buscar idiomas…
matroska-mux-language-no-matches = Nenhum idioma correspondente
matroska-mux-language-group-recent = Recentes
matroska-mux-language-group-common = Comuns
matroska-mux-language-group-all = Todos os idiomas
matroska-mux-language-ar = Árabe
matroska-mux-language-de = Alemão
matroska-mux-language-en = Inglês
matroska-mux-language-es = Espanhol
matroska-mux-language-es-419 = Espanhol (América Latina)
matroska-mux-language-fr = Francês
matroska-mux-language-hi = Hindi
matroska-mux-language-id = Indonésio
matroska-mux-language-it = Italiano
matroska-mux-language-ja = Japonês
matroska-mux-language-ko = Coreano
matroska-mux-language-ms = Malaio
matroska-mux-language-nl = Holandês
matroska-mux-language-pl = Polonês
matroska-mux-language-pt = Português
matroska-mux-language-pt-br = Português (Brasil)
matroska-mux-language-ru = Russo
matroska-mux-language-ta = Tâmil
matroska-mux-language-th = Tailandês
matroska-mux-language-tr = Turco
matroska-mux-language-uk = Ucraniano
matroska-mux-language-vi = Vietnamita
matroska-mux-language-zh-hans = Chinês (Simplificado)
matroska-mux-language-zh-hant = Chinês (Tradicional)

matroska-mux-fonts-without-characters =
    { $count ->
        [0] 0 fontes sem alguns caracteres
        [one] { $count } fonte sem alguns caracteres
       *[other] { $count } fontes sem alguns caracteres
    }
