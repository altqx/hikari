hss-not-saved = Não salvo: o formato .hss não consegue representar tudo neste documento. O arquivo no disco permanece inalterado.

hss-not-saved-read-only = Não salvo: o arquivo é somente leitura.

hss-not-saved-other-format = Não salvo: um documento .hss só pode ser salvo como .hss. Use Exportar para outros formatos.

hss-not-saved-file = Não salvo: não foi possível gravar { $file }. O arquivo no disco permanece inalterado.

hss-not-saved-unreadable = Não salvo: não foi possível verificar a saída .hss gerada. O arquivo no disco permanece inalterado.

hss-not-saved-no-ids = Não salvo: não foi possível gerar identificadores para novas linhas. O arquivo no disco permanece inalterado.

hss-path-not-in-file = Estes caminhos não podem ser salvos no .hss e não acompanham o arquivo:

hss-files-out-of-reach = A partir da nova pasta, este arquivo .hss não alcança estes arquivos vinculados, portanto o conteúdo deles faltará ao reabrir:

hss-lost-included-line = A linha { $line } vem de um arquivo incluído e não pode ser alterada nem removida aqui.

hss-lost-karaoke-line = A linha { $line } pertence a um bloco de karaokê e não pode ser alterada aqui.

hss-lost-group = A linha { $line } tem uma estrutura de grupo que o formato .hss não consegue representar.

hss-lost-line = A linha { $line } mudaria ao recarregar.

hss-lost-included-order = Linhas de arquivos incluídos foram movidas.

hss-lost-included-style = O estilo { $name } vem de um arquivo incluído e não pode ser removido aqui.

hss-lost-style = O estilo "{ $name }" mudaria ao recarregar.

hss-lost-twin-style = Estilo duplicado "{ $name }": o formato .hss permite apenas um. Renomeie ou exclua um deles.

hss-lost-style-order = A ordem dos estilos não pode ser preservada.

hss-lost-property = A propriedade do script "{ $name }" não pode ser preservada.

hss-lost-fonts = Fontes e gráficos anexados não podem ser preservados.

hss-lost-section = A seção "{ $name }" não pode ser preservada.

hss-lost-record = Não é possível preservar: { $name }

hss-lost-more =
    { $count ->
        [0] e mais 0
        [one] e mais { $count }
       *[other] e mais { $count }
    }

hss-locked-lines = Estas linhas foram ignoradas porque pertencem a um arquivo incluído ou bloco de karaokê:

hss-saved = Salvo em { $file }

hss-players-cant-open-hss = Reprodutores não conseguem abrir arquivos .hss.

hss-export-as = Exportar como…

hss-always-write-an-ass = Gravar também um .ass sempre

hss-saved-without-ass = Salvo { $file }, mas não { $ass }

hss-ass-is-another-file = { $ass } não foi gerado a partir de um arquivo .hss, portanto permaneceu inalterado. Renomeie ou mova-o para gravar um .ass compilado aqui.

hss-ass-was-changed = { $ass } foi modificado externamente e permaneceu inalterado.

hss-ass-not-written = Não foi possível gravar { $ass }. Qualquer arquivo existente permanece inalterado.

hss-making-lines =
    { $count ->
        [0] Gerando 0 linhas…
        [one] Gerando { $count } linha…
       *[other] Gerando { $count } linhas…
    }

hss-stop-making-lines = Cancelar

hss-ass-not-made = Linha { $row } de { $file }: { $why }

hss-convert-title = Converter para .hss

hss-convert-makes-beside = Cria { $hss } ao lado de { $ass } e o abre.

hss-convert-makes = Cria { $hss } e o abre.

# Follows hss-convert-makes or hss-convert-makes-beside.
hss-convert-looks-same = As legendas ficam iguais.

# Follows hss-convert-makes or hss-convert-makes-beside. The list under it has hss-convert-readings.
hss-convert-looks-same-otherwise = As legendas ficam iguais, exceto pelas leituras abaixo.

hss-convert-changes = O que muda

hss-convert-notes =
    { $count ->
        [0] 0 notas de QC são mantidas como notas
        [one] { $count } nota de QC é mantida como nota
       *[other] { $count } notas de QC são mantidas como notas
    }

