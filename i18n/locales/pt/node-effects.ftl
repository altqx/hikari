node-effects-opens-node-effects-with-the = Abre efeitos de nós usando as linhas selecionadas como origem para um grafo de typesetting

node-effects-edits-this-file-s-node = Edita os efeitos de nós deste arquivo em uma tela, com pré-visualização no vídeo

node-effects-bypassed-passes-nothing-through = "{ $arg1 }" ignorado: não deixa passar nada

node-effects-bypassed-passes-through = "{ $arg1 }" ignorado: deixa passar { $arg2 }

node-effects-node-effects = Efeitos de nós

node-effects-minimap = Minimapa

node-effects-graph-8163805a = Grafo

node-effects-graph-6df83d14 = Grafo: { $arg1 }

node-effects-node = Nó

node-effects-source-lines = Linhas de origem

node-effects-undo = Desfazer

node-effects-select-the-lines-a-typesetting = Selecione as linhas para executar um grafo de typesetting.

# A node on the canvas for a screen reader: "Choose, palette: 1 of 1 inputs wired"
node-effects-of-inputs-wired = { $arg1 }, { $arg2 }: { $arg3 } de { $arg4 } entradas conectadas

node-effects-that-node-doesn-t-fit = Esse nó não pode ser inserido nesta conexão.

node-effects-add-node-cfb3ebda = Adicionar nó

# The graph's size in the Graph header: "12 nodes · 13 wires"
node-effects-1-node = 1 nó

# The node menu's heading when it acts on several nodes: "3 nodes"
node-effects-nodes-c6df613e =
    { $count ->
        [0] 0 nós
        [one] { $count } nó
       *[other] { $count } nós
    }

node-effects-1-wire = 1 conexão

node-effects-wires =
    { $count ->
        [0] 0 conexões
        [one] { $count } conexão
       *[other] { $count } conexões
    }

node-effects-fit-the-graph-in-view = Ajustar o grafo à exibição

# The canvas zoom: "100 %"
node-effects-text-b4cc66b3 = { $arg1 } %

# The title a new frame on the node graph gets
node-effects-frame = Moldura

node-effects-bypassed = Ignorado

node-effects-zoom-out = Diminuir zoom

node-effects-reset-to-100 = Redefinir para 100 %

node-effects-zoom-in = Aumentar zoom

# Details of the Lua trust bar: the id of the graph's Lua node, e.g. "In this graph, Lua code runs in the node “sweep”."
node-effects-in-this-graph-lua-code-8ac53922 = Neste grafo, código Lua é executado no nó "{ $arg1 }".

# Details of the Lua trust bar: the ids of the graph's Lua nodes, joined by ”, “ as in "the nodes “sweep”, “glow”."
node-effects-in-this-graph-lua-code-c723fa3c = Neste grafo, código Lua é executado nos nós "{ $arg1 }".

node-effects-applying-node-effect = Aplicando efeito de nós…

# While Apply runs: %1 the Lines done so far, %n all the Lines it runs on
node-effects-applying-node-effect-of-line =
    { $count ->
        [0] Aplicando efeito de nós · { $arg1 } de 0 linhas
        [one] Aplicando efeito de nós · { $arg1 } de { $count } linha
       *[other] Aplicando efeito de nós · { $arg1 } de { $count } linhas
    }

# While Apply runs: %1 the karaoke Lines done so far, %n all the karaoke Lines it runs on
node-effects-applying-node-effect-of-karaoke =
    { $count ->
        [0] Aplicando efeito de nós · { $arg1 } de 0 linhas de karaokê
        [one] Aplicando efeito de nós · { $arg1 } de { $count } linha de karaokê
       *[other] Aplicando efeito de nós · { $arg1 } de { $count } linhas de karaokê
    }

node-effects-stop = Parar

node-effects-has-a-problem = Tem um problema

node-effects-node-name = Nome do nó

node-effects-not-trusted = Não confiável

node-effects-1-more-output = Mais 1 saída

node-effects-more-outputs =
    { $count ->
        [0] Mais 0 saídas
        [one] Mais { $count } saída
       *[other] Mais { $count } saídas
    }

node-effects-fewer-outputs = Menos saídas

node-effects-insert-a-node-here-d7b7673c = Inserir um nó aqui

node-effects-this-file-has-no-node = Este arquivo ainda não tem efeitos de nós

