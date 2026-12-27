nodes-for-each = Para cada

nodes-repeat = Repetir

nodes-each-unit-count-times-j = Cada unidade `count` vezes; j varia de 1 até count.

nodes-frames = Quadros

nodes-unit-info = Info da unidade

nodes-each-unit-of-every-karaoke = Cada unidade de cada linha de karaokê à qual o grafo se aplica: a própria linha, suas sílabas, seus caracteres ou o furigana. Unidades vazias (sem duração ou só espaços) podem ser ignoradas.

nodes-each-unit-once-per-step = Cada unidade uma vez por passo de tempo de `start` até `end` (ms absolutos); sem eles, usa o próprio intervalo da unidade.

nodes-number = Número

nodes-a-number = Um número.

nodes-text = Texto

nodes-a-text = Uma cadeia de texto.

nodes-colour = Cor

nodes-a-colour = Uma cor.

nodes-point = Ponto

nodes-a-point-from-its-coordinates = Um ponto a partir de suas coordenadas.

nodes-choose = Escolher

nodes-one-of-a-list-of = Escolhe um valor de uma lista por índice a partir de 1 (volta ao início após o final).

nodes-calculate = Calcular

nodes-compare = Comparar

nodes-whether-a-stands-in-that = Verifica se a e b atendem à comparação escolhida.

nodes-progress = Progresso

nodes-how-far-index-is-through = Posição normalizada de index em count (0 a 1), com curva de suavização opcional.

nodes-random = Aleatório

nodes-a-seeded-random-number-from = Número aleatório com semente entre min e max, em múltiplos de step a partir de min quando step for maior que 0. A mesma semente do grafo, nó e escopo gera o mesmo número em qualquer execução e plataforma.

nodes-retime = Retemporizar

nodes-a-line-s-start-and = Calcula os tempos inicial e final como a função retime(mode, start_offset, end_offset) do gerador de modelos.

nodes-several-tags = Várias tags

nodes-move-after-before-with-its = \move após `before`, com seus tempos quando temporizado; ou move peças pelo rastro dentro de um Montar.

nodes-how-loud-the-audio-is = Mede o volume do áudio na unidade (ou de Início a Fim em ms). Nível é a amplitude de pico (0 a 1); Mínimo e Máximo são as amostras menor e maior (−1 a 1). Retorna 0 sem áudio.

nodes-the-units-of-the-current = Junta as unidades da linha atual em uma só linha: as tags de substituição de cada unidade seguidas pelo texto dela (padrão: o próprio texto da unidade).

nodes-one-line-per-unit-the = Uma linha por unidade: a linha de origem com estes tempos, Camada, tags e texto (ou desenho), Efeito "fx <graph name>". Tempos desconectados usam os da linha de origem. As linhas seguem a ordem do gerador de modelos: unidades de Linha primeiro, depois por sílaba e então por `order`.

nodes-a-graph-inside-a-node = Um grafo dentro de um nó. Suas entradas são as portas de Entrada do grupo e suas saídas são as de Saída do grupo.

nodes-lua-code-run-in-the = Executa código Lua no auxiliar de automação uma vez por linha (exige confiar no Lua do documento). Lê entradas como variáveis globais e grava saídas em globais; números aleatórios não são fornecidos.

nodes-the-first-step-s-start = Início do primeiro passo (nulo usa o início da unidade).

nodes-the-last-step-s-end = Fim do último passo (nulo usa o fim da unidade).

nodes-the-values-type = O tipo dos valores.

nodes-added-to-the-graph-s-51f1fea7 = Somado à semente do grafo.

nodes-the-templater-s-retime-mode = O modo retime do gerador de modelos.

nodes-when-it-starts-from-the = Quando começa, a partir do início da linha.

nodes-the-unit-s-text-while-6ff94710 = Texto padrão da unidade quando desconectado: simples, com tags ou nenhum.

nodes-write-the-line = Gravar a linha.

nodes-its-layer = A camada dela.

nodes-the-unit-s-text-while-6fd78121 = Texto padrão da unidade quando nenhum texto ou desenho está conectado: simples, com tags ou nenhum.

nodes-stagger = Escalonar

nodes-clip-gradient = Gradiente por recorte

nodes-each-unit-once-per-strip = Cada unidade uma vez por faixa da caixa dela, lado a lado na horizontal ou empilhadas na vertical: o retângulo \clip da faixa (pixels inteiros, com bordas compartilhadas) e sua cor ao longo do gradiente.

nodes-array = Matriz

nodes-each-unit-once-per-copy = Repete cada unidade em uma grade, um círculo ou distribuída igualmente ao longo de um caminho a partir de sua posição. O ângulo é em graus (igual a \frz).

nodes-particles = Partículas

