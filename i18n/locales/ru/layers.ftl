layers-turn-on-glow-border-or = Включите свечение, контур или тень.

layers-select-the-lines-to-build = Выберите строки, под которыми нужно создать слои.

layers-at-most-glow-layer-s =
    { $count ->
        [one] За раз можно создать не более { $count } слоя свечения.
        [few] За раз можно создать не более { $count } слоёв свечения.
        [many] За раз можно создать не более { $count } слоёв свечения.
       *[other] За раз можно создать не более { $count } слоёв свечения.
    }

layers-a-shadow-can-have-at =
    { $count ->
        [one] Для тени поддерживается не более { $count } шага. Уменьшите число шагов.
        [few] Для тени поддерживается не более { $count } шагов. Уменьшите число шагов.
        [many] Для тени поддерживается не более { $count } шагов. Уменьшите число шагов.
       *[other] Для тени поддерживается не более { $count } шагов. Уменьшите число шагов.
    }

layers-that-builds-more-than-line =
    { $count ->
        [one] Будет создано больше { $count } строки. Выберите меньше строк.
        [few] Будет создано больше { $count } строк. Выберите меньше строк.
        [many] Будет создано больше { $count } строк. Выберите меньше строк.
       *[other] Будет создано больше { $count } строк. Выберите меньше строк.
    }

layers-nothing-to-build-for-the = Для выбранных строк нечего создавать.

layers-builds-line-s-under-line =
    { $count ->
        [one] Создаст { $count } строку под строкой { $arg1 }.
        [few] Создаст { $count } строки под строкой { $arg1 }.
        [many] Создаст { $count } строк под строкой { $arg1 }.
       *[other] Создаст { $count } строки под строкой { $arg1 }.
    }

layers-it-moves-up-from-layer = Она переместится со слоя { $arg1 } на слой { $arg2 }.

layers-builds-line-s-under-the =
    { $count ->
        [one] Создаст { $count } строку под выбранными строками.
        [few] Создаст { $count } строки под выбранными строками.
        [many] Создаст { $count } строк под выбранными строками.
       *[other] Создаст { $count } строки под выбранными строками.
    }

layers-each-moves-up-by-the = Каждая сдвинется вверх на число созданных под ней слоёв.

layers-line-s-have-no-border =
    { $count ->
        [one] У { $count } строки нет контура — слой контура будет пропущен.
        [few] У { $count } строк нет контура — слой контура будет пропущен.
        [many] У { $count } строк нет контура — слой контура будет пропущен.
       *[other] У { $count } строк нет контура — слой контура будет пропущен.
    }

layers-line-s-have-a-shadow =
    { $count ->
        [one] У { $count } строки тень меньше 1 пикс. — слой тени будет пропущен.
        [few] У { $count } строк тень меньше 1 пикс. — слой тени будет пропущен.
        [many] У { $count } строк тень меньше 1 пикс. — слой тени будет пропущен.
       *[other] У { $count } строк тень меньше 1 пикс. — слой тени будет пропущен.
    }

layers-line-layer-is-shown-with = Строка { $arg1 } (слой { $arg2 }) перекрывается со строкой { $arg3 } и находилась выше неё. Создание слоёв под строкой { $arg3 } перекроет её.

layers-the-layers-can-t-be = Здесь нельзя создать слои.

layers-build-layers-once-from-blur = Сначала выполните «Слои размытия и свечения…», чтобы задать параметры.

layers-built-layer-line-s =
    { $count ->
        [one] Создана { $count } строка слоя
        [few] Создано { $count } строки слоя
        [many] Создано { $count } строк слоя
       *[other] Создано { $count } строки слоя
    }

layers-blur-and-glow-layers = Слои размытия и свечения

layers-line = Строка

layers-glow = Свечение

layers-blurred-copies-under-each-line = Размытые копии под каждой строкой

layers-blur = Размытие

layers-border = Контур

layers-colour = Цвет

layers-alpha = Альфа

layers-glow-blur = Размытие свечения { $arg1 }

layers-glow-border-added-to-the = Контур свечения { $arg1 } (прибавляется к контуру строки)

layers-glow-colour-the-line-s = Цвет свечения { $arg1 } (используется цвет контура строки)

layers-glow-colour = Цвет свечения { $arg1 }

layers-glow-alpha-hex = Альфа свечения { $arg1 } (hex)

layers-remove-glow = Удалить свечение { $arg1 }

layers-add-a-glow-layer = Добавить слой свечения

layers-the-border-on-its-own = Отдельный слой контура с размытием, независимым от заливки

layers-under-the-border = Под контуром

layers-border-colour = Цвет контура

layers-transparent = Прозрачный

layers-a-thin-fill-coloured-border = Тонкий контур цвета заливки, закрывающий зазор под размытием

layers-border-blur = Размытие контура

layers-line-s = Как у строки

layers-the-fill-keeps-the-line = Заливка сохраняет размытие строки.

layers-hide-the-fill-under-the = Скрывать заливку под контуром во время затухания

layers-fade-transition-ms = Переход затухания (мс)

layers-ms = мс

layers-second-border = Второй контур

layers-second-border-width = Толщина второго контура

layers-second-border-colour-the-line = Цвет второго контура (используется цвет заливки строки)

layers-second-border-colour = Цвет второго контура

layers-shadow = Тень

layers-a-3d-shadow-of-stacked = Объёмная тень из наложенных копий

layers-steps = Шаги

layers-auto = Авто

layers-auto-one-a-pixel-of = Авто: по одному шагу на пиксель смещения тени каждой строки

layers-nearest-copy-the-line-s = Цвет ближайшей копии (используется цвет тени строки)

layers-nearest-copy-colour = Цвет ближайшей копии

layers-farthest-copy-the-line-s = Цвет дальней копии (используется цвет тени строки)

layers-farthest-copy-colour = Цвет дальней копии

layers-nearest-copy-alpha-hex = Альфа ближайшей копии (hex)

layers-farthest-copy-alpha-hex = Альфа дальней копии (hex)

layers-blur-where-a-line-has = Размытие по умолчанию для строк без него

layers-preview-on-video = Предпросмотр на видео

layers-build-layers = Создать слои

layers-cancel = Отмена