node-effects-this-graph-can-t-be = Não é possível ler este grafo

node-effects-a-graph-turns-karaoke-lines = Um grafo gera novas linhas a partir de linhas de karaokê. Ele é salvo como linha de comentário, e as linhas geradas são marcadas como "fx" com o nome dele.

node-effects-a-graph-in-a-hss = Um grafo gera novas linhas a partir de linhas de karaokê e é salvo em seu próprio bloco. Suas linhas de karaokê ficam intactas, e as linhas geradas se atualizam automaticamente enquanto você edita.

node-effects-new-graph = Novo grafo

node-effects-from-a-preset = De uma predefinição

node-effects-from-the-library = Da biblioteca

node-effects-number = Número

node-effects-text-a933a209 = Texto

node-effects-colour = Cor

node-effects-alpha-47ae0306 = Alfa

node-effects-time-64d916b3 = Tempo

node-effects-point = Ponto

node-effects-tags = Tags

node-effects-drawing = Desenho

node-effects-yes-or-no = Sim ou não

node-effects-units = Unidades

node-effects-texture = Textura

# Under the levels field of Texture levels: how many levels it makes and how large each generated Line's drawing is
node-effects-texture-size =
    { $count ->
        [0] 0 níveis · { $kilobytes } KB por linha
        [one] { $count } nível · { $kilobytes } KB por linha
       *[other] { $count } níveis · { $kilobytes } KB por linha
    }

# Over the Add node list after a wire is dropped in empty space: "Nodes with a Tags input, for fade › tags"
node-effects-nodes-with-a-input-for = Nós com entrada de { $arg1 }, para { $arg2 } › { $arg3 }

node-effects-recently-added = Adicionados recentemente

node-effects-all = Todos

node-effects-maths = Matemática

node-effects-snippets-3f1ec35a = Trechos

node-effects-plugins = Plugins

node-effects-this-project = Este projeto

node-effects-yours = Seu

node-effects-snippets-cae914be = Trechos · { $arg1 }

# Over the Add node list when inserting into a wire: "Nodes that fit sweep › colour → pop › colour"
node-effects-nodes-that-fit = Nós compatíveis com { $arg1 } › { $arg2 } → { $arg3 } › { $arg4 }

# After a snippet's name in the Add node list, under a heading that already names its library
node-effects-snippet-108a97f0 = trecho

# After a snippet's name in the Add node list: "Yours · snippet"
node-effects-snippet-7f2dbff2 = { $arg1 } · trecho

# After a plugin node's name in the Add node list: "Tags · plugin Sparkle"
node-effects-plugin = { $arg1 } · plugin { $arg2 }

# After a node found only by its description in the Add node list: "Units · in its description"
node-effects-in-its-description = { $arg1 } · na descrição

node-effects-search-nodes-that-fit = Pesquisar nós compatíveis

node-effects-search-nodes-snippets-and-plugins = Pesquisar nós, trechos e plugins

node-effects-wired-from = Conectado de { $arg1 } › { $arg2 }

node-effects-inserts-between-and = Insere entre { $arg1 } › { $arg2 } e { $arg3 } › { $arg4 }

node-effects-result-s-tab-next-category =
    { $count ->
        [0] 0 resultados · Tab: próxima categoria
        [one] { $count } resultado · Tab: próxima categoria
       *[other] { $count } resultados · Tab: próxima categoria
    }

node-effects-adds-at-the-pointer = Adiciona na posição do cursor

node-effects-adds-at-the-centre = Adiciona no centro

node-effects-nodes-2843924b = Nós

node-effects-no-node-matches = Nenhum nó corresponde.

node-effects-no-node-fits-this-wire = Nenhum nó é compatível com esta conexão.

node-effects-move = mover

node-effects-add = adicionar

node-effects-add-and-keep-open = adicionar e manter aberto

node-effects-close-1793b949 = fechar

# A time a node effect took: %1 milliseconds
# ----------
# The preview's Lines and the run's time: "6 lines · 3.8 ms"
node-effects-ms-128e54c8 = { $arg1 } ms

node-effects-not-wired = Não conectado

node-effects-disconnect = Desconectar

node-effects-choose-a-colour = Escolher uma cor

node-effects-select-a-node-to-see = Selecione um nó para ver os campos dele.

