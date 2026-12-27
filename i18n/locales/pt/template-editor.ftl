template-editor-template-editor = Editor de modelos

# A time a template took: %1 milliseconds
template-editor-ms = { $arg1 } ms

# A time a template took: %1 seconds
template-editor-s = { $arg1 } s

template-editor-preview-on-the-video = Prévia no vídeo

template-editor-the-karaoke-templater-runs-on = Executa em um arquivo de legendas aberto assim que o gerador de modelos de karaokê integrado carregar.

template-editor-new = Novo

template-editor-delete = Excluir modelo

template-editor-line-baa1bbac = Linha { $arg1 }, { $arg2 }

template-editor-apply-templates = Aplicar modelos

template-editor-in-this-file-1-template = Neste arquivo, 1 modelo executa código Lua.

# Details of the Lua trust bar over the Template editor: "In this file, 3 templates run Lua code."
template-editor-in-this-file-templates-run = Neste arquivo, { $arg1 } modelos executam código Lua.

# While the templates are applied: %1 how far the run is, in percent
template-editor-applying-templates-bdfe0949 = Aplicando modelos · { $arg1 }%

template-editor-applying-templates-cd254d64 = Aplicando modelos…

template-editor-stop = Parar

template-editor-show-the-line = Mostrar a linha

template-editor-details = Detalhes

template-editor-no-templates-in-this-file = Nenhum modelo neste arquivo

template-editor-new-template = Novo modelo

template-editor-from-a-preset-5e9ce4ba = De uma predefinição…

template-editor-templates-turn-karaoke-lines-into = Os modelos geram linhas de efeito a partir das linhas de karaokê quando aplicados.

template-editor-templates-make-effect-lines-live = Os modelos geram linhas de efeito a partir das linhas de karaokê e atualizam automaticamente.

template-editor-problem = Problema

template-editor-line-bd5a424b = Linha { $arg1 }

template-editor-effect = Efeito

template-editor-choose-what-the-template-runs = Escolha para que o modelo será executado

template-editor-style = Estilo

template-editor-layer = Camada

template-editor-template-text = Texto do modelo

template-editor-in = { $arg1 }, em { $arg2 }: { $arg3 }

template-editor-inserts-a-variable = insere uma variável,

template-editor-starts-a-lua-expression-both = inicia uma expressão Lua. Ambos abrem uma lista do que se encaixa.

template-editor-preview = Prévia

template-editor-kept-from-the-last-run = Da última execução bem-sucedida

template-editor-no-templates-yet-add-one = Ainda não há modelos. Adicione um em Novo para ver a prévia aqui.

template-editor-these-templates-made-the-active = Esta linha foi gerada sem uma linha de karaokê de origem. Aplique os modelos ao arquivo inteiro para ver a prévia.

# The preview's column: the Line's layer
template-editor-l = C

template-editor-start = Início

template-editor-end = Fim

template-editor-text-4c8f9839 = Texto

template-editor-apply-is-off-while-a = Corrija os erros de modelo antes de aplicar.

# After an Apply with problems: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines")
template-editor-applied-with-problems-lines-from =
    { $count ->
        [0] Aplicado com problemas: 0 linhas de { $arg1 } (veja o registro). Desfazer remove tudo em uma etapa.
        [one] Aplicado com problemas: { $count } linha de { $arg1 } (veja o registro). Desfazer remove em uma etapa.
       *[other] Aplicado com problemas: { $count } linhas de { $arg1 } (veja o registro). Desfazer remove tudo em uma etapa.
    }

# After Apply: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines"), %2 the run's time
template-editor-applied-lines-from-in-s =
    { $count ->
        [0] Aplicado: 0 linhas de { $arg1 } em { $arg2 } s. Desfazer remove tudo em uma etapa.
        [one] Aplicado: { $count } linha de { $arg1 } em { $arg2 } s. Desfazer remove em uma etapa.
       *[other] Aplicado: { $count } linhas de { $arg1 } em { $arg2 } s. Desfazer remove tudo em uma etapa.
    }

template-editor-changes-not-applied = Alterações não aplicadas

template-editor-template-for-each-syllable = Modelo para cada sílaba

template-editor-template-for-each-character = Modelo para cada caractere