nodes-each-unit-once-per-particle = Espalha cópias de cada unidade aleatoriamente em um retângulo ou elipse centralizada nela. Determinístico entre execuções e plataformas para a mesma semente e linha.

nodes-highlights = Destaques

nodes-each-syllable-or-character-once = Cada sílaba ou caractere uma vez por destaque, como o modificador multi do gerador de modelos: início, fim e duração do destaque. Uma unidade de furigana ou de linha tem apenas o seu próprio.

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = Apenas as unidades cujo inline-fx ({"{"}\-name{"}"}, mantido até o próximo) seja `fx`, como o modificador fx do gerador de modelos. Caracteres herdam o da sílaba; unidades de linha não têm nenhum.

nodes-what-the-karaoke-templater-s = O que as $variables do gerador de modelos de karaokê fornecem para a unidade atual e sua linha, com o mesmo arredondamento. Tempos de sílaba partem do início da linha. line_alignment é o primeiro \an da linha ou o alinhamento do Estilo dela.

nodes-source-tags = Tags de origem

nodes-the-unit-s-values-from = Os valores da unidade obtidos das tags de substituição da linha de origem, recorrendo ao Estilo dela.

nodes-works-out-a-number-from = Calcula um número a partir das entradas usando a operação selecionada.

nodes-step-times-the-place-index = step multiplicado pela posição: index - 1 a partir do início, count - index a partir do fim, ou a distância do meio.

nodes-tag = Tag

nodes-one-override-tag-after-before = Adiciona uma tag de substituição após `before`.

nodes-several-override-tags-after-before = Adiciona várias tags de substituição após Antes, em ordem. Cada linha pode usar um valor fixo ou expor uma porta de entrada.

nodes-move = Mover

nodes-fade = Fade

nodes-fad-after-before = \fad após `before`.

nodes-transform = Transformar

nodes-t-over-tags-after-before = Adiciona \t sobre `tags` após `before` (inclui t1 e t2 quando temporizado, e accel quando diferente de 1).

nodes-gradient = Gradiente

nodes-the-colour-at-progress-0 = A cor no progresso (0 a 1) ao longo de paradas igualmente espaçadas.

nodes-audio-peaks = Picos de áudio

nodes-shape = Forma

nodes-a-vector-drawing = Um desenho vetorial.

nodes-join = Juntar

nodes-build = Montar

nodes-gathers-pieces-into-one-line = Reúne peças em uma única linha, do início da primeira peça até o fim da última. Peças sem texto conectado usam o texto de unidade de Emitir.

nodes-emit = Emitir

nodes-group = Grupo

nodes-group-input = Entrada do grupo

nodes-inside-a-group-its-inputs = Expõe as entradas do grupo dentro dele.

nodes-group-output = Saída do grupo

nodes-inside-a-group-its-outputs = Coleta valores dentro do grupo como suas saídas.

nodes-lua = Lua

nodes-what-one-unit-is = O que constitui uma unidade.

nodes-leave-out-units-with-no = Ignorar unidades com duração zero ou somente espaços em branco.

nodes-keep-the-source-line-s = Manter o primeiro bloco de tags e as tags em linha da linha de origem em cada unidade; as tags do grafo prevalecem em conflitos.

nodes-how-many-times = Quantas vezes.

nodes-one-step-in-ms = Um passo, em ms.

nodes-how-many-strips = Quantas faixas.

nodes-strips-side-by-side-from = Faixas lado a lado da esquerda para a direita ou empilhadas de cima para baixo.

nodes-the-gradient-s-stops-as = As paradas do gradiente, em #RRGGBB, pelo menos uma.

nodes-added-to-the-box-on = Adicionado à caixa em todos os lados, em pixels.

nodes-where-the-copies-go = Onde as cópias vão.

nodes-grid-copies-in-a-row = Grade: cópias por fileira.

nodes-grid-rows = Grade: fileiras.

nodes-grid-from-one-copy-to = Grade: distância de uma cópia à seguinte, como [horizontal, vertical].

nodes-circle-and-path-how-many = Círculo e caminho: quantas cópias.

nodes-circle-its-radius = Círculo: raio.

nodes-circle-the-first-copy-s = Círculo: ângulo da primeira cópia, em graus no sentido anti-horário a partir da direita.

nodes-rotate-and-scale-the-copies = Girar e escalar os deslocamentos das cópias em torno da posição da unidade.

nodes-degrees-counter-clockwise-to-rotate-2453e857 = Graus no sentido anti-horário para girar os deslocamentos e somar ao ângulo.

nodes-scale-the-offsets-in-percent = Escalar os deslocamentos, em porcentagem.

nodes-how-many-particles = Quantas partículas.

nodes-the-area-they-spread-over = A área sobre a qual se espalham.