node-effects-nodes-927e4992 =
    { $count ->
        [0] 0 nós { $arg1 }
        [one] { $count } nó { $arg1 }
       *[other] { $count } nós { $arg1 }
    }

node-effects-is-not-a-node-this = O HikariSub não reconhece o nó "{ $arg1 }". Ele pode ser de uma versão mais nova. Atualize o HikariSub ou exclua o nó; os campos e conexões dele ficam preservados até lá.

node-effects-drag-a-value-to-change = Arraste um valor para alterar · Shift para ajuste fino

node-effects-wired = Conectado

# The Node panel's heading for the values from the last preview run on a line
node-effects-on-line = Na linha { $arg1 }

node-effects-from-the-last-run-a = da última execução · { $arg1 } por linha

# An output's wires in the Node panel: "→ fade › tags, emit › tags"
node-effects-text-8288c105 = → { $arg1 }

node-effects-selection = Seleção

# A node's port in a heading: "pop › scale"
node-effects-text-0a130562 = { $arg1 } › { $arg2 }

node-effects-copy-a99274c1 = Copiar

node-effects-cut = Recortar

node-effects-disconnect-all = Desconectar tudo

node-effects-bypass = Ignorar

node-effects-collapse = Recolher

node-effects-group = Agrupar

node-effects-put-in-a-frame = Colocar em moldura

# Opens the user guide at the node's page: About “Transform”
node-effects-about = Sobre "{ $arg1 }"

node-effects-delete = Excluir

node-effects-add-node-3cc62b1b = Adicionar nó…

node-effects-paste = Colar

node-effects-select-all = Selecionar tudo

node-effects-add-a-frame = Adicionar moldura

node-effects-fit-the-graph = Ajustar grafo à tela

node-effects-zoom-to-100 = Zoom para 100 %

# A wire's menu heading: "sweep › colour → pop › colour"
node-effects-text-6294ebef = { $arg1 } → { $arg2 }

node-effects-insert-a-node-here-7c43d2c9 = Inserir nó aqui…

node-effects-add-a-reroute-point = Adicionar ponto de redirecionamento

# A port's menu heading: "pop › scale · Number"
node-effects-text-185ea33c = { $arg1 } · { $arg2 }

node-effects-connect-to = Conectar a…

node-effects-connect-from = Conectar de…

# Sets an input's field back to its default: "Reset to 100"
node-effects-reset-to = Redefinir para { $arg1 }

# A check row in an input's menu: edit the input's value on the node's card
node-effects-show-on-the-node = Mostrar no nó

node-effects-search-inputs = Pesquisar entradas

node-effects-search-outputs = Pesquisar saídas

node-effects-no-input-can-take-this = Nenhuma entrada compatível para esta saída.

node-effects-no-output-can-feed-this = Nenhuma saída compatível para esta entrada.

# Removes the frame but keeps the nodes in it
node-effects-delete-the-frame = Excluir moldura

node-effects-values-from-the-last-run = Selecione um único nó para inspecionar os valores da última execução.

node-effects-problems-266ce18e = Problemas

node-effects-name = Nome

node-effects-fields = Campos

node-effects-mixed = Misto

# Read out by screen readers for a Node panel field whose value isn't the node's default
node-effects-changed-from-the-default = Alterado em relação ao padrão

node-effects-reset-to-the-default = Redefinir para o padrão

# Under a Random node's seed: its numbers also depend on the graph's seed
node-effects-graph-seed = + semente do grafo { $arg1 }

# Selects and centres the node a wired input comes from
node-effects-go-to = Ir para "{ $arg1 }"

node-effects-default = Padrão

# The axis after a point's coordinate in the Node panel
node-effects-x = x

node-effects-y = y

node-effects-pick-on-the-video = Escolher no vídeo

node-effects-alpha-103424a1 = Alfa { $arg1 }

node-effects-time-a3f45c76 = Tempo { $arg1 }

node-effects-lua-code = Código Lua

node-effects-value-77936790 = Valor { $arg1 }

node-effects-remove-value = Remover valor { $arg1 }

node-effects-add-value = Adicionar valor

# A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
node-effects-at-least = Pelo menos { $arg1 }

# A field's range in the Node panel, and the refusal of a larger value: "At most 400"
node-effects-at-most = No máximo { $arg1 }

# A refused value in the Node panel: "Between 10 and 400"
node-effects-between-and = Entre { $arg1 } e { $arg2 }

