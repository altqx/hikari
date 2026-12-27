nodes-for-each = Для каждого

nodes-repeat = Повтор

nodes-each-unit-count-times-j = Повторяет каждый элемент `count` раз; j меняется от 1 до count.

nodes-frames = Кадры

nodes-unit-info = Данные элемента

nodes-each-unit-of-every-karaoke = Каждый элемент всех строк караоке, к которым применяется граф: сама строка, её слоги, символы или фуригана. Пустые элементы (нулевая длительность или только пробелы) можно пропускать.

nodes-each-unit-once-per-step = Каждый элемент по разу на шаг времени от `start` до `end` (абсолютные мс); если не заданы — на протяжении самого элемента.

nodes-number = Число

nodes-a-number = Числовое значение.

nodes-text = Текст

nodes-a-text = Текстовая строка.

nodes-colour = Цвет

nodes-a-colour = Цветовое значение.

nodes-point = Точка

nodes-a-point-from-its-coordinates = Точка по координатам.

nodes-choose = Выбор

nodes-one-of-a-list-of = Выбирает значение из списка по индексу с 1 (при выходе за предел циклически переходит в начало).

nodes-calculate = Вычислить

nodes-compare = Сравнить

nodes-whether-a-stands-in-that = Проверяет, выполняется ли выбранное сравнение между a и b.

nodes-progress = Прогресс

nodes-how-far-index-is-through = Нормализованная позиция индекса в диапазоне count (от 0 до 1) с необязательным сглаживанием.

nodes-random = Случайное число

nodes-a-seeded-random-number-from = Случайное число с зерном от min до max, кратное шагу от min при шаге больше 0. Одинаковые зерно графа, нода и область дают один результат при каждом запуске и на любой платформе.

nodes-retime = Перетайминг

nodes-a-line-s-start-and = Вычисляет время начала и окончания аналогично retime(mode, start_offset, end_offset) шаблонизатора.

nodes-several-tags = Несколько тегов

nodes-move-after-before-with-its = Тег \move после `before` с временем, если оно включено; или движение фрагментов через тень внутри узла «Сборка».

nodes-how-loud-the-audio-is = Измеряет громкость аудио на элементе (или от начала до конца в мс). Уровень — пиковая амплитуда (от 0 до 1); минимум и максимум — крайние сэмплы (от −1 до 1). Без аудио возвращает 0.

nodes-the-units-of-the-current = Объединяет элементы текущей строки в одну строку: теги каждого элемента и его текст (по умолчанию — исходный текст элемента).

nodes-one-line-per-unit-the = По одной строке на элемент: исходная строка с указанным временем, слоем, тегами и текстом (или рисунком), эффект «fx <graph name>». Неподключённое время берётся из исходной строки. Порядок строк как в шаблонизаторе: сначала элементы строк, затем по слогам, затем по `order`.

nodes-a-graph-inside-a-node = Вложенный граф внутри ноды. Его входы — порты узла «Вход группы», выходы — порты узла «Выход группы».

nodes-lua-code-run-in-the = Выполняет код Lua в помощнике автоматизации по разу на строку (требует доверия к Lua документа). Читает входы как глобальные переменные и записывает выходы в глобальные переменные; генератор случайных чисел не предоставляется.

nodes-the-first-step-s-start = Начало первого шага (null — начало элемента).

nodes-the-last-step-s-end = Конец последнего шага (null — конец элемента).

nodes-the-values-type = Тип значений.

nodes-added-to-the-graph-s-51f1fea7 = Прибавляется к зерну графа.

nodes-the-templater-s-retime-mode = Режим перетайминга шаблонизатора.

nodes-when-it-starts-from-the = Когда начинается, от начала строки.

nodes-the-unit-s-text-while-6ff94710 = Текст элемента по умолчанию, если вход не подключён: обычный, с тегами или пустой.

nodes-write-the-line = Записывать строку.

nodes-its-layer = Слой строки.

nodes-the-unit-s-text-while-6fd78121 = Текст элемента по умолчанию, если текст или рисунок не подключены: обычный, с тегами или пустой.

nodes-stagger = Сдвиг по очереди

nodes-clip-gradient = Градиент обрезкой

nodes-each-unit-once-per-strip = Каждый элемент по разу на полосу его рамки, горизонтально или вертикально: прямоугольник \clip полосы (в целых пикселях, со стыковкой краёв) и цвет по градиенту.

nodes-array = Массив

nodes-each-unit-once-per-copy = Повторяет каждый элемент по сетке, по окружности или равномерно вдоль пути от его позиции. Угол задаётся в градусах (как в \frz).

nodes-particles = Частицы

nodes-each-unit-once-per-particle = Случайно распределяет копии каждого элемента по прямоугольнику или эллипсу с центром в элементе. Результат детерминирован для заданного зерна и строки на всех платформах.