nodes-the-area-s-width = A largura da área.

nodes-the-area-s-height = A altura da área.

nodes-one-layout-for-the-whole = Uma distribuição para toda a execução, por linha, por unidade (igual em repetições e quadros) ou por peça.

nodes-the-span-s-start-null = Início do intervalo (nulo usa o início da unidade).

nodes-the-span-s-end-null = Fim do intervalo (nulo usa o fim da unidade).

nodes-the-window-in-ms-the = Janela de média em ms (0 desativa a suavização).

nodes-whether-to-read-the-whole = Ler todo o intervalo ou apenas um instante dele.

nodes-leave-out-highlights-with-no = Ignorar destaques com duração zero.

nodes-the-inline-fx-name-empty = Nome de inline-fx para corresponder (vazio corresponde a unidades sem nenhum).

nodes-the-number = O número.

nodes-the-text = O texto.

nodes-the-colour-as-rrggbb = A cor, em #RRGGBB.

nodes-across = Horizontal.

nodes-down = Vertical.

nodes-the-values-at-least-one = Os valores, pelo menos um.

nodes-the-place = A posição.

nodes-the-operation = A operação.

nodes-the-first-operand = O primeiro operando.

nodes-the-second-operand = O segundo operando.

nodes-the-third-operand = O terceiro operando.

nodes-the-fourth-operand = O quarto operando.

nodes-the-fifth-operand = O quinto operando.

nodes-the-first-point = O primeiro ponto.

nodes-the-second-point = O segundo ponto.

nodes-the-easing-quadratic-for-ease = A curva de suavização (quadrática), para suavização.

nodes-the-relation = A relação.

nodes-the-easing-quadratic = A curva de suavização (quadrática).

nodes-the-place-from-1 = A posição, a partir de 1.

nodes-how-many-places = Quantas posições.

nodes-the-smallest-value = O menor valor.

nodes-the-largest-value = O maior valor.

nodes-0-any-value = Tamanho do passo (0 permite qualquer valor).

nodes-one-number-for-the-whole = Um número para toda a execução, por linha, por unidade (igual em repetições e quadros) ou por peça.

nodes-added-to-the-start-sylpct = Somado ao início (sylpct: porcentagem).

nodes-added-to-the-end-sylpct = Somado ao fim (sylpct: porcentagem).

nodes-where-the-first-unit-is = Onde está a primeira unidade.

nodes-the-time-between-places = O tempo entre posições.

nodes-the-tag-without-its-backslash = Nome da tag sem a barra invertida inicial.

nodes-its-number = O número dela.

nodes-its-point-as-x-y = O ponto dela, como [x, y].

nodes-its-second-point = O segundo ponto dela.

nodes-its-colour-as-rrggbb = A cor dela, em #RRGGBB.

nodes-its-alpha-0-opaque-to = O alfa dela, de 0 (opaco) a 255.

nodes-its-text = O texto dela.

nodes-vector-drawing-commands-for-clip = Comandos de desenho vetorial para clip ou iclip.

nodes-seven-fade-values-a1-a2 = Sete valores de fade: a1, a2, a3 (0 a 255) e t1, t2, t3, t4 (ms).

nodes-the-tag-rows-each-a = As linhas de tag, cada uma com uma tag, seu valor e uma opção de entrada.

nodes-where-it-starts-as-x = Onde começa, como [x, y].

nodes-where-it-ends = Onde termina.

nodes-write-t1-and-t2 = Gravar t1 e t2.

nodes-when-it-ends = Quando termina.

nodes-read-from-and-to-as = Ler início e fim como deslocamentos a partir da posição da unidade, rotacionados e escalados.

nodes-degrees-counter-clockwise-to-rotate-e203cccf = Graus no sentido anti-horário para girar os deslocamentos.

nodes-move-the-whole-line-with = Mover a linha inteira com \move, ou cada peça dentro de um Montar pelo rastro dela.

nodes-points-along-the-path-as = Pontos ao longo do caminho, como x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = Expressão Lua que retorna x, y a partir de t (0 a 1), index, count e u.

nodes-how-steps-share-the-piece = Como os passos dividem o tempo da peça: por distância ou uniformemente.

nodes-the-fade-in-in-ms = O fade de entrada, em ms.

nodes-the-fade-out-in-ms = O fade de saída, em ms.

nodes-the-acceleration = A aceleração.

nodes-the-stops-as-rrggbb-at = As paradas, em #RRGGBB, pelo menos uma.

nodes-how-far-along = Posição ao longo do gradiente.

nodes-the-drawing-commands = Os comandos de desenho.

nodes-the-p-scale = A escala \p.

nodes-what-one-built-line-holds = O que cada linha montada contém: todas as peças da linha de origem ou as peças de uma unidade.