# A unit after a number in the Node panel: pixels
node-effects-px = px

# A unit after a karaoke time in the Node panel: centiseconds
node-effects-cs = cs

# The unit after a time in the Node panel: milliseconds
node-effects-ms-22ac97cf = ms

# Placeholder in Move's optional Lua path expression field
node-effects-lua-e-g-u-x = Lua, ex.: u.x + t * 80, u.y

node-effects-enter-a-number = Digite um número

node-effects-enter-a-whole-number = Digite um número inteiro

node-effects-enter-alpha-values-0-255 = Digite valores alfa de 0–255 e tempos em ms

node-effects-enter-x-and-y-as = Digite X e Y como números

node-effects-enter-a-colour-as-rrggbb = Digite uma cor no formato #RRGGBB

# A refused path list in the Node panel's Move node
node-effects-enter-at-least-two-points = Digite pelo menos dois pontos como x1, y1, x2, y2…

# Approximate smoothing window in video frames beside Audio peaks' Smoothing field: "≈ 2 frames"
node-effects-frame-s =
    { $count ->
        [0] ≈ 0 quadros
        [one] ≈ { $count } quadro
       *[other] ≈ { $count } quadros
    }

node-effects-enter-a-name = Digite um nome

node-effects-use-only-letters-digits-and = Use apenas letras, dígitos, _ e -

# A refused node name: “fade” is the name another node has
node-effects-another-node-is-called = Outro nó já se chama "{ $arg1 }".

node-effects-new-seed = Nova semente

node-effects-x-position = Posição X

node-effects-y-position = Posição Y

node-effects-outputs = Saídas

node-effects-not-run-the-graph-has = Não executado: o grafo tem problemas.

node-effects-not-run-the-file-s = Não executado: o código Lua do arquivo não é confiável.

node-effects-no-values-this-node-didn = Sem valores: este nó não executou na linha.

# A node's timing beside "On line 46": "from the last run · 0.3 ms a line"; an Emit says how many lines it wrote
node-effects-wrote-lines-in-on-the =
    { $count ->
        [0] Gerou 0 linhas em { $arg1 } na última execução
        [one] Gerou { $count } linha em { $arg1 } na última execução
       *[other] Gerou { $count } linhas em { $arg1 } na última execução
    }

node-effects-1-line = 1 linha

node-effects-lines =
    { $count ->
        [0] 0 linhas
        [one] { $count } linha
       *[other] { $count } linhas
    }

node-effects-preview-on-the-video = Pré-visualizar no vídeo

node-effects-loop-the-line = Repetir a linha em loop

node-effects-preview = Pré-visualização

node-effects-preview-on-line = Pré-visualização na linha { $arg1 }

# Writes the PlayRes the preview uses into a file that has none; %1×%2 is the size
node-effects-set-to = Definir para { $arg1 }×{ $arg2 }

node-effects-kept-from-the-last-run = Mantido da última execução bem-sucedida

node-effects-no-lines-to-preview-on = Nenhuma linha para pré-visualizar. Selecione linhas na grade e escolha Legendas › Grafo de typesetting… para começar.

node-effects-no-karaoke-line-of-this = Nenhuma linha de karaokê corresponde ao estilo deste grafo para pré-visualizar.

node-effects-nothing-runs-until-you-trust = Nada é executado até você confiar no código Lua deste arquivo. Escolha Pré-visualização acima para permitir.

node-effects-no-preview-the-graph-has = Sem pré-visualização: o grafo tem problemas.

node-effects-the-graph-writes-no-lines = Este grafo não produz saída para a linha { $arg1 }.

# Which karaoke lines the graph applies to: "24 karaoke lines, Default" or "24 karaoke lines, all styles"
node-effects-1-karaoke-line = 1 linha de karaokê

node-effects-karaoke-lines =
    { $count ->
        [0] 0 linhas de karaokê
        [one] { $count } linha de karaokê
       *[other] { $count } linhas de karaokê
    }

node-effects-all-styles-3d46a9d8 = todos os estilos

node-effects-chosen-line-s =
    { $count ->
        [0] 0 linhas escolhidas
        [one] { $count } linha escolhida
       *[other] { $count } linhas escolhidas
    }