template-editor-template-for-each-furigana-syllable = Modelo para cada sílaba de furigana

template-editor-code-run-once = Código executado uma vez

template-editor-code-for-each-syllable = Código para cada sílaba

template-editor-code-for-each-furigana-syllable = Código para cada sílaba de furigana

template-editor-from-a-preset-078db356 = De uma predefinição

template-editor-1-line = 1 linha

template-editor-lines =
    { $count ->
        [0] 0 linhas
        [one] { $count } linha
       *[other] { $count } linhas
    }

template-editor-loop-the-line = Repetir a linha em loop

# The Template editor's counts: "2 template lines · 1 code line · 18 karaoke lines"
template-editor-1-template-line = 1 linha de modelo

template-editor-template-lines =
    { $count ->
        [0] 0 linhas de modelo
        [one] { $count } linha de modelo
       *[other] { $count } linhas de modelo
    }

template-editor-1-code-line = 1 linha de código

template-editor-code-lines =
    { $count ->
        [0] 0 linhas de código
        [one] { $count } linha de código
       *[other] { $count } linhas de código
    }

template-editor-1-karaoke-line = 1 linha de karaokê

template-editor-karaoke-lines =
    { $count ->
        [0] 0 linhas de karaokê
        [one] { $count } linha de karaokê
       *[other] { $count } linhas de karaokê
    }

template-editor-code-line = Linha de código: { $arg1 }

template-editor-template-line = Linha de modelo: { $arg1 }

template-editor-preview-on-line = Prévia na linha { $arg1 }

template-editor-select-a-karaoke-line-to = Selecione uma linha de karaokê para ver a prévia dos modelos nela.

template-editor-running-the-templates-on-line = Executando os modelos na linha { $arg1 }…

template-editor-no-preview-of-line-the = Não é possível ver a prévia da linha { $arg1 }: um modelo falhou.

template-editor-line-changed-since-the-last = A linha { $arg1 } mudou desde a última aplicação; as linhas geradas estão desatualizadas.

template-editor-template-lines-changed-since-the =
    { $count ->
        [0] 0 linhas de modelo mudaram desde a última aplicação; as linhas geradas estão desatualizadas.
        [one] { $count } linha de modelo mudou desde a última aplicação; as linhas geradas estão desatualizadas.
       *[other] { $count } linhas de modelo mudaram desde a última aplicação; as linhas geradas estão desatualizadas.
    }

template-editor-apply-to-every-karaoke-line = Aplicar a todas as linhas de karaokê

template-editor-apply-to-the-selected-lines = Aplicar às linhas selecionadas

template-editor-template-for-each-line = Modelo para cada linha

template-editor-template-before-each-line = Modelo antes de cada linha

template-editor-code-for-each-line = Código para cada linha

template-editor-uses-karaok-template-syntax-switch = Usa a sintaxe de modelos do karaOK. Mude a linguagem de modelo para karaOK para usá-lo.

template-editor-nothing-runs-until-you-trust = O código Lua não executa até você confiar neste arquivo. Escolha Prévia na barra acima.

template-editor-the-new-line-goes-above = Inserida acima da primeira linha de karaokê usando o estilo dela.

template-editor-the-new-template-goes-last = Adicionado após os modelos existentes usando o estilo da primeira linha de karaokê.

template-editor-once = Uma vez

template-editor-line-15bb50bf = Linha

template-editor-syllable = Sílaba

template-editor-furigana-syllable = Sílaba de furigana

template-editor-line-before-its-syllables = Linha, antes das sílabas

template-editor-character = Caractere

template-editor-skip-blank-syllables = Pular sílabas em branco

template-editor-every-style-not-only = Todos os estilos, não só { $arg1 }

template-editor-repeat = Repetir

template-editor-keep-the-line-s-override = Manter as tags da linha

template-editor-the-effect-text-keeps-the = Grava a sintaxe padrão de modelo no campo de efeito.

# The variables list's title: their values on the current Line's first syllable
template-editor-syllable-variables-values-for-line = Variáveis de sílaba · valores para linha { $arg1 }, sílaba 1

template-editor-only-syllables-marked-with-an = Apenas sílabas marcadas com efeito

template-editor-no-text-tags-only = Sem texto, apenas tags