nodes-highlights = Подсветки

nodes-each-syllable-or-character-once = Каждый слог или символ по разу на подсветку, как в режиме multi шаблонизатора: начало, конец и длительность подсветки. У фуриганы или строки одна собственная подсветка.

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = Только элементы, чей inline-fx ({"{"}\-name{"}"}, действует до следующего) совпадает с `fx`, как при модификаторе fx в шаблонизаторе. Символы наследуют inline-fx слога; у строки его нет.

nodes-what-the-karaoke-templater-s = Значения $variables шаблонизатора караоке для текущего элемента и его строки, округлённые по правилам шаблонизатора. Время слога отсчитывается от начала строки. line_alignment — первый \an строки или выравнивание её стиля.

nodes-source-tags = Исходные теги

nodes-the-unit-s-values-from = Значения элемента из тегов исходной строки, а при их отсутствии — из стиля.

nodes-works-out-a-number-from = Вычисляет число из входов с помощью выбранной операции.

nodes-step-times-the-place-index = Шаг, умноженный на позицию: index - 1 от начала, count - index от конца или расстояние от середины.

nodes-tag = Тег

nodes-one-override-tag-after-before = Добавляет один тег ASS после `before`.

nodes-several-override-tags-after-before = Добавляет несколько тегов ASS по порядку после «До». Каждая строка может использовать фиксированное значение или открывать входной порт.

nodes-move = Движение

nodes-fade = Затухание

nodes-fad-after-before = Тег \fad после `before`.

nodes-transform = Преобразование

nodes-t-over-tags-after-before = Добавляет \t для `tags` после `before` (включает t1 и t2 при включённом времени и ускорение, если оно не равно 1).

nodes-gradient = Градиент

nodes-the-colour-at-progress-0 = Цвет в точке прогресса (от 0 до 1) по равномерно распределённым опорным цветам.

nodes-audio-peaks = Пики аудио

nodes-shape = Фигура

nodes-a-vector-drawing = Векторный рисунок.

nodes-join = Объединение

nodes-build = Сборка

nodes-gathers-pieces-into-one-line = Собирает фрагменты в одну строку — от самого раннего начала до самого позднего конца. Если текст фрагмента не подключён, используется текст элемента из «Вывода».

nodes-emit = Вывод

nodes-group = Группа

nodes-group-input = Вход группы

nodes-inside-a-group-its-inputs = Предоставляет входы группы внутри самой группы.

nodes-group-output = Выход группы

nodes-inside-a-group-its-outputs = Собирает значения внутри группы в качестве её выходов.

nodes-lua = Lua

nodes-what-one-unit-is = Что считается одним элементом.

nodes-leave-out-units-with-no = Пропускать элементы с нулевой длительностью или состоящие только из пробелов.

nodes-keep-the-source-line-s = Сохранять первый блок тегов исходной строки и встроенные теги элемента; при совпадении теги графа имеют приоритет.

nodes-how-many-times = Сколько раз.

nodes-one-step-in-ms = Один шаг в мс.

nodes-how-many-strips = Количество полос.

nodes-strips-side-by-side-from = Полосы рядом слева направо или стопкой сверху вниз.

nodes-the-gradient-s-stops-as = Опорные цвета градиента в формате #RRGGBB (не менее одного).

nodes-added-to-the-box-on = Добавляется к рамке с каждой стороны в пикселях.

nodes-where-the-copies-go = Как располагаются копии.

nodes-grid-copies-in-a-row = Сетка: копий в ряду.

nodes-grid-rows = Сетка: число рядов.

nodes-grid-from-one-copy-to = Сетка: смещение между копиями в формате [по горизонтали, по вертикали].

nodes-circle-and-path-how-many = Окружность и путь: число копий.

nodes-circle-its-radius = Окружность: радиус.

nodes-circle-the-first-copy-s = Окружность: угол первой копии в градусах против часовой стрелки от направления вправо.

nodes-rotate-and-scale-the-copies = Поворачивать и масштабировать смещения копий вокруг позиции элемента.

nodes-degrees-counter-clockwise-to-rotate-2453e857 = Градусы против часовой стрелки для поворота смещений и прибавления к углу.

nodes-scale-the-offsets-in-percent = Масштабирование смещений в процентах.

nodes-how-many-particles = Количество частиц.

nodes-the-area-they-spread-over = Форма области распределения.

nodes-the-area-s-width = Ширина области.

nodes-the-area-s-height = Высота области.

nodes-one-layout-for-the-whole = Одно распределение на весь запуск, на строку, на элемент (одинаковое в повторах и кадрах) или на фрагмент.

nodes-the-span-s-start-null = Начало интервала (null — начало элемента).

nodes-the-span-s-end-null = Конец интервала (null — конец элемента).

nodes-the-window-in-ms-the = Окно усреднения в мс (0 отключает сглаживание).