nodes-what-each-piece-means-for = O que "Cada peça" significa para Aleatório e Partículas sob este Montar.

nodes-added-to-the-graph-s-3e1738af = Somado à semente do grafo para nós sob este Montar.

nodes-its-place-among-the-emits = A posição dela entre as emissões de uma unidade; empates mantêm a ordem do grafo.

nodes-the-inner-nodes-and-wires = Os nós internos e conexões.

nodes-the-ports-each-a-name = As portas, cada uma com nome e tipo de porta.

nodes-its-inputs-each-a-name = Suas entradas, cada uma com nome e tipo de porta.

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A mais B.

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A menos B.

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A multiplicado por B.

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A dividido por B.

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = Resto da divisão de A por B.

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A elevado à potência B.

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = O menor entre A e B.

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = O maior entre A e B.

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = Arredonda A para baixo para um número inteiro.

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = Arredonda A para cima para um número inteiro.

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = Arredonda A para o número inteiro mais próximo; metades arredondam para cima.

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = A sem o sinal.

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = A com o sinal invertido.

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = Seno de A graus, arredondado para 6 casas decimais.

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = Cosseno de A graus, arredondado para 6 casas decimais.

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = Mantém Value entre Low e High.

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = O ponto T no caminho de A até B: 0 resulta em A, 1 resulta em B.

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = Move Value de um intervalo para a mesma posição em outro.

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = Arredonda Value para o múltiplo mais próximo de Step.

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = Retorna 1 se A for positivo, −1 se negativo, ou 0.

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = A parte de A após a vírgula decimal.

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = Raiz quadrada de A. Valores abaixo de 0 retornam 0 e relatam um problema.

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = Logaritmo natural de A, arredondado para 6 casas decimais. Valores menores ou iguais a 0 retornam 0 e relatam um problema.

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = Eleva e à potência A, arredondado para 6 casas decimais.

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = Tangente de A graus, arredondado para 6 casas decimais.

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = Ângulo de (X, Y) em graus no sentido anti-horário a partir da direita, arredondado para 6 casas decimais.

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = Distância entre From e To.

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = Direção de From até To em graus, como \frz gira: para cima e para a direita é 45.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = Sobe suavemente de Low até High e volta enquanto Phase vai de 0 a 1, repetindo em seguida.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = Sobe linearmente de Low até High e volta enquanto Phase vai de 0 a 1, repetindo em seguida.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = Fica em Low na primeira metade enquanto Phase vai de 0 a 1, em High na segunda, repetindo em seguida.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = Sobe linearmente de Low até High enquanto Phase vai de 0 a 1, e volta direto para Low.

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = Mantém T entre 0 e 1 e aplica a curva de suavização.

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = Semente do grafo

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = Cada linha

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = Cada unidade

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = Cada peça

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = Intervalo

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = Início

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = Meio

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = Fim

nodes-the-code = O código.

nodes-its-outputs = As saídas dele.

nodes-units = Unidades

nodes-values = Valores

nodes-math = Matemática

nodes-time = Tempo

nodes-tags = Tags

nodes-colours = Cores

nodes-audio = Áudio

nodes-drawings = Desenhos

nodes-output = Saída

nodes-groups = Grupos

nodes-text-to-drawing = Texto para desenho

nodes-the-text-unwired-the-unit = O texto (desconectado, o da própria unidade) desenhado na fonte do Estilo da linha, em \p1 a partir do canto superior esquerdo do texto, como text_to_shape do Yutils. width e height são as medidas do texto.

nodes-combine-drawings = Combinar desenhos

nodes-a-and-b-combined-each = Combina os desenhos a e b (unir, subtrair b de a, interseção ou excluir). Preserva a escala \p de cada entrada e gera a saída em \p1.

nodes-how-to-combine-them = Como combiná-los.

nodes-group-arithmetic = Aritmética
nodes-group-rounding = Arredondamento
nodes-group-comparison = Comparação
nodes-group-waves-trig = Ondas e trigonometria
nodes-group-curves-mapping = Curvas e mapeamento
nodes-group-points = Pontos
nodes-group-retime-line = Linha
nodes-group-retime-syl = Sílaba
nodes-group-retime-absolute = Absoluto
nodes-group-tag-position = Posição e layout
nodes-group-tag-colour = Cor e alfa
nodes-group-tag-border = Borda e sombra
nodes-group-tag-font = Fonte e escala
nodes-group-tag-transform = Transformação e recorte
nodes-group-tag-karaoke = Karaokê

nodes-choice-precision-auto = Automático (por tag)
nodes-choice-precision-0 = Números inteiros (0)
nodes-choice-precision-1 = 1 casa decimal
nodes-choice-precision-2 = 2 casas decimais
nodes-choice-precision-3 = 3 casas decimais
nodes-choice-precision-4 = 4 casas decimais
nodes-choice-precision-5 = 5 casas decimais
nodes-choice-precision-6 = 6 casas decimais