# References the file keeps to chosen Lines that match no Line any more
node-effects-chosen-line-s-weren-t =
    { $count ->
        [0] 0 linhas escolhidas não foram encontradas
        [one] { $count } linha escolhida não foi encontrada
       *[other] { $count } linhas escolhidas não foram encontradas
    }

# Chosen Lines that a gradient, layers, frames or motion of the .hss already makes Lines from
node-effects-chosen-lines-with-an-effect =
    { $count ->
        [0] 0 linhas escolhidas já têm efeito ou movimento e serão ignoradas
        [one] { $count } linha escolhida já tem efeito ou movimento e será ignorada
       *[other] { $count } linhas escolhidas já têm efeito ou movimento e serão ignoradas
    }

node-effects-text-actor-or-time = Texto, ator ou tempo

node-effects-chosen = Escolhidas

node-effects-show = Mostrar

# Ticks every Line of the Style the list shows, such as "Choose all Sign"
node-effects-choose-all-766aaa84 = Escolher todas

node-effects-choose-all-8a2a5b8c = Escolher todas de { $arg1 }

node-effects-clear = Limpar

node-effects-use-the-grid-s-selection = Usar a seleção da grade

node-effects-1-selected-line = 1 linha selecionada

node-effects-selected-lines =
    { $count ->
        [0] 0 linhas selecionadas
        [one] { $count } linha selecionada
       *[other] { $count } linhas selecionadas
    }

node-effects-line-e77fc286 = Linha { $arg1 }, { $arg2 }

node-effects-line-1024d166 = Linha { $arg1 }

node-effects-pick-or-add-a-graph = Escolha ou crie um grafo para ver as linhas de karaokê alvo.

node-effects-no-graph = Nenhum grafo

node-effects-style = Estilo

node-effects-all-styles-47cacef4 = Todos os estilos

node-effects-seed = Semente

node-effects-no-problems = Nenhum problema

node-effects-1-problem = 1 problema

node-effects-problems-0b2e6b50 =
    { $count ->
        [0] 0 problemas
        [one] { $count } problema
       *[other] { $count } problemas
    }

node-effects-apply-stopped-with-a-problem = A aplicação parou por causa de um problema. Nada foi alterado.

# After Apply: %n the Lines written, %1 the karaoke Lines they came from, %2 the run's time
node-effects-applied-lines-from-in =
    { $count ->
        [0] Aplicado: 0 linhas de { $arg1 } em { $arg2 }
        [one] Aplicado: { $count } linha de { $arg1 } em { $arg2 }
       *[other] Aplicado: { $count } linhas de { $arg1 } em { $arg2 }
    }

node-effects-apply = Aplicar

node-effects-apply-to-every-karaoke-line = Aplicar a todas as linhas de karaokê

node-effects-apply-options = Opções de aplicação

node-effects-leave-node-effects = Sair dos efeitos de nós

node-effects-this-graph-was-saved-by = Este grafo foi salvo por uma versão mais nova do HikariSub e aberto como somente leitura. Atualize o HikariSub para editá-lo.

node-effects-rename-194fe08b = Renomear…

node-effects-duplicate = Duplicar

node-effects-save-to-the-library = Salvar na biblioteca

node-effects-replace-in-this-project-s = Substituir "{ $arg1 }" na biblioteca deste projeto?

node-effects-replace-in-your-library = Substituir "{ $arg1 }" na sua biblioteca?

node-effects-replace = Substituir

# Opens Source lines; %n is how many Lines the graph runs on
node-effects-sources-chosen-line-s =
    { $count ->
        [0] Origens: 0 linhas escolhidas
        [one] Origens: { $count } linha escolhida
       *[other] Origens: { $count } linhas escolhidas
    }

node-effects-the-file-changed-while-applying = O arquivo mudou durante a aplicação. Nada foi gravado.

node-effects-apply-again = Aplicar novamente

node-effects-apply-to-the-chosen-lines = Aplicar às linhas escolhidas

node-effects-dismiss = Fechar

node-effects-keeps-a-copy-of-this = Salva uma cópia na sua pasta do usuário para reutilizar em outros arquivos.

node-effects-keeps-a-copy-in-the = Salva uma cópia na pasta .hikari do projeto para compartilhar com quem abrir o projeto.

node-effects-export-as-template-lines = Exportar como linhas de modelo

node-effects-adds-template-lines-after-the = Adiciona linhas de modelo de karaokê após a linha do grafo que reproduzem este efeito no Aegisub.