template-editor-runs-for-each = Executa para cada

template-editor-modifiers = Modificadores

template-editor-template-functions = Funções de modelo

template-editor-syllable-variables = Variáveis de sílaba

template-editor-choose = escolher ·

template-editor-enter = Enter

template-editor-insert = inserir ·

template-editor-esc = Esc

template-editor-close = fechar

# Over the video: the Template editor's preview of Line %1, %2 "not applied" or "last run that worked"
template-editor-preview-line = Prévia · linha { $arg1 } · { $arg2 }

template-editor-last-run-that-worked = última execução bem-sucedida

template-editor-not-applied = não aplicado

template-editor-classic-fill = Preenchimento clássico

template-editor-staggered-fade = Fade escalonado

template-editor-syllables-fade-in-one-after = As sílabas surgem em sequência, destacam-se ao serem cantadas e desaparecem juntas.

template-editor-colour-sweep = Varredura de cor

template-editor-a-second-colour-wipes-across = Uma segunda cor percorre cada sílaba da esquerda para a direita enquanto é cantada.

template-editor-scale-pop = Pulso de escala

template-editor-each-syllable-swells-as-it = Cada sílaba aumenta de tamanho ao ser cantada e depois volta ao tamanho normal na cor cantada.

template-editor-bounce = Quique

template-editor-each-syllable-hops-up-and = Cada sílaba salta para cima e para baixo ao ser cantada.

template-editor-glow = Brilho

template-editor-a-soft-halo-flares-behind = Um halo suave acende atrás de cada sílaba ao ser cantada e depois esmaece.

template-editor-sparkles = Faíscas

template-editor-small-sparks-scatter-from-each = Pequenas faíscas se espalham de cada sílaba ao ser cantada.

template-editor-echo = Eco

template-editor-a-copy-of-each-syllable = Uma cópia de cada sílaba se expande e desaparece ao ser cantada.

template-editor-falling-letters = Letras caindo

template-editor-letters-drop-into-place-one = As letras caem no lugar uma a uma e depois acendem sílaba por sílaba.

template-editor-colour-per-line = Cor por linha

# Template variables' descriptions in the template editor's list (karaoke templater docs)
template-editor-syllable-start-from-the-line = início da sílaba, a partir do início da linha (ms)

template-editor-syllable-end-from-the-line = fim da sílaba, a partir do início da linha (ms)

template-editor-middle-of-the-syllable-from = meio da sílaba, a partir do início da linha (ms)

template-editor-number-of-the-syllable-in = número da sílaba na linha, a partir de 1 (0: o texto antes do primeiro \k)

template-editor-the-line-s-layer = camada da linha

template-editor-middle-of-the-line-from = meio da linha, a partir do início do vídeo (ms)

template-editor-the-line-s-style = estilo da linha

template-editor-the-line-s-actor = ator da linha

template-editor-number-of-syllables-in-the = número de sílabas na linha

template-editor-index-of-the-line-in = índice da linha no arquivo, incluindo entradas anteriores de Script Info e Style

template-editor-x-of-the-line-s-f443a2eb = x da borda esquerda da linha (px)

template-editor-x-of-the-line-s-f59bd641 = x do centro da linha (px)

template-editor-x-of-the-line-s-007b8aff = x da borda direita da linha (px)

template-editor-width-of-the-line-px = largura da linha (px)

template-editor-y-of-the-line-s-0ad5f982 = y do topo da linha (px)

template-editor-y-of-the-line-s-efa9ac1c = y do meio da linha (px)

template-editor-y-of-the-line-s-3fc78a24 = y da base da linha (px)

template-editor-height-of-the-line-px = altura da linha (px)

template-editor-skdur-the-line-s-duration = skdur; duração da linha em centissegundos em um modelo pré-linha

template-editor-smid-from-the-line-s = smid, do início da linha; lmid, do início do vídeo, em um modelo pré-linha (ms)

template-editor-sets-the-generated-line-s-d90394db = define o tempo da linha gerada, conforme o modo

template-editor-sets-the-generated-line-s-86620c25 = define a camada da linha gerada

template-editor-sets-the-generated-line-s-601924ce = define o estilo da linha gerada

template-editor-the-line-being-generated = a linha que está sendo gerada