nodes-choice-unit-syl = Sílaba
nodes-choice-unit-line = Linha
nodes-choice-unit-char = Caractere
nodes-choice-unit-furi = Furigana
nodes-choice-direction-across = Horizontal (esquerda para direita)
nodes-choice-direction-down = Vertical (cima para baixo)
nodes-choice-shape-grid = Grade
nodes-choice-shape-circle = Círculo
nodes-choice-shape-path = Caminho
nodes-choice-area-rectangle = Retângulo
nodes-choice-area-ellipse = Elipse
nodes-choice-noise-gradient = Ruído de gradiente
nodes-choice-noise-value = Ruído de valor
nodes-choice-space-screen = Tela
nodes-choice-space-unit = Unidade
nodes-choice-pattern-stripes = Listras
nodes-choice-pattern-checkers = Xadrez
nodes-choice-pattern-rings = Anéis
nodes-choice-pattern-linear = Gradiente linear
nodes-choice-pattern-radial = Gradiente radial
nodes-choice-region-line = Caixa da linha
nodes-choice-region-unit = Caixa da unidade
nodes-choice-region-frame = Quadro inteiro
nodes-choice-trace-smooth = Suave
nodes-choice-trace-blocky = Em blocos
nodes-choice-layers-stacked = Empilhadas
nodes-choice-layers-banded = Em faixas
nodes-choice-cells-distance = Distância ao ponto mais próximo
nodes-choice-cells-edge = Bordas entre células
nodes-choice-cells-cell = Um valor por célula
nodes-choice-mix-mix = Misturar
nodes-choice-mix-add = Somar
nodes-choice-mix-multiply = Multiplicar
nodes-choice-mix-minimum = Mínimo
nodes-choice-mix-maximum = Máximo
nodes-choice-image-luma = Luminância
nodes-choice-image-alpha = Alfa
nodes-choice-image-red = Vermelho
nodes-choice-image-green = Verde
nodes-choice-image-blue = Azul
nodes-choice-image-once = Uma vez
nodes-choice-image-tile = Lado a lado
nodes-choice-type-number = Número
nodes-choice-type-text = Texto
nodes-choice-type-colour = Cor
nodes-choice-type-alpha = Alfa
nodes-choice-type-time = Tempo
nodes-choice-ease-linear = Linear
nodes-choice-ease-in = Suavizar entrada
nodes-choice-ease-out = Suavizar saída
nodes-choice-ease-in-out = Suavizar entrada e saída
nodes-choice-cmp-less = Menor que (<)
nodes-choice-cmp-less-or-equal = Menor ou igual a (≤)
nodes-choice-cmp-equal = Igual a (=)
nodes-choice-cmp-not-equal = Diferente de (≠)
nodes-choice-cmp-greater-or-equal = Maior ou igual a (≥)
nodes-choice-cmp-greater = Maior que (>)
nodes-choice-calc-add = Somar (+)
nodes-choice-calc-subtract = Subtrair (−)
nodes-choice-calc-multiply = Multiplicar (×)
nodes-choice-calc-divide = Dividir (÷)
nodes-choice-calc-modulo = Módulo
nodes-choice-calc-power = Potência
nodes-choice-calc-square-root = Raiz quadrada
nodes-choice-calc-log = Logaritmo natural
nodes-choice-calc-exp = Exponencial
nodes-choice-calc-absolute = Valor absoluto
nodes-choice-calc-negate = Negar
nodes-choice-calc-sign = Sinal
nodes-choice-calc-floor = Piso
nodes-choice-calc-ceil = Teto
nodes-choice-calc-round = Arredondar
nodes-choice-calc-fraction = Parte fracionária
nodes-choice-calc-snap = Encaixar ao passo
nodes-choice-calc-minimum = Mínimo
nodes-choice-calc-maximum = Máximo
nodes-choice-calc-clamp = Limitar
nodes-choice-calc-sine = Seno
nodes-choice-calc-cosine = Cosseno
nodes-choice-calc-tangent = Tangente
nodes-choice-calc-atan2 = Ângulo (atan2)
nodes-choice-calc-wave-sine = Onda senoidal
nodes-choice-calc-wave-triangle = Onda triangular
nodes-choice-calc-wave-square = Onda quadrada
nodes-choice-calc-wave-saw = Onda dente de serra
nodes-choice-calc-lerp = Interpolação linear
nodes-choice-calc-map-range = Mapear intervalo
nodes-choice-calc-ease = Suavizar
nodes-choice-calc-distance = Distância entre pontos
nodes-choice-calc-angle = Ângulo entre pontos
nodes-choice-retime-line = Linha inteira
nodes-choice-retime-preline = Antes da linha
nodes-choice-retime-postline = Depois da linha
nodes-choice-retime-syl = Sílaba
nodes-choice-retime-presyl = Antes da sílaba
nodes-choice-retime-postsyl = Depois da sílaba
nodes-choice-retime-start2syl = Do início da linha à sílaba
nodes-choice-retime-syl2end = Da sílaba ao fim da linha
nodes-choice-retime-sylpct = Porcentagem da sílaba
nodes-choice-retime-set = Definir início e fim
nodes-choice-stagger-centre = Centro
nodes-choice-move-line = Linha (\move)
nodes-choice-move-pieces = Peças (caminho do rastro)
nodes-choice-timing-by-length = Por distância
nodes-choice-timing-even = Passos iguais
nodes-choice-combine-unite = Unir
nodes-choice-combine-subtract = Subtrair
nodes-choice-combine-intersect = Interseção
nodes-choice-combine-exclude = Excluir
nodes-choice-unit-text-stripped = Texto simples
nodes-choice-unit-text-raw = Texto original com tags
nodes-choice-unit-text-none = Sem texto
nodes-choice-tag-an = Alinhamento (\an)
nodes-choice-tag-a = Alinhamento legado (\a)
nodes-choice-tag-pos = Posição (\pos)
nodes-choice-tag-org = Origem (\org)
nodes-choice-tag-q = Estilo de quebra (\q)
nodes-choice-tag-pbo = Deslocamento da linha de base do desenho (\pbo)
nodes-choice-tag-c = Cor primária (\c)
nodes-choice-tag-1c = Cor primária (\1c)
nodes-choice-tag-2c = Cor secundária (\2c)
nodes-choice-tag-3c = Cor do contorno (\3c)
nodes-choice-tag-4c = Cor da sombra (\4c)
nodes-choice-tag-alpha = Alfa geral (\alpha)
nodes-choice-tag-1a = Alfa primário (\1a)
nodes-choice-tag-2a = Alfa secundário (\2a)
nodes-choice-tag-3a = Alfa do contorno (\3a)
nodes-choice-tag-4a = Alfa da sombra (\4a)
nodes-choice-tag-fade = Fade complexo (\fade)
nodes-choice-tag-bord = Borda (\bord)
nodes-choice-tag-xbord = Borda horizontal (\xbord)
nodes-choice-tag-ybord = Borda vertical (\ybord)
nodes-choice-tag-shad = Profundidade da sombra (\shad)
nodes-choice-tag-xshad = Sombra horizontal (\xshad)
nodes-choice-tag-yshad = Sombra vertical (\yshad)
nodes-choice-tag-be = Desfoque de contorno (\be)
nodes-choice-tag-blur = Desfoque gaussiano (\blur)
nodes-choice-tag-fn = Nome da fonte (\fn)
nodes-choice-tag-fs = Tamanho da fonte (\fs)
nodes-choice-tag-fscx = Escala horizontal (\fscx)
nodes-choice-tag-fscy = Escala vertical (\fscy)
nodes-choice-tag-fsp = Espaçamento entre letras (\fsp)
nodes-choice-tag-b = Negrito (\b)
nodes-choice-tag-i = Itálico (\i)
nodes-choice-tag-u = Sublinhado (\u)
nodes-choice-tag-s = Tachado (\s)
nodes-choice-tag-fe = Codificação da fonte (\fe)
nodes-choice-tag-r = Redefinir estilo (\r)
nodes-choice-tag-fr = Rotação (\fr)
nodes-choice-tag-frx = Rotação X (\frx)
nodes-choice-tag-fry = Rotação Y (\fry)
nodes-choice-tag-frz = Rotação Z (\frz)
nodes-choice-tag-fax = Inclinação X (\fax)
nodes-choice-tag-fay = Inclinação Y (\fay)
nodes-choice-tag-clip = Recorte (\clip)
nodes-choice-tag-iclip = Recorte invertido (\iclip)
nodes-choice-tag-p = Escala do desenho (\p)
nodes-choice-tag-raw = Tags brutas
nodes-choice-tag-k = Karaokê (\k)
nodes-choice-tag-kf = Preenchimento de karaokê (\kf)
nodes-choice-tag-ko = Contorno de karaokê (\ko)
nodes-choice-tag-K = Preenchimento de karaokê (\K)
nodes-choice-tag-kt = Tempo de karaokê (\kt)
nodes-choice-search-placeholder = Pesquisar opções…
nodes-choice-no-matches = Nenhuma opção correspondente
nodes-field-a = A
nodes-field-accel = Aceleração
nodes-field-alpha = Alfa
nodes-field-amount = Quantidade
nodes-field-anchor = Âncora
nodes-field-angle = Ângulo
nodes-field-area = Área
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = Célula
nodes-field-code = Código
nodes-field-colour = Cor
nodes-field-colours = Cores
nodes-field-columns = Colunas
nodes-field-count = Contagem
nodes-field-d = D
nodes-field-detail = Detalhe
nodes-field-direction = Direção
nodes-field-drawing = Desenho
nodes-field-e = E
nodes-field-ease = Suavização
nodes-field-end = Fim
nodes-field-end-offset = Deslocamento final
nodes-field-fade = Fade
nodes-field-fade-in = Fade de entrada
nodes-field-fade-out = Fade de saída
nodes-field-from = De
nodes-field-fx = Efeito
nodes-field-height = Altura
nodes-field-high = Máximo
nodes-field-index = Índice
nodes-field-invert = Inverter
nodes-field-jitter = Tremor
nodes-field-keep-tags = Manter tags
nodes-field-kind = Tipo
nodes-field-layer = Camada
nodes-field-layers = Camadas
nodes-field-levels = Níveis
nodes-field-low = Mínimo
nodes-field-max = Máx.
nodes-field-min = Mín.
nodes-field-mode = Modo
nodes-field-octaves = Oitavas
nodes-field-offset = Deslocamento
nodes-field-op = Operação
nodes-field-order = Ordem
nodes-field-channel = Canal
nodes-field-file = Arquivo
nodes-field-repeat = Repetir
nodes-field-output = Saída
nodes-field-p = Escala do desenho
nodes-field-padding = Preenchimento interno
nodes-field-path = Caminho
nodes-field-path-expression = Expressão de caminho
nodes-field-per = Por
nodes-field-period = Período
nodes-field-point = Ponto
nodes-field-point2 = Segundo ponto
nodes-field-precision = Precisão
nodes-field-progress = Progresso
nodes-field-q = Estilo de quebra
nodes-field-radius = Raio
nodes-field-ratio = Proporção
nodes-field-region = Região
nodes-field-relative = Relativo
nodes-field-rotation = Rotação
nodes-field-roughness = Rugosidade
nodes-field-rows = Fileiras
nodes-field-scale = Escala
nodes-field-scope = Escopo
nodes-field-seed = Semente
nodes-field-shape = Forma
nodes-field-size = Tamanho
nodes-field-skip-blank = Ignorar vazias
nodes-field-smoothing = Suavização
nodes-field-space = Espaço
nodes-field-spacing = Espaçamento
nodes-field-start = Início
nodes-field-start-angle = Ângulo inicial
nodes-field-start-offset = Deslocamento inicial
nodes-field-step = Passo
nodes-field-strips = Faixas
nodes-field-t1 = Tempo inicial
nodes-field-t2 = Tempo final
nodes-field-tag = Tag
nodes-field-tags = Tags
nodes-field-text = Texto
nodes-field-threshold = Limiar
nodes-field-time = Tempo
nodes-field-timed = Temporizado
nodes-field-timing = Temporização
nodes-field-to = Até
nodes-field-tolerance = Tolerância
nodes-field-type = Tipo
nodes-field-unit = Unidade
nodes-field-unit-text = Texto da unidade
nodes-field-value = Valor
nodes-field-values = Valores
nodes-field-when = Quando
nodes-field-width = Largura
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = Casas decimais para números de tags geradas (automático usa os padrões de cada tag).