nodes-whether-to-read-the-whole = Считывать весь интервал или точку в нём.

nodes-leave-out-highlights-with-no = Пропускать подсветки с нулевой длительностью.

nodes-the-inline-fx-name-empty = Имя inline-fx для отбора (пустое значение выбирает элементы без inline-fx).

nodes-the-number = Число.

nodes-the-text = Текст.

nodes-the-colour-as-rrggbb = Цвет в формате #RRGGBB.

nodes-across = По горизонтали.

nodes-down = По вертикали.

nodes-the-values-at-least-one = Значения (не менее одного).

nodes-the-place = Позиция.

nodes-the-operation = Операция.

nodes-the-first-operand = Первый операнд.

nodes-the-second-operand = Второй операнд.

nodes-the-third-operand = Третий операнд.

nodes-the-fourth-operand = Четвёртый операнд.

nodes-the-fifth-operand = Пятый операнд.

nodes-the-first-point = Первая точка.

nodes-the-second-point = Вторая точка.

nodes-the-easing-quadratic-for-ease = Кривая сглаживания (квадратичная) для операции «Плавность».

nodes-the-relation = Отношение сравнения.

nodes-the-easing-quadratic = Кривая сглаживания (квадратичная).

nodes-the-place-from-1 = Позиция, начиная с 1.

nodes-how-many-places = Всего позиций.

nodes-the-smallest-value = Наименьшее значение.

nodes-the-largest-value = Наибольшее значение.

nodes-0-any-value = Размер шага (0 — любое значение).

nodes-one-number-for-the-whole = Одно число на весь запуск, на строку, на элемент (одинаковое в повторах и кадрах) или на фрагмент.

nodes-added-to-the-start-sylpct = Прибавляется к началу (для sylpct — в процентах).

nodes-added-to-the-end-sylpct = Прибавляется к концу (для sylpct — в процентах).

nodes-where-the-first-unit-is = Где находится первый элемент.

nodes-the-time-between-places = Интервал времени между позициями.

nodes-the-tag-without-its-backslash = Имя тега без ведущей обратной косой черты.

nodes-its-number = Числовое значение.

nodes-its-point-as-x-y = Точка в формате [x, y].

nodes-its-second-point = Вторая точка.

nodes-its-colour-as-rrggbb = Цвет в формате #RRGGBB.

nodes-its-alpha-0-opaque-to = Прозрачность: от 0 (непрозрачный) до 255.

nodes-its-text = Текст.

nodes-vector-drawing-commands-for-clip = Команды векторного рисунка для clip или iclip.

nodes-seven-fade-values-a1-a2 = Семь значений затухания: a1, a2, a3 (0–255) и t1, t2, t3, t4 (мс).

nodes-the-tag-rows-each-a = Строки тегов: тег, значение и необязательный флаг входного порта.

nodes-where-it-starts-as-x = Начальная точка в формате [x, y].

nodes-where-it-ends = Конечная точка.

nodes-write-t1-and-t2 = Записывать t1 и t2.

nodes-when-it-ends = Когда заканчивается.

nodes-read-from-and-to-as = Считать «от» и «до» смещениями от позиции элемента с учётом поворота и масштаба.

nodes-degrees-counter-clockwise-to-rotate-e203cccf = Градусы против часовой стрелки для поворота смещений.

nodes-move-the-whole-line-with = Двигать всю строку тегом \move или каждый фрагмент внутри «Сборки» через его тень.

nodes-points-along-the-path-as = Точки пути в формате x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = Выражение Lua, возвращающее x, y по t (от 0 до 1), index, count и u.

nodes-how-steps-share-the-piece = Как шаги делят время фрагмента: по длине или равномерно.

nodes-the-fade-in-in-ms = Время появления в мс.

nodes-the-fade-out-in-ms = Время затухания в мс.

nodes-the-acceleration = Ускорение.

nodes-the-stops-as-rrggbb-at = Опорные цвета в формате #RRGGBB (не менее одного).

nodes-how-far-along = Позиция на отрезке.

nodes-the-drawing-commands = Команды рисунка.

nodes-the-p-scale = Масштаб \p.

nodes-what-one-built-line-holds = Что содержит одна собранная строка: все фрагменты исходной строки или фрагменты одного элемента.

nodes-what-each-piece-means-for = Что означает «Каждый фрагмент» для «Случайного числа» и «Частиц» внутри этой «Сборки».

nodes-added-to-the-graph-s-3e1738af = Прибавляется к зерну графа для нод внутри этой «Сборки».

nodes-its-place-among-the-emits = Порядок среди выводов для одного элемента; при равенстве сохраняется порядок графа.

nodes-the-inner-nodes-and-wires = Внутренние ноды и связи.

nodes-the-ports-each-a-name = Порты: имя и тип каждого порта.