node-effects-delete-graph = Excluir grafo

node-effects-removes-the-graph-line-and = Exclui a linha do grafo e as linhas geradas por ele. Você pode desfazer esta ação.

node-effects-removes-the-graph-and-its-lines = Exclui o grafo e as linhas geradas por ele. Você pode desfazer esta ação.

node-effects-runs-on-every-karaoke-line = Executa em todas as linhas de karaokê com o estilo deste grafo, selecionadas ou não.

node-effects-apply-to-the-selected-lines = Aplicar às linhas selecionadas

# Heads the node effects' problems list; %n is how many problems the graph has
node-effects-problem-s-apply-waits-until =
    { $count ->
        [0] 0 problemas · Aplicar aguarda a correção
        [one] { $count } problema · Aplicar aguarda a correção
       *[other] { $count } problemas · Aplicar aguarda a correção
    }

# Heads the node effects' problems list when there are only non-blocking warnings; %n is how many
node-effects-problem-s =
    { $count ->
        [0] 0 problemas
        [one] { $count } problema
       *[other] { $count } problemas
    }

node-effects-more-options = Mais opções

node-effects-only-the-lines-selected-in = Gera novamente apenas as linhas selecionadas em Linhas de origem. As outras linhas mantêm sua saída.

node-effects-select-lines-in-source-lines = Selecione linhas em "Linhas de origem" primeiro.

node-effects-select-karaoke-lines-in-source = Selecione linhas de karaokê em "Linhas de origem" primeiro.

node-effects-apply-to-the-line-at = Aplicar à linha na posição atual

node-effects-these-nodes-have-no-form = Estes nós não têm equivalente em um modelo de karaokê, então o grafo não pode ser exportado:

node-effects-graph-name = Nome do grafo

node-effects-cancel = Cancelar

node-effects-rename-6e69cb43 = Renomear

# Tooltip on the video preview badge; %1 is the bound key, such as ""
node-effects-compare-with-the-source-e7ec67de = Comparar com a origem ({ $arg1 })

node-effects-compare-with-the-source-d5cd1eb2 = Comparar com a origem

node-effects-source = Origem

# Over the video while comparing with the source: %1 is "Source", %2 is the line number
node-effects-line-e6f3ab74 = { $arg1 } · linha { $arg2 }

# Over the video: the node effects' preview has no source line chosen, or none at the playhead; %1 is "Preview"
node-effects-no-source-line-here = { $arg1 } · nenhuma linha de origem aqui

# Over the video: the node effects' preview waits until the file's Lua is trusted; %1 is "Preview"
node-effects-off-until-you-trust-this = { $arg1 } desativada até você confiar neste arquivo

# Over the video: the graph has problems and no earlier run worked; %1 is "Preview"
node-effects-fix-the-problems-to-see = { $arg1 } · corrija os problemas para ver

# Over the video: the file has no PlayRes, and Apply writes this size with the lines; %1 is "Preview", %2×%3 the size
node-effects-no-script-resolution-apply-sets = { $arg1 } · sem resolução do script · Aplicar define { $arg2 }×{ $arg3 }

# Over the video: %1 is "Preview", then the node effects' preview of Line %2, %3 "not applied" or "last run that worked"
node-effects-line-570a0075 = { $arg1 } · linha { $arg2 } · { $arg3 }

node-effects-last-run-that-worked = última execução bem-sucedida

node-effects-not-applied = não aplicado

# In a .hss file, where a graph has no Apply: its lines follow every edit
node-effects-applied-as-you-edit = aplicado ao editar

node-effects-yes = sim

node-effects-no = não

node-effects-value-e1c81c0d = Valor

node-effects-there-is-no-graph-to = Não há nenhum grafo para conectar.

node-effects-a-can-t-connect-to = { $arg1 } não pode se conectar a uma entrada do tipo { $arg2 }.

node-effects-a-node-can-t-take = Um nó não pode receber sua própria saída.

node-effects-that-port-doesn-t-exist = Essa porta não existe.

node-effects-that-wire-would-make-a = Essa conexão criaria um ciclo.

node-effects-gradient-strips = Faixas de gradiente

node-effects-each-line-cut-into-eight = Corta cada linha em oito faixas com gradiente do rosa ao azul.

node-effects-ring-of-copies = Anel de cópias