template-editor-the-karaoke-line = a linha de karaokê

template-editor-lines-take-turns-through-a = As linhas alternam em ordem por uma paleta de cores de preenchimento.

template-editor-the-karaoke-fills-from-left = Preenche da esquerda para a direita, surgindo com a linha e desaparecendo depois.

template-editor-word-pop = Pulso por palavra

template-editor-each-word-swells-as-it = Cada palavra aumenta ao começar e volta ao normal enquanto é cantada.

template-editor-word-wipe = Varredura por palavra

template-editor-the-line-shows-whole-and = Mostra a linha inteira enquanto uma segunda cor percorre cada palavra ao ser cantada.

template-editor-letter-cascade = Cascata de letras

template-editor-letters-appear-one-after-another = As letras aparecem uma após a outra ao longo da linha antes de ser cantada.

template-editor-letter-shimmer = Cintilação de letras

template-editor-each-letter-tilts-and-brightens = Cada letra inclina e brilha ao ser cantada, depois volta à posição normal.

template-editor-furigana-rise = Elevação de furigana

template-editor-furigana-rises-into-place-over = O furigana sobe até o lugar sobre cada sílaba ao ser cantada.

template-editor-early-lead-in = Antecipação precoce

template-editor-each-syllable-lights-up-a = Cada sílaba acende um instante antes de ser cantada.

template-editor-wave-bounce = Quique em onda

template-editor-each-syllable-bobs-up-and = Cada sílaba sobe e desce em uma onda senoidal enquanto é cantada (ln.kara).

template-editor-shape-burst = Explosão de formas

template-editor-six-stars-burst-out-of = Seis estrelas irradiam de cada sílaba ao ser cantada (ln.kara).

template-editor-line-gradient = Gradiente na linha

template-editor-the-line-s-letters-run = As letras da linha percorrem uma faixa de cores da esquerda para a direita (ln.kara).

template-editor-thai-fade = Fade tailandês

template-editor-each-character-cluster-fades-in = Cada grupo de caracteres surge ao ser cantado, mantendo vogais e sinais de tom tailandeses sobre suas letras.

template-editor-syllable-duration-ms = duração da sílaba (ms)

template-editor-syllable-duration-in-centiseconds = duração da sílaba em centissegundos

template-editor-x-of-the-syllable-s-a4e9491a = x da borda esquerda da sílaba (px)

template-editor-x-of-the-syllable-s-18d7f58a = x do centro da sílaba (px)

template-editor-x-of-the-syllable-s-9e853d22 = x da borda direita da sílaba (px)

template-editor-width-of-the-syllable-px = largura da sílaba (px)

template-editor-y-of-the-syllable-s-aa9af98c = y do topo da sílaba (px)

template-editor-y-of-the-syllable-s-35aeb1c4 = y do meio da sílaba (px)

template-editor-y-of-the-syllable-s-88535f24 = y da base da sílaba (px)

template-editor-height-of-the-syllable-px = altura da sílaba (px)

template-editor-syllable-position-for-pos-by = posição da sílaba para \pos, conforme o alinhamento

template-editor-line-start-from-the-video = Início da linha, a partir do início do vídeo (ms)

template-editor-line-end-from-the-video = Fim da linha, a partir do início do vídeo (ms)

template-editor-line-duration-ms = Duração da linha (ms)

template-editor-left-margin = margem esquerda

template-editor-right-margin = margem direita

template-editor-vertical-margin = margem vertical

template-editor-top-margin = margem superior

template-editor-bottom-margin = margem inferior

template-editor-line-position-for-pos-by = Posição da linha para \pos, conforme o alinhamento

template-editor-sstart-lstart-in-a-pre = sstart; lstart em um modelo pré-linha

template-editor-send-lend-in-a-pre = send; lend em um modelo pré-linha

template-editor-sdur-ldur-in-a-pre = sdur; ldur em um modelo pré-linha (ms)

template-editor-si-li-in-a-pre = si; li em um modelo pré-linha

template-editor-sleft-lleft-in-a-pre = sleft; lleft em um modelo pré-linha

template-editor-scenter-lcenter-in-a-pre = scenter; lcenter em um modelo pré-linha

template-editor-sright-lright-in-a-pre = sright; lright em um modelo pré-linha