nodes-its-inputs-each-a-name = Входы: имя и тип каждого порта.

nodes-a-plus-b = A плюс B.

nodes-a-minus-b = A минус B.

nodes-a-times-b = A умножить на B.

nodes-a-divided-by-b = A разделить на B.

nodes-what-is-left-of-a = Остаток от деления A на B.

nodes-a-to-the-power-of = A в степени B.

nodes-the-smaller-of-a-and = Меньшее из A и B.

nodes-the-larger-of-a-and = Большее из A и B.

nodes-rounds-a-down-to-a = Округляет A вниз до целого.

nodes-rounds-a-up-to-a = Округляет A вверх до целого.

nodes-rounds-a-to-the-nearest = Округляет A до ближайшего целого; половины округляются вверх.

nodes-a-without-its-sign = Модуль A (без знака).

nodes-a-with-its-sign-flipped = A с противоположным знаком.

nodes-the-sine-of-a-degrees = Синус A градусов с округлением до 6 знаков после запятой.

nodes-the-cosine-of-a-degrees = Косинус A градусов с округлением до 6 знаков после запятой.

nodes-keeps-value-between-low-and = Ограничивает Value диапазоном от Low до High.

nodes-the-point-t-of-the = Точка на доле T от A к B: 0 даёт A, 1 даёт B.

nodes-moves-value-from-one-range = Переносит Value из одного диапазона в соответствующую позицию другого.

nodes-rounds-value-to-the-nearest = Округляет Value до ближайшего кратного Step.

nodes-1-when-a-is-above = Возвращает 1, если A больше 0, −1, если меньше 0, или 0.

nodes-the-part-of-a-after = Дробная часть A.

nodes-the-square-root-of-a = Квадратный корень из A. Для чисел меньше 0 возвращает 0 и сообщает о проблеме.

nodes-the-natural-log-of-a = Натуральный логарифм A с округлением до 6 знаков после запятой. Для чисел 0 и меньше возвращает 0 и сообщает о проблеме.

nodes-raises-e-to-the-power = Возводит e в степень A с округлением до 6 знаков после запятой.

nodes-the-tangent-of-a-degrees = Тангенс A градусов с округлением до 6 знаков после запятой.

nodes-the-angle-of-the-point = Угол точки (X, Y) в градусах против часовой стрелки от оси вправо, с округлением до 6 знаков после запятой.

nodes-how-far-it-is-from = Расстояние от From до To.

nodes-the-direction-from-from-to = Направление от From к To в градусах, как в \frz: вверх и вправо — 45.

nodes-rises-smoothly-from-low-to = Плавно поднимается от Low к High и обратно при изменении Phase от 0 до 1, затем повторяется.

nodes-rises-straight-from-low-to-e663593c = Линейно поднимается от Low к High и обратно при изменении Phase от 0 до 1, затем повторяется.

nodes-low-for-the-first-half = Low в первой половине при изменении Phase от 0 до 1, High — во второй, затем повторяется.

nodes-rises-straight-from-low-to-71f1ecad = Линейно поднимается от Low к High при изменении Phase от 0 до 1, затем скачком возвращается к Low.

nodes-keeps-t-between-0-and = Ограничивает T диапазоном от 0 до 1 и применяет кривую сглаживания.

nodes-the-graph-s-seed = Зерно графа

nodes-each-line = Каждая строка

nodes-each-unit = Каждый элемент

nodes-each-piece = Каждый фрагмент

nodes-span = Весь интервал

nodes-start = Начало

nodes-middle = Середина

nodes-end = Конец

nodes-the-code = Код.

nodes-its-outputs = Выходы.

nodes-units = Элементы

nodes-values = Значения

nodes-math = Математика

nodes-time = Время

nodes-tags = Теги

nodes-colours = Цвета

nodes-audio = Аудио

nodes-drawings = Рисунки

nodes-output = Вывод

nodes-groups = Группы

nodes-text-to-drawing = Текст в рисунок

nodes-the-text-unwired-the-unit = Текст (если не подключён — собственный текст элемента), отрисованный шрифтом стиля строки в масштабе \p1 от левого верхнего угла, как в text_to_shape из Yutils. width и height соответствуют размерам текста.

nodes-combine-drawings = Объединить рисунки

nodes-a-and-b-combined-each = Объединяет рисунки a и b (объединение, вычитание b из a, пересечение или исключение). Сохраняет масштаб \p каждого входа и выдаёт результат в \p1.

nodes-how-to-combine-them = Способ объединения.