hss-convert-groups =
    { $count ->
        [0] 0 grupos ganham seus próprios blocos
        [one] { $count } grupo ganha seu próprio bloco
       *[other] { $count } grupos ganham seus próprios blocos
    }

# Readings are the small text over karaoke syllables. An .ass file writes them after |, and # for one more highlight.
hss-convert-readings =
    { $count ->
        [0] 0 linhas de karaokê deixam de exibir suas leituras (|) e marcas de destaque (#) como texto no vídeo
        [one] { $count } linha de karaokê deixa de exibir suas leituras (|) e marcas de destaque (#) como texto no vídeo
       *[other] { $count } linhas de karaokê deixam de exibir suas leituras (|) e marcas de destaque (#) como texto no vídeo
    }

hss-convert-left-behind = Não transferido

hss-convert-everything = Tudo é transferido.

hss-convert-hidden-style = Estilo duplicado "{ $name }" substituído por uma definição posterior

hss-convert-file = Arquivo anexado ilegível { $name }

hss-convert-local-path = { $path } (.hss não armazena caminhos absolutos)

hss-convert-unreachable = { $path } (inacessível a partir da pasta do .hss)

hss-convert-unused-extradata = Extradata não utilizado do Aegisub

hss-convert-section = Seção { $name }

hss-convert-project-key = Configuração de projeto { $name }

hss-convert-hikari-section = Dados de seção de versão anterior do HikariSub

hss-convert-scripts = Scripts carregados ao reabrir o .hss

hss-convert-scripts-ask = O HikariSub pergunta antes de executar um script, a menos que já seja permitido.

hss-convert-delete = Excluir { $ass } depois

hss-convert-commit = Fazer commit das duas alterações juntas: "{ $message }"

hss-convert-commit-message = Converter { $ass } para { $hss }

hss-convert-commit-only = Inclui no commit apenas estes dois arquivos; outras alterações ficam intactas.

hss-convert-not-committed = Nada foi incluído no commit.

hss-convert-convert = Converter

hss-convert-other-name = Escolher outro nome…

hss-converted = Convertido para { $hss }

hss-convert-ass-stays = { $ass } continua na pasta.

hss-convert-ass-changed = { $ass } mudou desde que foi lido e não foi excluído.

hss-convert-not-confirmed = Não foi possível confirmar que { $hss } foi gravado no disco, por isso { $ass } não foi excluído.

hss-file-appeared = Outro programa criou este arquivo enquanto isso; nada foi gravado.

hss-convert-same-file = { $hss } aponta para { $ass }; nada foi gravado. Escolha outro nome.

hss-convert-ass-not-deleted = Não foi possível mover { $ass } para a lixeira; ele continua na pasta.

hss-not-converted = Não foi possível converter este arquivo. Nada foi gravado.

hss-convert-is-hss = Já é um arquivo .hss

hss-convert-only-ass = Somente um arquivo .ass pode ser convertido

hss-offer = Um Arquivo-fonte HikariSub (.hss) armazena karaokê, efeitos, notas e grupos de forma limpa em texto simples amigável ao Git.

hss-offer-mkv = Legendas ASS importadas de { $mkv }. Migrar para um Arquivo-fonte HikariSub (.hss) para manter karaokê, efeitos, notas e grupos de forma amigável ao Git?

hss-offer-convert = Converter para .hss…

hss-offer-not-now = Agora não

hss-bar-newer = { $file } foi criado por uma versão mais recente do HikariSub e aberto como somente leitura.

hss-bar-feature = { $file } usa o recurso não suportado "{ $name }". Aberto como somente leitura; exportação desativada.

hss-bar-errors =
    { $count ->
        [0] { $file } tem 0 erros e foi aberto como somente leitura.
        [one] { $file } tem { $count } erro e foi aberto como somente leitura.
       *[other] { $file } tem { $count } erros e foi aberto como somente leitura.
    }

hss-bar-show-problems = Mostrar problemas

hss-bar-save-copy = Salvar uma cópia…

hss-bar-templates =
    { $count ->
        [0] Este arquivo tem 0 modelos que ainda não rodaram neste computador, portanto as linhas deles estão ausentes.
        [one] Este arquivo tem { $count } modelo que ainda não rodou neste computador, portanto as linhas dele estão ausentes.
       *[other] Este arquivo tem { $count } modelos que ainda não rodaram neste computador, portanto as linhas deles estão ausentes.
    }

# A graph is a node effect
hss-bar-graphs =
    { $count ->
        [0] Este arquivo tem 0 grafos com código Lua que ainda não rodaram neste computador, portanto as linhas deles estão ausentes.
        [one] Este arquivo tem { $count } grafo com código Lua que ainda não rodou neste computador, portanto as linhas dele estão ausentes.
       *[other] Este arquivo tem { $count } grafos com código Lua que ainda não rodaram neste computador, portanto as linhas deles estão ausentes.
    }

hss-bar-templates-waiting =
    { $count ->
        [0] Este arquivo tem 0 modelos que precisam da sua permissão para executar.
        [one] Este arquivo tem { $count } modelo que precisa da sua permissão para executar.
       *[other] Este arquivo tem { $count } modelos que precisam da sua permissão para executar.
    }

hss-bar-graphs-waiting =
    { $count ->
        [0] Este arquivo tem 0 grafos com código Lua que precisam da sua permissão para executar.
        [one] Este arquivo tem { $count } grafo com código Lua que precisa da sua permissão para executar.
       *[other] Este arquivo tem { $count } grafos com código Lua que precisam da sua permissão para executar.
    }

hss-bar-templates-and-graphs = Este arquivo tem modelos e grafos com código Lua que ainda não rodaram neste computador, portanto as linhas deles estão ausentes.

hss-bar-templates-and-graphs-waiting = Este arquivo tem modelos e grafos com código Lua que precisam da sua permissão para executar.

hss-bar-run-templates = Executar modelos

hss-bar-run-graphs = Executar grafos

hss-bar-run-templates-and-graphs = Executar modelos e grafos

hss-run-lua-title = Executar o código Lua deste arquivo?

hss-run-lua-text = Só execute se você confiar na origem do arquivo.

hss-copy-saved = Cópia salva como { $file }

hss-copy-stays-open = Esta aba continua exibindo { $file }.

hss-copy-over-open = Esse arquivo está aberto em outra aba e não foi substituído. Escolha outro nome.

hss-copy-not-written = Não foi possível gravar a cópia. Qualquer arquivo existente permanece inalterado.

hss-problem-include-cycle = Inclusão circular entre arquivos.

hss-problem-not-utf8 = O arquivo não é UTF-8 válido.

hss-problem-too-large = O arquivo excede o tamanho máximo de .hss.

hss-problem-first-line = A primeira linha precisa ser "HikariSub Source 1".

hss-problem-newer-version = Criado por uma versão mais recente do HikariSub.

hss-problem-unknown-feature = Exige o recurso não suportado "{ $name }".

hss-problem-text-format = Formato de texto não suportado "{ $name }".

hss-problem-git-conflict = Conflito do Git não resolvido.

hss-problem-syntax = Sintaxe .hss inválida.

hss-problem-needs-value = "{ $key }" exige um valor.

hss-problem-no-body = "{ $key }" recebe seu valor na mesma linha.

hss-problem-id = "{ $value }" não é um id válido.

hss-problem-same-id = Id duplicado { $id }.

hss-problem-no-such-id = "{ $key }" referencia o id ausente { $id }.

hss-problem-repeated = Campo duplicado "{ $key }".

hss-problem-time = "{ $value }" não é um tempo válido.

hss-problem-negative-time = O tempo { $value } não pode ser negativo.

hss-problem-value = Valor inválido "{ $value }" para "{ $key }".

hss-problem-missing = "{ $key }" está ausente.

hss-problem-same-style = Estilo duplicado "{ $name }".

hss-problem-same-plugin = O plugin "{ $name }" tem blocos duplicados.

hss-problem-default-editions = Apenas uma edição pode ser a padrão.

hss-problem-two-effects = Outro bloco já gera linhas a partir de { $id }. Fixe-o primeiro para aplicar ambos.

hss-problem-two-effects-on-line = Outro bloco já gera linhas a partir da linha { $line }. Fixe-o primeiro para aplicar ambos.

hss-problem-chapter-parent = Um capítulo não pode ficar aninhado dentro de si mesmo.

hss-problem-chapter-end = Capítulos de edições ordenadas exigem um tempo final.

hss-problem-syllable-order = A sílaba começa antes da sílaba anterior.

hss-problem-syllable-end = A sílaba começa depois do fim do bloco de karaokê.

hss-problem-empty-end = "{ $key }" termina com uma linha vazia.

hss-problem-no-text = Esta linha não tem texto.

hss-problem-text-last = O texto precisa aparecer uma única vez, depois de todos os outros campos.

hss-problem-unknown = Campo desconhecido "{ $name }".

hss-problem-playres = A resolução do script difere da do arquivo que o inclui.

hss-problem-chapters-dropped = Os capítulos deste arquivo incluído são ignorados.

hss-problem-change-without-line = Esta substituição não corresponde mais a nenhuma linha gerada e é ignorada, embora continue no arquivo.

hss-problem-script-path = O formato ASS não pode referenciar { $file }; script omitido.

hss-problem-script-found = O script { $file } foi encontrado ao lado do arquivo.

# Why a template, graph, effect or motion block made no Lines, after “Couldn’t make lines · ”
hss-failure-lua = Execução de Lua ainda não permitida

hss-failure-stopped = Interrompido

hss-failure-not-supported = Não suportado nesta versão do HikariSub

hss-failure-frame-times = Exige tempos de quadro do vídeo

hss-failure-too-many-lines = Gera linhas demais. Reduza a contagem de loops ou aplique a menos sílabas.

hss-failure-field = "{ $key }" está ausente ou inválido

hss-failure-too-many-frames = A linha abrange quadros demais ou termina tarde demais

hss-failure-gradient-points = "from" e "to" precisam ser pontos diferentes

hss-generated-lines = Linhas geradas

# { $line } is the number of the source line
hss-bake-bar = Gerada a partir da linha { $line }.

hss-bake-bar-edit = Editar linha { $line }

# Keeps the line generated and stores the change beside its source
hss-bake-bar-change = Alterar só esta linha

# In the place of “Change only this line” after Delete: it does so at once
hss-bake-bar-leave-out = Omitir só esta linha

hss-bake-bar-bake = Fixar como linhas comuns

hss-generated-bake = Fixar

hss-generated-bake-all = Fixar todas

hss-generated-reroll = Sortear novamente

hss-generated-reroll-all = Sortear todas novamente

hss-reroll-previews = Sortear novamente…

hss-reroll-title = Sortear novamente

hss-reroll-choose = Escolha uma variação ou pressione Esc para manter a atual.

hss-reroll-try = Opção { $number }

# In the place of a picture that isn’t there yet
hss-reroll-making = Gerando…

# Said instead of a small picture of how generated lines will look
hss-picture-not-drawn = Não foi possível renderizar a prévia.

hss-reroll-six-more = Mais seis

hss-reroll-also-changes =
    { $count ->
        [0] 0 outras linhas compartilham este efeito e mudam junto com ele.
        [one] { $count } outra linha compartilha este efeito e muda junto com ele.
       *[other] { $count } outras linhas compartilham este efeito e mudam junto com ele.
    }

hss-reroll-all-alike = Todas as variações são idênticas; este efeito não usa aleatoriedade.

hss-gallery-open = Modelos de karaokê…

hss-gallery-title = Modelos de karaokê

hss-gallery-this-file = Neste arquivo

hss-gallery-yours = Seus modelos

hss-gallery-shipped = Do HikariSub

hss-gallery-plugins = De plugins

hss-gallery-of-style = Modelos do estilo { $style }

hss-gallery-in-use = Em uso

hss-gallery-keeps = { $style } usa estes modelos agora.

hss-gallery-changes =
    { $count ->
        [0] Aplica ao estilo "{ $style }": 0 linhas de karaokê vão mudar.
        [one] Aplica ao estilo "{ $style }": { $count } linha de karaokê vai mudar.
       *[other] Aplica ao estilo "{ $style }": { $count } linhas de karaokê vão mudar.
    }

hss-gallery-replaces =
    { $count ->
        [0] Substitui 0 modelos existentes.
        [one] Substitui { $count } modelo existente.
       *[other] Substitui { $count } modelos existentes.
    }

hss-gallery-removes-graphs =
    { $count ->
        [0] Remove 0 grafos de nós deste karaokê: { $names }.
        [one] Remove { $count } grafo de nós deste karaokê: { $names }.
       *[other] Remove { $count } grafos de nós deste karaokê: { $names }.
    }

hss-gallery-stays =
    { $count ->
        [0] 0 modelos compartilhados ou incluídos permanecem intactos.
        [one] { $count } modelo compartilhado ou incluído permanece intacto.
       *[other] { $count } modelos compartilhados ou incluídos permanecem intactos.
    }

hss-gallery-graphs-stay =
    { $count ->
        [0] 0 grafos de nós permanecem e continuam gerando linhas.
        [one] { $count } grafo de nós permanece e continua gerando linhas.
       *[other] { $count } grafos de nós permanecem e continuam gerando linhas.
    }

hss-gallery-apply = Aplicar

hss-gallery-loop = Repetir a linha em loop

hss-gallery-save-ask = Salvar nos seus modelos…

hss-gallery-save = Salvar

hss-gallery-name = Nome

hss-gallery-name-empty = Digite um nome.

hss-gallery-name-taken = Já existe um modelo com este nome.

hss-gallery-not-saved = Não foi possível salvar na pasta do usuário.

hss-gallery-delete-ask = Excluir…

hss-gallery-delete = Excluir

hss-gallery-delete-title = Excluir este modelo?

hss-gallery-delete-text = Remove "{ $title }" dos seus modelos. Arquivos que já o usam mantêm sua cópia.

hss-gallery-not-deleted = Não foi possível excluir o modelo.

hss-gallery-holds-lua = Contém código Lua de terceiros e ainda não foi executado.

hss-gallery-run-ask = Executar e mostrar…

hss-gallery-run = Executar e mostrar

hss-gallery-run-title = Executar o código Lua deste modelo?

hss-gallery-run-text = Só execute "{ $title }" se você confiar na origem dele.

hss-gallery-no-karaoke = Este arquivo não tem linhas de karaokê

# The undo step of applying a template from the gallery
hss-gallery-step = Aplicar modelos de karaokê

hss-generated-remove = Remover efeito

hss-generated-undo = Desfazer

hss-change-line = Alterar só esta linha

# In the menu of a generated line: opens a window
hss-change-line-menu = Alterar só esta linha…

# { $line } is the number of the source line
hss-change-stays = Gerada a partir da linha { $line }. Sua edição é preservada quando as linhas são regeradas.

hss-change-text = Texto

hss-change-start = Início

hss-change-end = Fim

hss-change-layer = Camada

hss-change-style = Estilo

# The button that applies what was typed
hss-change-apply = Alterar

hss-change-leave-out = Omitir esta linha

# Undo step
hss-change-step-leave-out = Omitir uma linha gerada

hss-undo-this-change = Desfazer esta alteração

# Takes back every change the user made in single lines that this line makes, also the lines left out
hss-undo-its-changes = Desfazer alterações nas linhas geradas

hss-change-not-ready = Não alterado: as linhas geradas ainda não estão prontas. Tente novamente em instantes.

hss-change-moved = Não alterado: as linhas foram regeradas e este índice agora se refere a outra linha. Tente novamente.

hss-change-stale = Não alterado: a linha mudou. Reabra esta caixa de diálogo e tente novamente.

hss-change-no-place = Esta linha gerada não pode ser editada individualmente porque seu gerador não atribui chaves estáveis. Fixe-a primeiro.

# Changes the user made in single generated lines
hss-changes-left-out =
    { $count ->
        [0] 0 substituições em linhas geradas foram descartadas. Desfazer as restaura.
        [one] { $count } substituição em uma linha gerada foi descartada. Desfazer a restaura.
       *[other] { $count } substituições em linhas geradas foram descartadas. Desfazer as restaura.
    }

hss-edit-gradient = Editar gradiente…

hss-edit-layers = Editar camadas…

hss-edit-motion = Editar movimento…

hss-edit-graph = Editar grafo de nós…

hss-edit-template = Editar modelo…

hss-remove-gradient = Remover gradiente

hss-remove-layers = Remover camadas

hss-remove-frames = Remover quadros

hss-remove-motion = Remover movimento

hss-bar-ass-was-changed = { $ass } foi editado externamente. Regerar as linhas vai sobrescrever essas alterações.

hss-bar-bake-the-edits = Fixar as edições

hss-bar-make-them-again = Regerar…

hss-make-the-lines-again = Regerar linhas?

hss-changes-in-the-ass-are-lost = As alterações externas em { $ass } serão perdidas.

hss-make-them-again = Regerar

hss-baked-lines =
    { $count ->
        [0] 0 linhas fixadas
        [one] { $count } linha fixada
       *[other] { $count } linhas fixadas
    }

# Shown under “Baked 97 lines”
hss-baked-left =
    { $count ->
        [0] 0 origens continuaram geradas (ainda não prontas ou em um arquivo incluído).
        [one] { $count } origem continuou gerada (ainda não pronta ou em um arquivo incluído).
       *[other] { $count } origens continuaram geradas (ainda não prontas ou em um arquivo incluído).
    }

# Shown under “Baked 97 lines” after “Bake the edits”. { $ass } is the .ass file that was edited
hss-edits-left-in-includes =
    { $count ->
        [0] 0 origens em arquivos incluídos não foram fixadas. Edições externas às linhas delas em { $ass } serão perdidas ao recompilar.
        [one] { $count } origem em um arquivo incluído não foi fixada. Edições externas às linhas dela em { $ass } serão perdidas ao recompilar.
       *[other] { $count } origens em arquivos incluídos não foram fixadas. Edições externas às linhas delas em { $ass } serão perdidas ao recompilar.
    }

hss-hide-in-the-preview = Ocultar na prévia

hss-update-rules = Atualizar regras

hss-update-rules-title = Atualizar as regras?

hss-update-rules-text = As linhas geradas podem mudar ligeiramente. Você pode desfazer esta ação.

hss-generated-included = Não fixada: a linha { $line } vem de um arquivo incluído. Fixe-a naquele arquivo.

hss-generated-nothing = Nada alterado: a linha { $line } não tem linhas geradas.

hss-generated-nothing-to-bake = Nada alterado: este arquivo não tem linhas geradas.

hss-generated-not-ready = Não fixado: algumas linhas geradas ainda não estão prontas. Nada foi alterado.

hss-generated-read-only = Este arquivo é somente leitura.

hss-generated-no-seed = Nada alterado: não foi possível gerar uma semente aleatória.

hss-only-in-hss = Somente um arquivo .hss tem isto.

hss-generated-none = Este arquivo não tem geradores.

hss-generated-none-selected = As linhas selecionadas não têm geradores.

hss-rules-are-newest = Já está usando o nível de regras mais recente.

hss-edits-not-baked = Não foi possível fixar as edições

hss-file-and-ass-are-unchanged = O .hss e o .ass permanecem inalterados.
hss-bar-no-include = Arquivo incluído ausente { $file }; suas linhas e estilos foram omitidos.

hss-bar-include-unused = Não é possível usar o arquivo incluído { $file }; suas linhas e estilos foram omitidos. { $why }

hss-bar-find-file = Localizar arquivo…

hss-bar-remove-include = Remover deste arquivo

hss-include-not-changed = Nada foi alterado. { $why }

hss-include-must-be-inside = Arquivos incluídos precisam estar na pasta do projeto.

hss-include-stale = O documento mudou. Tente novamente.

# A line group of a .hss file whose lines aren't all next to each other
hss-problem-group-split = "{ $name }" está dividido.

# Brings the parts of a split line group together
hss-move-together = Reunir

hss-step-find-include = Localizar um arquivo incluído

hss-step-remove-include = Remover um arquivo incluído

hss-problem-unreadable = Não é possível ler este arquivo.

hss-problem-no-file = Arquivo não encontrado: { $file }.

hss-problem-full-path = { $file } é um caminho absoluto. Use um caminho relativo ao arquivo .hss.

hss-problem-outside = { $file } está fora da pasta do projeto e não será lido.

hss-problem-not-a-file = { $file } não é um arquivo.

hss-problem-includes-too-large = Arquivos incluídos demais ou grandes demais.

hss-problem-id-in-two-files = Id duplicado { $id } em { $first } e { $second }.

hss-bar-other-frames = Este vídeo tem { $now } quadros; as legendas foram temporizadas para { $was }.

hss-bar-other-rate = Este vídeo está em { $now } fps; as legendas foram temporizadas para { $was } fps.

hss-bar-other-length = Este vídeo dura { $now }; as legendas foram temporizadas para { $was }.

hss-bar-use-this-video = Usar este vídeo

hss-bar-open-another-video = Abrir outro vídeo…

hss-bar-local-video = { $file } está fora da pasta do projeto. Memorizado apenas localmente, sem salvar no arquivo .hss.

hss-bar-choose-another-video = Escolher outro vídeo…

hss-compile-warning = Aviso: { $text }

hss-compile-no-format = Não foi possível inferir o formato de { $file }. Passe --format.

hss-compile-only-for-ass = { $option } funciona apenas para ASS.

hss-compile-over-its-source = O caminho de saída coincide com um arquivo-fonte deste .hss; nada foi gravado. Escolha outro nome.

hss-compile-not-written = Não foi possível gravar o arquivo. Qualquer arquivo existente permanece inalterado.

hss-compile-names-no-video = Este bloco precisa dos tempos de quadro do vídeo. Defina "video: ep01.mkv" no cabeçalho do .hss ou exporte pelo HikariSub.

hss-compile-video-unread = Não foi possível ler { $video } para obter os tempos de quadro. Corrija o cabeçalho "video:" no .hss ou exporte pelo HikariSub.

hss-problem-cant-make-lines = Este tipo de bloco ainda não suporta geração de linhas.

hss-problem-lua-not-allowed = A execução de Lua ainda não é permitida para este arquivo.

hss-problem-lines-stopped = A geração de linhas foi cancelada.

hss-problem-no-frame-times = Exige tempos de quadro do vídeo. Abra o vídeo vinculado.

hss-problem-bad-field = O campo "{ $field }" está ausente ou inválido.

hss-problem-script = O script deste bloco falhou: { $text }

hss-problem-file-changed = { $file } mudou desde que este .hss foi salvo.

hss-problem-font-not-found = A fonte "{ $name }" não foi encontrada no arquivo, no vídeo nem no sistema; medida com uma fonte alternativa.

hss-problem-video-not-read = Não foi possível ler { $video }, portanto suas fontes anexadas não foram usadas. Corrija o cabeçalho "video:".

hss-effect-not-split = Não dividido em quadros

hss-effect-other-generator = Outro efeito ou grafo de nós já gera linhas aqui. Fixe-o ou remova-o primeiro.

hss-effect-not-a-line = Não é possível adicionar um efeito a blocos de karaokê, linhas incluídas ou cabeçalhos de grupo.

hss-effect-not-saved = O efeito não pode ser adicionado a este arquivo.

hss-slow-to-play =
    { $count ->
        [0] Lento para reproduzir: 0 linhas
        [one] Lento para reproduzir: { $count } linha
       *[other] Lento para reproduzir: { $count } linhas
    }

hss-slow-menu = Lento para reproduzir

hss-slow-detail = { $ms } ms/quadro (limite de { $budget } ms)

hss-slow-looking = Procurando configurações mais rápidas…

hss-slow-nothing-quicker = Nenhuma configuração deixa mais rápido

hss-slow-ignore = Não avisar sobre esta linha

hss-quicker-way = { $change }: economiza { $ms } ms/quadro

hss-quicker-strips = Faixas com { $to } de largura em vez de { $from }

hss-quicker-spacing = Linhas de máscara com espaçamento { $to } em vez de { $from }

hss-quicker-glows =
    { $to ->
        [0] 0 brilhos em vez de { $from }
        [one] { $to } brilho em vez de { $from }
       *[other] { $to } brilhos em vez de { $from }
    }

hss-quicker-shadow =
    { $to ->
        [0] Sombra em 0 etapas em vez de { $from }
        [one] Sombra em { $to } etapa em vez de { $from }
       *[other] Sombra em { $to } etapas em vez de { $from }
    }

hss-quicker-shadow-steps =
    { $to ->
        [0] Sombra em 0 etapas
        [one] Sombra em { $to } etapa
       *[other] Sombra em { $to } etapas
    }

hss-quicker-loop =
    { $to ->
        [0] O loop do modelo executa 0 vezes em vez de { $from } vezes
        [one] O loop do modelo executa uma vez em vez de { $from } vezes
       *[other] O loop do modelo executa { $to } vezes em vez de { $from } vezes
    }

hss-quicker-named-loop =
    { $to ->
        [0] O loop "{ $name }" executa 0 vezes em vez de { $from } vezes
        [one] O loop "{ $name }" executa uma vez em vez de { $from } vezes
       *[other] O loop "{ $name }" executa { $to } vezes em vez de { $from } vezes
    }

hss-quicker-copies =
    { $to ->
        [0] O nó "{ $node }" cria 0 cópias em vez de { $from }
        [one] O nó "{ $node }" cria { $to } cópia em vez de { $from }
       *[other] O nó "{ $node }" cria { $to } cópias em vez de { $from }
    }

hss-quicker-bar = Prévia: { $change } ({ $ms } ms/quadro, antes { $before } ms).

hss-quicker-bar-others =
    { $count ->
        [0] Também altera 0 outras linhas de origem.
        [one] Também altera { $count } outra linha de origem.
       *[other] Também altera { $count } outras linhas de origem.
    }

hss-quicker-use = Usar isto

hss-quicker-step = Tornar linhas mais rápidas para reproduzir

hss-quicker-stale = O documento mudou. Tente novamente.

hss-problem-row-and-column = Linha { $row }, coluna { $column }

hss-problem-in-line = na linha { $line }

hss-problem-before-line = antes da linha { $line }

hss-problem-after-line = depois da linha { $line }

hss-problem-include-has-error = { $file } tem um erro na linha { $row }, coluna { $column }.

hss-problem-file-unreadable = Não é possível ler { $file }.

hss-problem-id-missing = O id está ausente.

hss-problem-time-missing = O tempo está ausente.

hss-copy-effect = Copiar efeito

hss-paste-effect = Colar efeito

hss-effect-copied = Efeito da linha { $line } copiado

hss-no-effect-copied = Copie o efeito de uma linha primeiro

hss-effect-pasted =
    { $count ->
        [0] Efeito colado em 0 linhas
        [one] Efeito colado em { $count } linha
       *[other] Efeito colado em { $count } linhas
    }

hss-effect-not-pasted = Efeito não colado

hss-effect-replaced =
    { $count ->
        [0] Efeitos existentes substituídos em 0 linhas.
        [one] Efeito existente substituído em { $count } linha.
       *[other] Efeitos existentes substituídos em { $count } linhas.
    }

hss-effect-outside-track =
    { $count ->
        [0] Os dados de movimento não cobrem 0 linhas.
        [one] Os dados de movimento não cobrem { $count } linha.
       *[other] Os dados de movimento não cobrem { $count } linhas.
    }

hss-effect-unfit =
    { $count ->
        [0] 0 linhas incompatíveis ignoradas (efeitos se aplicam a linhas comuns; modelos, a karaokê).
        [one] { $count } linha incompatível ignorada (efeitos se aplicam a linhas comuns; modelos, a karaokê).
       *[other] { $count } linhas incompatíveis ignoradas (efeitos se aplicam a linhas comuns; modelos, a karaokê).
    }

hss-effect-is-there = Estas linhas já têm este efeito.