template-editor-swidth-lwidth-in-a-pre = swidth; lwidth em um modelo pré-linha

template-editor-stop-ltop-in-a-pre = stop; ltop em um modelo pré-linha

template-editor-smiddle-lmiddle-in-a-pre = smiddle; lmiddle em um modelo pré-linha

template-editor-sbottom-lbottom-in-a-pre = sbottom; lbottom em um modelo pré-linha

template-editor-sheight-lheight-in-a-pre = sheight; lheight em um modelo pré-linha

template-editor-sx-lx-in-a-pre = sx; lx em um modelo pré-linha

template-editor-sy-ly-in-a-pre = sy; ly em um modelo pré-linha

template-editor-runs-the-template-this-many = executa o modelo este número de vezes

template-editor-sets-the-loop-s-counter = define o contador e a contagem do loop

template-editor-keeps-a-value-for-recall = armazena um valor para reutilização e o retorna

template-editor-keeps-a-value-when-the = mantém um valor quando a condição é verdadeira

template-editor-a-value-kept-by-remember = um valor mantido por remember

template-editor-the-loop-s-counter-from = contador do loop, a partir de 1

template-editor-the-loop-s-count = contagem do loop

template-editor-the-syllable = a sílaba

template-editor-the-syllable-a-furigana-part = a sílaba sobre a qual uma parte de furigana está

template-editor-the-script-s-resolution-and = resolução e propriedades do script

template-editor-lua-s-math-library = biblioteca math do Lua

template-editor-lua-s-string-library = biblioteca string do Lua

template-editor-every-global-karaskel-s-included = todas as globais, incluindo karaskel

template-editor-line-45925605 = { $arg1 }, linha { $arg2 }: { $arg3 }

# Where a template stopped: %1 the template's Effect, %2 Lua's message
template-editor-text-ead9191f = { $arg1 }: { $arg2 }

template-editor-templates-applied-with-problems-and =
    { $count ->
        [0] Modelos aplicados com problemas: { $arg1 } (e mais 0).
        [one] Modelos aplicados com problemas: { $arg1 } (e mais { $count }).
       *[other] Modelos aplicados com problemas: { $arg1 } (e mais { $count }).
    }

template-editor-templates-applied-with-problems = Modelos aplicados com problemas: { $arg1 }.

template-editor-templates-not-applied = Modelos não aplicados: { $arg1 }.

template-editor-the-templater-stopped-before-it-352a06ff = o gerador de modelos parou antes do fim

# A plugin's karaoke preset in the Template editor: the preset's title, then the plugin's name.
template-editor-text-ff6a670c = { $arg1 } ({ $arg2 })

template-editor-the-templater-stopped-before-it-c41eae36 = O gerador de modelos parou antes do fim.

template-editor-template-language = Linguagem de modelo

template-editor-binds-ln-kara-to-the = vincula ln.kara ao ambiente do modelo e adiciona seus atalhos

template-editor-the-unit-s-start-plus = início da unidade mais uma fração da duração (ms)

template-editor-this-share-of-the-unit = fração da duração da unidade, ou duração completa se omitida (ms)

template-editor-sets-a-template-variable-to = define uma variável de modelo com um inteiro aleatório uma vez

template-editor-tags-and-sizes-of-the-939b118b = tags e medidas da linha de karaokê

template-editor-tags-and-sizes-of-the-509d0ab0 = tags e medidas da unidade atual

template-editor-builds-pos-move-and-t = monta tags \pos, \move e \t

template-editor-periodic-animation-as-t-steps = animação periódica em etapas de \t

template-editor-colours-from-rgb-or-hsl = cores a partir de RGB ou HSL

template-editor-rounding-ranges-and-interpolation = arredondamento, intervalos e interpolação

template-editor-drawings-for-p1 = desenhos para \p1

template-editor-the-progress-bar = a barra de progresso

template-editor-the-first-of-each-named-c6c9ee3b = a primeira ocorrência de cada tag nomeada na linha de karaokê

template-editor-every-one-of-each-named-695d9445 = todas as ocorrências de cada tag nomeada na linha de karaokê

template-editor-the-karaoke-line-s-colour = cor N da linha de karaokê, ou a do estilo