nodes-group-arithmetic = Арифметика
nodes-group-rounding = Округление
nodes-group-comparison = Сравнение
nodes-group-waves-trig = Волны и тригонометрия
nodes-group-curves-mapping = Кривые и преобразование диапазонов
nodes-group-points = Точки
nodes-group-retime-line = Строка
nodes-group-retime-syl = Слог
nodes-group-retime-absolute = Абсолютное
nodes-group-tag-position = Позиция и расположение
nodes-group-tag-colour = Цвет и прозрачность
nodes-group-tag-border = Контур и тень
nodes-group-tag-font = Шрифт и масштаб
nodes-group-tag-transform = Преобразование и обрезка
nodes-group-tag-karaoke = Караоке

nodes-choice-precision-auto = Авто (по тегу)
nodes-choice-precision-0 = Целые числа (0)
nodes-choice-precision-1 = 1 знак
nodes-choice-precision-2 = 2 знака
nodes-choice-precision-3 = 3 знака
nodes-choice-precision-4 = 4 знака
nodes-choice-precision-5 = 5 знаков
nodes-choice-precision-6 = 6 знаков

nodes-choice-unit-syl = Слог
nodes-choice-unit-line = Строка
nodes-choice-unit-char = Символ
nodes-choice-unit-furi = Фуригана
nodes-choice-direction-across = По горизонтали (слева направо)
nodes-choice-direction-down = По вертикали (сверху вниз)
nodes-choice-shape-grid = Сетка
nodes-choice-shape-circle = Окружность
nodes-choice-shape-path = Путь
nodes-choice-area-rectangle = Прямоугольник
nodes-choice-area-ellipse = Эллипс
nodes-choice-noise-gradient = Градиентный шум
nodes-choice-noise-value = Шумовая решётка (value)
nodes-choice-space-screen = Экран
nodes-choice-space-unit = Элемент
nodes-choice-pattern-stripes = Полосы
nodes-choice-pattern-checkers = Шахматная доска
nodes-choice-pattern-rings = Кольца
nodes-choice-pattern-linear = Линейный градиент
nodes-choice-pattern-radial = Радиальный градиент
nodes-choice-region-line = Рамка строки
nodes-choice-region-unit = Рамка элемента
nodes-choice-region-frame = Весь кадр
nodes-choice-trace-smooth = Плавно
nodes-choice-trace-blocky = Ступенчато
nodes-choice-layers-stacked = С наложением
nodes-choice-layers-banded = Полосами
nodes-choice-cells-distance = Расстояние до ближайшей точки
nodes-choice-cells-edge = Границы между ячейками
nodes-choice-cells-cell = Одно значение на ячейку
nodes-choice-mix-mix = Смешать
nodes-choice-mix-add = Сложить
nodes-choice-mix-multiply = Умножить
nodes-choice-mix-minimum = Минимум
nodes-choice-mix-maximum = Максимум
nodes-choice-image-luma = Яркость
nodes-choice-image-alpha = Альфа
nodes-choice-image-red = Красный
nodes-choice-image-green = Зелёный
nodes-choice-image-blue = Синий
nodes-choice-image-once = Один раз
nodes-choice-image-tile = Замостить
nodes-choice-type-number = Число
nodes-choice-type-text = Текст
nodes-choice-type-colour = Цвет
nodes-choice-type-alpha = Альфа
nodes-choice-type-time = Время
nodes-choice-ease-linear = Линейная
nodes-choice-ease-in = Плавный старт
nodes-choice-ease-out = Плавное окончание
nodes-choice-ease-in-out = Плавный старт и окончание
nodes-choice-cmp-less = Меньше (<)
nodes-choice-cmp-less-or-equal = Меньше или равно (≤)
nodes-choice-cmp-equal = Равно (=)
nodes-choice-cmp-not-equal = Не равно (≠)
nodes-choice-cmp-greater-or-equal = Больше или равно (≥)
nodes-choice-cmp-greater = Больше (>)
nodes-choice-calc-add = Сложение (+)
nodes-choice-calc-subtract = Вычитание (−)
nodes-choice-calc-multiply = Умножение (×)
nodes-choice-calc-divide = Деление (÷)
nodes-choice-calc-modulo = Остаток от деления
nodes-choice-calc-power = Степень
nodes-choice-calc-square-root = Квадратный корень
nodes-choice-calc-log = Натуральный логарифм
nodes-choice-calc-exp = Экспонента
nodes-choice-calc-absolute = Модуль
nodes-choice-calc-negate = Смена знака
nodes-choice-calc-sign = Знак числа
nodes-choice-calc-floor = Округлить вниз
nodes-choice-calc-ceil = Округлить вверх
nodes-choice-calc-round = Округлить
nodes-choice-calc-fraction = Дробная часть
nodes-choice-calc-snap = Привязка к шагу
nodes-choice-calc-minimum = Минимум
nodes-choice-calc-maximum = Максимум
nodes-choice-calc-clamp = Ограничить диапазон
nodes-choice-calc-sine = Синус
nodes-choice-calc-cosine = Косинус
nodes-choice-calc-tangent = Тангенс
nodes-choice-calc-atan2 = Угол (atan2)
nodes-choice-calc-wave-sine = Синусоида
nodes-choice-calc-wave-triangle = Треугольная волна
nodes-choice-calc-wave-square = Прямоугольная волна
nodes-choice-calc-wave-saw = Пилообразная волна
nodes-choice-calc-lerp = Линейная интерполяция
nodes-choice-calc-map-range = Перенос диапазона
nodes-choice-calc-ease = Плавность
nodes-choice-calc-distance = Расстояние между точками
nodes-choice-calc-angle = Угол между точками
nodes-choice-retime-line = Вся строка
nodes-choice-retime-preline = До строки
nodes-choice-retime-postline = После строки
nodes-choice-retime-syl = Слог
nodes-choice-retime-presyl = До слога
nodes-choice-retime-postsyl = После слога
nodes-choice-retime-start2syl = От начала строки до слога
nodes-choice-retime-syl2end = От слога до конца строки
nodes-choice-retime-sylpct = Процент слога
nodes-choice-retime-set = Задать начало и конец
nodes-choice-stagger-centre = Центр
nodes-choice-move-line = Строка (\move)
nodes-choice-move-pieces = Фрагменты (путь тени)
nodes-choice-timing-by-length = По длине
nodes-choice-timing-even = Равномерные шаги
nodes-choice-combine-unite = Объединить
nodes-choice-combine-subtract = Вычесть
nodes-choice-combine-intersect = Пересечь
nodes-choice-combine-exclude = Исключить
nodes-choice-unit-text-stripped = Обычный текст
nodes-choice-unit-text-raw = Исходный текст с тегами
nodes-choice-unit-text-none = Без текста
nodes-choice-tag-an = Выравнивание (\an)
nodes-choice-tag-a = Устаревшее выравнивание (\a)
nodes-choice-tag-pos = Позиция (\pos)
nodes-choice-tag-org = Точка опоры (\org)
nodes-choice-tag-q = Стиль переноса (\q)
nodes-choice-tag-pbo = Смещение базовой линии рисунка (\pbo)
nodes-choice-tag-c = Основной цвет (\c)
nodes-choice-tag-1c = Основной цвет (\1c)
nodes-choice-tag-2c = Вторичный цвет (\2c)
nodes-choice-tag-3c = Цвет контура (\3c)
nodes-choice-tag-4c = Цвет тени (\4c)
nodes-choice-tag-alpha = Общая прозрачность (\alpha)
nodes-choice-tag-1a = Прозрачность заливки (\1a)
nodes-choice-tag-2a = Вторичная прозрачность (\2a)
nodes-choice-tag-3a = Прозрачность контура (\3a)
nodes-choice-tag-4a = Прозрачность тени (\4a)
nodes-choice-tag-fade = Сложное затухание (\fade)
nodes-choice-tag-bord = Контур (\bord)
nodes-choice-tag-xbord = Горизонтальный контур (\xbord)
nodes-choice-tag-ybord = Вертикальный контур (\ybord)
nodes-choice-tag-shad = Глубина тени (\shad)
nodes-choice-tag-xshad = Горизонтальная тень (\xshad)
nodes-choice-tag-yshad = Вертикальная тень (\yshad)
nodes-choice-tag-be = Размытие краёв (\be)
nodes-choice-tag-blur = Размытие по Гауссу (\blur)
nodes-choice-tag-fn = Название шрифта (\fn)
nodes-choice-tag-fs = Размер шрифта (\fs)
nodes-choice-tag-fscx = Масштаб по горизонтали (\fscx)
nodes-choice-tag-fscy = Масштаб по вертикали (\fscy)
nodes-choice-tag-fsp = Межбуквенный интервал (\fsp)
nodes-choice-tag-b = Полужирный (\b)
nodes-choice-tag-i = Курсив (\i)
nodes-choice-tag-u = Подчёркнутый (\u)
nodes-choice-tag-s = Зачёркнутый (\s)
nodes-choice-tag-fe = Кодировка шрифта (\fe)
nodes-choice-tag-r = Сброс стиля (\r)
nodes-choice-tag-fr = Поворот (\fr)
nodes-choice-tag-frx = Поворот по X (\frx)
nodes-choice-tag-fry = Поворот по Y (\fry)
nodes-choice-tag-frz = Поворот по Z (\frz)
nodes-choice-tag-fax = Наклон по X (\fax)
nodes-choice-tag-fay = Наклон по Y (\fay)
nodes-choice-tag-clip = Обрезка (\clip)
nodes-choice-tag-iclip = Инверсная обрезка (\iclip)
nodes-choice-tag-p = Масштаб рисунка (\p)
nodes-choice-tag-raw = Произвольные теги
nodes-choice-tag-k = Караоке (\k)
nodes-choice-tag-kf = Плавная заливка караоке (\kf)
nodes-choice-tag-ko = Контур караоке (\ko)
nodes-choice-tag-K = Плавная заливка караоке (\K)
nodes-choice-tag-kt = Время караоке (\kt)
nodes-choice-search-placeholder = Поиск вариантов…
nodes-choice-no-matches = Подходящих вариантов нет
nodes-field-a = A
nodes-field-accel = Ускорение
nodes-field-alpha = Альфа
nodes-field-amount = Доля
nodes-field-anchor = Привязка
nodes-field-angle = Угол
nodes-field-area = Область
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = Ячейка
nodes-field-code = Код
nodes-field-colour = Цвет
nodes-field-colours = Цвета
nodes-field-columns = Столбцы
nodes-field-count = Количество
nodes-field-d = D
nodes-field-detail = Детализация
nodes-field-direction = Направление
nodes-field-drawing = Рисунок
nodes-field-e = E
nodes-field-ease = Плавность
nodes-field-end = Конец
nodes-field-end-offset = Смещение конца
nodes-field-fade = Затухание
nodes-field-fade-in = Появление
nodes-field-fade-out = Затухание
nodes-field-from = От
nodes-field-fx = Эффект
nodes-field-height = Высота
nodes-field-high = Верх
nodes-field-index = Индекс
nodes-field-invert = Инверсия
nodes-field-jitter = Разброс
nodes-field-keep-tags = Сохранять теги
nodes-field-kind = Тип
nodes-field-layer = Слой
nodes-field-layers = Слои
nodes-field-levels = Уровни
nodes-field-low = Низ
nodes-field-max = Макс.
nodes-field-min = Мин.
nodes-field-mode = Режим
nodes-field-octaves = Октавы
nodes-field-offset = Смещение
nodes-field-op = Операция
nodes-field-order = Порядок
nodes-field-channel = Канал
nodes-field-file = Файл
nodes-field-repeat = Повтор
nodes-field-output = Выход
nodes-field-p = Масштаб рисунка
nodes-field-padding = Поля
nodes-field-path = Путь
nodes-field-path-expression = Выражение пути
nodes-field-per = На
nodes-field-period = Период
nodes-field-point = Точка
nodes-field-point2 = Вторая точка
nodes-field-precision = Точность
nodes-field-progress = Прогресс
nodes-field-q = Стиль переноса
nodes-field-radius = Радиус
nodes-field-ratio = Доля
nodes-field-region = Область
nodes-field-relative = Относительно
nodes-field-rotation = Поворот
nodes-field-roughness = Шероховатость
nodes-field-rows = Строки
nodes-field-scale = Масштаб
nodes-field-scope = Область действия
nodes-field-seed = Зерно
nodes-field-shape = Фигура
nodes-field-size = Размер
nodes-field-skip-blank = Пропускать пустые
nodes-field-smoothing = Сглаживание
nodes-field-space = Пространство
nodes-field-spacing = Шаг
nodes-field-start = Начало
nodes-field-start-angle = Начальный угол
nodes-field-start-offset = Смещение начала
nodes-field-step = Шаг
nodes-field-strips = Полосы
nodes-field-t1 = Время начала
nodes-field-t2 = Время окончания
nodes-field-tag = Тег
nodes-field-tags = Теги
nodes-field-text = Текст
nodes-field-threshold = Порог
nodes-field-time = Время
nodes-field-timed = По времени
nodes-field-timing = Тайминг
nodes-field-to = До
nodes-field-tolerance = Допуск
nodes-field-type = Тип
nodes-field-unit = Элемент
nodes-field-unit-text = Текст элемента
nodes-field-value = Значение
nodes-field-values = Значения
nodes-field-when = Когда
nodes-field-width = Ширина
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = Число знаков после запятой для сгенерированных чисел в тегах («Авто» использует значения по умолчанию для каждого тега).