nodes-texture-levels = Níveis de textura
nodes-each-unit-once-per-level = Cada unidade uma vez por nível de uma textura, vetorizada sobre uma região em desenhos: o nível k cobre onde a textura está no limiar ou acima (empilhadas) ou somente até o próximo (em faixas). Um nível sem área não gera unidade. Os desenhos ficam em pixels do script, para \an7\pos(0,0).
nodes-how-many-levels = Quantos níveis.
nodes-the-levels-colours-as-a = As cores dos níveis em gradiente, como #RRGGBB, pelo menos uma.
nodes-what-area-is-traced-the = Qual área é vetorizada: a caixa da linha da unidade, a própria caixa da unidade (ambas ampliadas pela margem interna) ou toda a resolução do script.
nodes-added-to-a-line-or = Adicionado à caixa da linha ou da unidade em todos os lados, em pixels.
nodes-the-sampling-grid-s-step = O passo da grade de amostragem, em pixels.
nodes-how-far-a-simplified-outline = Desvio máximo permitido para um contorno simplificado, em pixels.
nodes-traced-outlines-or-one-rectangle = Contornos vetorizados ou um retângulo por sequência de células do mesmo nível.
nodes-each-level-on-top-of = Cada nível sobre o anterior, ou cada pixel pertencendo a um único nível.
nodes-the-drawings-p-scale = A escala \p dos desenhos.
nodes-trace = Vetorizar
nodes-where-a-texture-is-at = Onde uma textura está no limiar ou acima, vetorizada sobre uma região em um desenho como Níveis de textura faz com um nível: para Combinar desenhos, o caminho de Matriz ou uma tag \clip. Os desenhos ficam em pixels do script.
nodes-the-value-from-which-the = O valor a partir do qual a textura fica dentro.
nodes-noise = Ruído
nodes-seeded-noise-from-0-to = Ruído com semente de 0 a 1: ruído de gradiente aprimorado ou ruído de valor, somado ao longo de oitavas. Um Tempo na entrada de tempo move o ruído ao longo do terceiro eixo. A mesma semente do grafo, nó e escopo gera a mesma textura em qualquer execução e plataforma.
nodes-where-the-noise-is-along = Posição do ruído ao longo do terceiro eixo, em ms.
nodes-moves-the-pattern-by-this = Desloca o padrão por essa quantidade de pixels antes da amostragem.
nodes-improved-gradient-noise-or-value = Ruído de gradiente aprimorado ou ruído de valor.
nodes-pixels-per-feature = Pixels por elemento.
nodes-octaves-summed-1-plain-noise = Número de oitavas somadas (1 para ruído simples).
nodes-each-octave-s-strength-against = Intensidade de cada oitava em relação à anterior.
nodes-each-octave-s-frequency-against = Frequência de cada oitava em relação à anterior.
nodes-the-ms-one-unit-of = Duração em ms de uma unidade de evolução do ruído.
nodes-one-pattern-for-the-whole = Um padrão para toda a execução, por linha, por unidade ou por peça.
nodes-sample-at-script-pixels-so = Amostrar no espaço do script (o padrão fica fixo) ou no espaço da unidade (o padrão se move com a unidade).
nodes-pattern = Padrão
nodes-an-exact-pattern-from-0 = Um padrão exato de 0 a 1: listras, xadrez ou anéis, ou gradiente linear ou radial de `from` (0) até `to` (1).
nodes-the-pattern = O padrão.
nodes-pixels-per-repeat = Pixels por repetição.
nodes-degrees-counter-clockwise = Graus no sentido anti-horário.
nodes-the-share-of-each-repeat = A fração de cada repetição que vale 1, para listras, xadrez e anéis.
nodes-where-a-linear-or-radial-fc616378 = Onde o gradiente linear ou radial vale 0, e o centro dos anéis.
nodes-where-a-linear-or-radial-9360ed86 = Onde o gradiente linear ou radial vale 1.
nodes-sample = Amostrar
nodes-a-texture-s-value-at = O valor de uma textura em um ponto, de 0 a 1.
nodes-where-to-read-the-texture = Onde ler a textura, em pixels do script.
nodes-cells = Células
nodes-seeded-cell-noise-from-0 = Ruído celular com semente de 0 a 1: um ponto deslocado aleatoriamente por célula, fornecendo a distância ao ponto mais próximo, as bordas entre células (segunda menor distância menos a menor) ou um valor plano por célula.
nodes-pixels-per-cell = Pixels por célula.
nodes-how-far-each-point-may = Deslocamento máximo a partir do centro de cada célula (0 gera uma grade regular).
nodes-the-distance-to-the-nearest = Distância ao ponto mais próximo, bordas entre células ou um valor por célula.
nodes-mix = Misturar
nodes-two-textures-combined-point-by = Duas texturas combinadas ponto a ponto, limitadas entre 0 e 1: misturadas pela quantidade, somadas, multiplicadas ou o menor ou maior valor entre as duas.
nodes-how-much-of-b-0 = Quanto de b usar: 0 dá a, 1 dá b.
nodes-adjust = Ajustar
nodes-a-texture-s-values-with = Remapeia os valores da textura de mínimo–máximo para 0–1, com limite e inversão opcional.
nodes-the-value-that-becomes-0 = O valor que se torna 0.
nodes-the-value-that-becomes-1 = O valor que se torna 1.
nodes-turn-0-into-1-and = Transformar 0 em 1 e 1 em 0.
nodes-image = Imagem
nodes-an-image-file-beside-the = Amostra um arquivo de imagem ao lado do documento (0 a 1) para vetorizar em desenhos vetoriais. Não pode ser exportado para linhas de modelo.
nodes-relative-path-to-an-image = Caminho relativo para um arquivo de imagem ao lado do documento.
nodes-image-size-as-a-percentage = Tamanho da imagem em porcentagem de seus pixels.
nodes-which-channel-of-the-image = Qual canal da imagem amostrar.
nodes-place-the-image-once-or = Posicionar a imagem uma vez ou repeti-la lado a lado nas duas direções.
nodes-textures = Texturas