node-effects-eight-copies-of-each-syllable = Posiciona oito cópias rotacionadas de cada sílaba em anel enquanto ela é cantada.

node-effects-particle-burst = Explosão de partículas

node-effects-twelve-copies-of-each-syllable = Espalha doze cópias de cada sílaba para fora em direções aleatórias enquanto desaparecem.

node-effects-audio-pulse = Pulso de áudio

node-effects-each-syllable-grows-with-how = Aumenta cada sílaba conforme o volume do áudio enquanto ela é cantada. Requer áudio aberto.

node-effects-highlight-flashes = Clarões de destaque

node-effects-an-outline-flashes-on-each = Pisca um contorno em cada sílaba a cada destaque, como o modificador multi do gerador de modelos.

node-effects-paint-and-cloud = Pintura e nuvem

node-effects-syllables-marked-paint-fill-from = Sílabas marcadas com {"{"}\-paint{"}"} preenchem de vermelho para branco, as marcadas com {"{"}\-cloud{"}"} sobem com desfoque, e o restante fica parado.

node-effects-shake = Tremor

node-effects-one-line-per-frame-step = Cria uma linha por passo de quadro, deslocada aleatoriamente dentro da amplitude escolhida.

node-effects-typewriter = Máquina de escrever

node-effects-each-character-appears-after-the = Revela cada caractere um a um (por grupo de grafema) até o fim da linha.

node-effects-fade-by-letter = Esmaecimento por letra

node-effects-each-character-fades-in-after = Faz cada caractere surgir gradualmente um após o outro.

node-effects-wobble = Onda

node-effects-the-characters-rise-and-fall = Move os caracteres para cima e para baixo em onda, uma linha por caractere e passo de quadro.

node-effects-bounce = Quique

node-effects-each-character-jumps-up-after = Faz cada caractere saltar em sequência e pousar suavemente, como myaa.Bounce.

node-effects-focus-lines = Linhas de foco

node-effects-spikes-at-random-angles-around = Desenha pontas em ângulos aleatórios ao redor da linha, redesenhadas a cada passo de quadro.

node-effects-grain = Granulação

node-effects-random-characters-in-the-grain = Sobrepõe caracteres aleatórios em duas cores na fonte Grain sobre cada letra. Requer a fonte Grain.

node-effects-chromatic-aberration = Aberração cromática

node-effects-two-coloured-copies-offset-either = Coloca duas cópias coloridas deslocadas uma de cada lado atrás da linha.

node-effects-random-move = Movimento aleatório

node-effects-the-line-moves-from-its = Move a linha até um ponto aleatório dentro da distância escolhida.

node-effects-karaoke-to-alpha = Karaokê para alfa

node-effects-each-syllable-appears-at-its = Revela cada sílaba no seu tempo de karaokê e a mantém visível até o fim da linha.

node-effects-deleted-node-s =
    { $count ->
        [0] 0 nós excluídos
        [one] { $count } nó excluído
       *[other] { $count } nós excluídos
    }

node-effects-a-graph-name-can-t = O nome do grafo não pode ficar vazio, começar ou terminar com espaço, terminar com ponto ou conter "karaoke", vírgula, aspas duplas, caracteres de controle ou / \ : * ? < > |.

node-effects-another-graph-in-this-file = Outro grafo neste arquivo já tem esse nome.

node-effects-copy-dbdb9455 = Cópia de { $arg1 }

# Shown in the Node effects mode bar after exporting a graph containing a Build node; %n is the number of template lines added
node-effects-exported-template-line-s-text =
    { $count ->
        [0] 0 linhas de modelo exportadas. O texto é medido com as fontes do HikariSub; no Aegisub, as partes podem ficar ligeiramente deslocadas.
        [one] { $count } linha de modelo exportada. O texto é medido com as fontes do HikariSub; no Aegisub, as partes podem ficar ligeiramente deslocadas.
       *[other] { $count } linhas de modelo exportadas. O texto é medido com as fontes do HikariSub; no Aegisub, as partes podem ficar ligeiramente deslocadas.
    }

node-effects-deleted = "{ $arg1 }" excluído

node-effects-deleted-and-its-line-s =
    { $count ->
        [0] "{ $arg1 }" e suas 0 linhas excluídos
        [one] "{ $arg1 }" e sua { $count } linha excluídos
       *[other] "{ $arg1 }" e suas { $count } linhas excluídos
    }