nodes-texture-levels = Уровни текстуры
nodes-each-unit-once-per-level = Каждый элемент по разу на уровень текстуры с трассировкой области в рисунки: уровень k покрывает область, где текстура не ниже порога («С наложением») или только до следующего порога («Полосами»). Пустой уровень не создаёт элемент. Рисунки строятся в пикселях скрипта для \an7\pos(0,0).
nodes-how-many-levels = Количество уровней.
nodes-the-levels-colours-as-a = Цвета уровней в виде градиента #RRGGBB (не менее одного).
nodes-what-area-is-traced-the = Трассируемая область: рамка строки, рамка самого элемента (обе расширены на поля) или всё разрешение скрипта.
nodes-added-to-a-line-or = Добавляется к рамке строки или элемента со всех сторон в пикселях.
nodes-the-sampling-grid-s-step = Шаг сетки выборки в пикселях.
nodes-how-far-a-simplified-outline = Допустимое отклонение упрощённого контура в пикселях.
nodes-traced-outlines-or-one-rectangle = Трассированные контуры или по прямоугольнику на ряд ячеек одного уровня.
nodes-each-level-on-top-of = Каждый уровень поверх предыдущего или каждый пиксель только в одном уровне.
nodes-the-drawings-p-scale = Масштаб \p рисунков.
nodes-trace = Трассировка
nodes-where-a-texture-is-at = Область, где текстура не ниже порога, трассированная в один рисунок (как уровень в «Уровнях текстуры»): для «Объединить рисунки», пути «Массива» или тега \clip. Рисунки строятся в пикселях скрипта.
nodes-the-value-from-which-the = Значение, начиная с которого точка попадает внутрь.
nodes-noise = Шум
nodes-seeded-noise-from-0-to = Шум с зерном от 0 до 1: улучшенный градиентный шум или шумовая решётка, просуммированные по октавам. Подключение «Времени» сдвигает шум вдоль третьей оси. Одинаковые зерно графа, нода и область дают одну текстуру при каждом запуске и на любой платформе.
nodes-where-the-noise-is-along = Положение шума вдоль третьей оси в мс.
nodes-moves-the-pattern-by-this = Сдвигает узор на указанное число пикселей перед выборкой.
nodes-improved-gradient-noise-or-value = Улучшенный градиентный шум или шумовая решётка.
nodes-pixels-per-feature = Пикселей на элемент шума.
nodes-octaves-summed-1-plain-noise = Число суммируемых октав (1 — обычный шум).
nodes-each-octave-s-strength-against = Вклад каждой следующей октавы относительно предыдущей.
nodes-each-octave-s-frequency-against = Частота каждой следующей октавы относительно предыдущей.
nodes-the-ms-one-unit-of = Длительность в мс на одну единицу изменения шума.
nodes-one-pattern-for-the-whole = Один узор на весь запуск, на строку, на элемент или на фрагмент.
nodes-sample-at-script-pixels-so = Выборка в координатах скрипта (узор неподвижен) или элемента (узор движется вместе с ним).
nodes-pattern = Узор
nodes-an-exact-pattern-from-0 = Точный узор со значениями от 0 до 1: полосы, шахматная доска, кольца либо линейный или радиальный градиент от `from` (0) до `to` (1).
nodes-the-pattern = Тип узора.
nodes-pixels-per-repeat = Пикселей на период.
nodes-degrees-counter-clockwise = Градусы против часовой стрелки.
nodes-the-share-of-each-repeat = Доля периода со значением 1 (для полос, шахматной доски и колец).
nodes-where-a-linear-or-radial-fc616378 = Точка со значением 0 для линейного/радиального градиента или центр колец.
nodes-where-a-linear-or-radial-9360ed86 = Точка со значением 1 для линейного или радиального градиента.
nodes-sample = Выборка
nodes-a-texture-s-value-at = Значение текстуры в точке от 0 до 1.
nodes-where-to-read-the-texture = Координаты чтения текстуры в пикселях скрипта.
nodes-cells = Ячейки
nodes-seeded-cell-noise-from-0 = Ячеистый шум с зерном от 0 до 1: по одной смещённой точке на ячейку; даёт расстояние до ближайшей точки, границы между ячейками (разность расстояний до второй и первой ближайших точек) или постоянное значение на ячейку.
nodes-pixels-per-cell = Пикселей на ячейку.
nodes-how-far-each-point-may = Максимальное смещение точки от центра ячейки (0 — регулярная сетка).
nodes-the-distance-to-the-nearest = Расстояние до ближайшей точки, границы между ячейками или одно значение на ячейку.
nodes-mix = Смешивание
nodes-two-textures-combined-point-by = Поточечное объединение двух текстур с ограничением от 0 до 1: смешивание по доле, сложение, умножение, минимум или максимум.
nodes-how-much-of-b-0 = Доля текстуры b: 0 даёт a, 1 даёт b.
nodes-adjust = Коррекция
nodes-a-texture-s-values-with = Переносит значения текстуры из диапазона «Низ–Верх» в 0–1 с ограничением и необязательной инверсией.
nodes-the-value-that-becomes-0 = Значение, которое станет 0.
nodes-the-value-that-becomes-1 = Значение, которое станет 1.
nodes-turn-0-into-1-and = Превратить 0 в 1, а 1 в 0.
nodes-image = Изображение
nodes-an-image-file-beside-the = Считывает файл изображения рядом с документом (от 0 до 1) для трассировки в векторные рисунки. Не экспортируется в строки шаблона.
nodes-relative-path-to-an-image = Относительный путь к файлу изображения рядом с документом.
nodes-image-size-as-a-percentage = Размер изображения в процентах от его пикселей.
nodes-which-channel-of-the-image = Какой канал изображения считывать.
nodes-place-the-image-once-or = Разместить изображение один раз или замостить в обоих направлениях.
nodes-textures = Текстуры