template-editor-the-karaoke-line-s-alpha = alfa N da linha de karaokê, ou o do estilo

template-editor-the-style-s-colour-n = cor N do estilo

template-editor-the-style-s-alpha-n = alfa N do estilo

template-editor-lead-in-and-lead-out = antecipação e prolongamento, de \fad ou de sílabas vazias nas pontas (ms)

template-editor-characters-in-the-karaoke-line-acae9030 = caracteres da linha de karaokê sem tags

template-editor-characters-in-the-karaoke-line-730714aa = caracteres do texto da linha de karaokê

template-editor-characters-in-the-karaoke-line-c3f827cb = caracteres da linha de karaokê como escritos

template-editor-the-first-of-each-named-f8218a89 = a primeira ocorrência de cada tag nomeada na unidade

template-editor-every-one-of-each-named-cc2e791b = todas as ocorrências de cada tag nomeada na unidade

template-editor-the-unit-s-colour-n = cor N da unidade, ou a do estilo

template-editor-the-unit-s-alpha-n = alfa N da unidade, ou o do estilo

template-editor-characters-in-the-unit-without = caracteres da unidade sem tags

template-editor-characters-in-the-unit-s = caracteres do texto da unidade

template-editor-an-and-pos-at-the = \an e \pos na âncora da unidade

template-editor-an-and-move-from-offsets = \an e \move com deslocamentos até a âncora da unidade

template-editor-vertical-placement-for-kanji-in = posicionamento vertical para kanji, no modo karaOK

template-editor-t-with-whole-millisecond-times = \t com tempos em milissegundos inteiros

template-editor-reads-a-t-into-a = lê uma tag \t em uma tabela

template-editor-changes-a-t-s-times = altera tempos ou tags de uma \t

template-editor-reads-a-move-into-a = lê uma tag \move em uma tabela

template-editor-a-wave-sine-square-triangle = uma onda: seno, quadrada, triangular, dente de serra ou ruído

template-editor-t-steps-that-follow-a = etapas de \t que seguem uma onda

template-editor-a-colour-from-red-green = cor a partir de RGB (0–255)

template-editor-a-colour-from-hue-saturation-4d6a7e23 = cor a partir de HSL (0–255)

template-editor-a-colour-from-hue-saturation-35e601dd = cor a partir de matiz, saturação e luma (0–255)

template-editor-reads-or-adds-to-a-b573b3bd = lê ou desloca os canais RGB de uma cor

template-editor-reads-or-adds-to-a-9d4bc40f = lê ou desloca os canais HSL de uma cor

template-editor-n-kept-between-min-and = restringe n entre min e max

template-editor-n-wrapped-into-a-range = envolve n dentro de um intervalo

template-editor-n-bounced-back-and-forth = rebate n de um lado ao outro dentro de um intervalo

template-editor-the-logarithm-of-n-to = logaritmo de n em uma base dada

template-editor-1-for-a-negative-n = -1 se n for negativo, senão 1

template-editor-n-rounded-to-this-many = arredonda n para um número de casas decimais

template-editor-n-rounded-to-a-whole = arredonda n para o inteiro mais próximo

template-editor-a-random-number-to-4 = número aleatório com 4 casas decimais

template-editor-between-two-numbers-colours-or = interpola entre dois números, cores ou alfas

template-editor-between-two-values-with-acceleration = interpola entre dois valores com aceleração

template-editor-a-drawing-moved-by-x = um desenho deslocado em x e y

template-editor-a-rectangle-drawing = um desenho de retângulo

template-editor-a-rectangle-drawing-with-round = um desenho de retângulo com cantos arredondados

template-editor-a-circle-drawing = um desenho de círculo

template-editor-an-equilateral-triangle-drawing = um desenho de triângulo equilátero

template-editor-a-regular-polygon-drawing = um desenho de polígono regular

template-editor-a-gear-drawing = um desenho de engrenagem

template-editor-a-ready-made-drawing = um desenho pronto

template-editor-sets-the-progress-bar-0 = define a barra de progresso (0–1)

template-editor-sets-a-template-variable = define uma variável de modelo

template-editor-n-rounded-down = arredonda n para baixo

template-editor-karaok-s-ln-kara-library = biblioteca ln.kara do karaOK