node-effects-karaok-templates = Modelos karaOK

node-effects-uses-karaok-template-syntax-runs = Usa a sintaxe de modelos karaOK. Funciona no HikariSub; no Aegisub requer o gerador de modelos karaOK.

node-effects-aegisub-3-2-2-templates = Modelos do Aegisub 3.2.2

node-effects-text-outlines = Contornos de texto

node-effects-each-syllable-is-drawn-as = Converte cada sílaba em um contorno vetorial vazado que engrossa enquanto ela é cantada.

node-effects-striped-letters = Letras listradas

node-effects-each-syllable-s-letters-are = Fatia as letras de cada sílaba em listras horizontais finas que surgem gradualmente enquanto ela é cantada.

node-effects-noise-fill = Preenchimento com ruído

node-effects-noise-fill-summary = Preenche o texto de cada linha com ruído suave em quatro tons de azul a branco, uma linha por tom.

node-effects-striped-text = Texto listrado

node-effects-striped-text-summary = Preenche o texto de cada linha com listras inclinadas em duas cores, uma linha por cor.

node-effects-for-karaoke-lines = Para linhas de karaokê

node-effects-for-selected-lines = Para linhas selecionadas

node-effects-step-down = Diminuir passo

node-effects-step-up = Aumentar passo

node-effects-manage-library-db06d733 = Gerenciar biblioteca…

node-effects-manage-library-af352ef4 = Gerenciar biblioteca

node-effects-delete-from-the-library-83750e71 = Excluir da biblioteca

node-effects-delete-from-the-library-691a8b98 = Excluir "{ $arg1 }" da biblioteca?

node-effects-files-that-use-it-keep = Os arquivos que o utilizam mantêm sua própria cópia.

node-effects-this-project-already-has-rename = Este projeto já tem "{ $arg1 }". Renomeie um deles antes de mover.

node-effects-yours-already-has-rename-one = Sua biblioteca já tem "{ $arg1 }". Renomeie um deles antes de mover.

node-effects-saved-graphs = Grafos salvos

node-effects-move-to-yours = Mover para o seu

node-effects-move-to-project = Mover para o projeto

node-effects-close-6ea9454a = Fechar

node-effects-saved-to-this-project-s = Salvo na biblioteca deste projeto

node-effects-saved-to-your-library = Salvo na sua biblioteca

node-effects-couldn-t-save-to-the = Não foi possível salvar "{ $arg1 }" na biblioteca.

node-effects-couldn-t-move = Não foi possível mover "{ $arg1 }".

node-effects-another-graph-in-this-library = Outro grafo nesta biblioteca já tem esse nome.

node-effects-saved-in-this-project-s =
    { $count ->
        [0] Salvo na biblioteca deste projeto. Insere 0 nós como um grupo.
        [one] Salvo na biblioteca deste projeto. Insere { $count } nó como um grupo.
       *[other] Salvo na biblioteca deste projeto. Insere { $count } nós como um grupo.
    }

node-effects-saved-in-your-library-its =
    { $count ->
        [0] Salvo na sua biblioteca. Insere 0 nós como um grupo.
        [one] Salvo na sua biblioteca. Insere { $count } nó como um grupo.
       *[other] Salvo na sua biblioteca. Insere { $count } nós como um grupo.
    }

# %1 is the plugin's name
node-effects-from-the-plugin-its-node =
    { $count ->
        [0] Do plugin { $arg1 }. Insere 0 nós como um grupo.
        [one] Do plugin { $arg1 }. Insere { $count } nó como um grupo.
       *[other] Do plugin { $arg1 }. Insere { $count } nós como um grupo.
    }

node-effects-frame-title = Título da moldura

node-effects-tag = Tag { $arg1 }

node-effects-show-as-input = Mostrar como entrada

node-effects-remove-tag = Remover tag { $arg1 }

node-effects-left = Esquerda

node-effects-top = Superior

node-effects-right = Direita

node-effects-bottom = Inferior

node-effects-drawing-commands = Comandos de desenho

node-effects-add-a-tag = Adicionar uma tag

node-effects-lua-nodes-run-without-a-complete = Nós Lua executam sem isolamento completo neste sistema: { $arg1 }

node-effects-image-cannot-export = Não é possível exportar para linhas de modelo: o gerador de modelos não consegue ler arquivos de imagem.
