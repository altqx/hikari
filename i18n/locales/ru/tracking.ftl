tracking-line = Строка { $arg1 }

tracking-lines = Строки { $arg1 }–{ $arg2 }

tracking-paste-the-power-pin-data = Вставьте данные Power-Pin, экспортированные из After Effects или Blender. Кнопка «Применить» считывает четыре угла CC Power Pin.

tracking-this-isn-t-power-pin = Некорректные данные Power-Pin: углы CC Power Pin не найдены.

tracking-select-the-lines-to-track = Выберите строки для трекинга.

tracking-the-data-has-frame-s-0ec48f10 =
    { $count ->
        [one] Данные охватывают { $count } кадр, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки, попадающие в отслеженные кадры.
        [few] Данные охватывают { $count } кадра, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки, попадающие в отслеженные кадры.
        [many] Данные охватывают { $count } кадров, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки, попадающие в отслеженные кадры.
       *[other] Данные охватывают { $count } кадра, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки, попадающие в отслеженные кадры.
    }

tracking-no-selected-line-is-shown = Ни одна из выбранных строк не видна в кадре { $arg1 }.

tracking-lines-overlap-but-line-isn = Выбранные строки пересекаются, но строка { $arg1 } не видна в кадре { $arg2 }. Выберите кадр, где видны все строки, или применяйте данные по одной строке.

tracking-tracked-at-but-the-video = Трекинг выполнен при { $arg1 } × { $arg2 }, а разрешение видео — { $arg3 } × { $arg4 }. Углы будут масштабированы под размер видео.

tracking-frame-s-at-fps-tracked =
    { $count ->
        [one] { $count } кадр при { $arg1 } кадр/с, трекинг при { $arg2 } × { $arg3 }. Покрывает кадры выделения { $arg4 }–{ $arg5 }.
        [few] { $count } кадра при { $arg1 } кадр/с, трекинг при { $arg2 } × { $arg3 }. Покрывает кадры выделения { $arg4 }–{ $arg5 }.
        [many] { $count } кадров при { $arg1 } кадр/с, трекинг при { $arg2 } × { $arg3 }. Покрывает кадры выделения { $arg4 }–{ $arg5 }.
       *[other] { $count } кадра при { $arg1 } кадр/с, трекинг при { $arg2 } × { $arg3 }. Покрывает кадры выделения { $arg4 }–{ $arg5 }.
    }

tracking-frame-s-covers-the-selection =
    { $count ->
        [one] { $count } кадр. Покрывает кадры выделения { $arg1 }–{ $arg2 }.
        [few] { $count } кадра. Покрывает кадры выделения { $arg1 }–{ $arg2 }.
        [many] { $count } кадров. Покрывает кадры выделения { $arg1 }–{ $arg2 }.
       *[other] { $count } кадра. Покрывает кадры выделения { $arg1 }–{ $arg2 }.
    }

tracking-a-line-can-t-be = Не удалось применить трекинг к строке: не удаётся измерить текст или плоскость перспективы вырождена.

tracking-power-pin-data = Данные Power-Pin

tracking-relative-to-frame = Относительно кадра

tracking-of-video-frame = из { $arg1 } · кадр видео { $arg2 }

tracking-origin = Начало координат

tracking-centre = Центр

tracking-no = Без { $arg1 }

tracking-keep = Сохранить

tracking-fit-flat-lines-to-the = Сначала вписать плоские строки в плоскость

tracking-move-clips-with-the-plane = Перемещать обрезку вместе с плоскостью

tracking-scale-outline-and-shadow = Масштабировать контур и тень

tracking-the-plane-is-saved-with = Плоскость сохраняется вместе с каждой строкой для инструмента «Перспектива» и извлечения трека перспективы.

tracking-frames-3b0f5b9f = { $arg1 } · кадры { $arg2 }–{ $arg3 }

tracking-the-lines-changed = Эти строки изменились после чтения.

tracking-the-lines-are-gone = Этих строк больше нет в документе.

tracking-the-video-changed = Видео изменилось после чтения этих строк.

tracking-the-lines-are-in-another-tab = Эти строки находятся на вкладке, которая сейчас не показана.

tracking-read-the-lines-again = Прочитать строки снова

tracking-use-the-selected-lines = Использовать выбранные строки

tracking-use-the-current-frame = Использовать текущий кадр

tracking-the-video-is-on-no-frame = Видео стоит не на кадре этих строк.

tracking-applied-to-line-s =
    { $count ->
        [one] Применено к { $count } строке.
        [few] Применено к { $count } строкам.
        [many] Применено к { $count } строкам.
       *[other] Применено к { $count } строкам.
    }

tracking-apply = Применить

tracking-cancel = Отмена

tracking-position = Позиция

tracking-scale = Масштаб

tracking-rotation = Поворот

tracking-select-two-or-more-lines-4fb3b220 = Выберите как минимум две последовательные однокадровые строки.

tracking-line-isn-t-the-next = Строка { $arg1 } не продолжает надпись: каждая строка должна длиться ровно один кадр сразу после предыдущей и иметь тот же текст и слой.

tracking-line-is-animated-t-move = Строка { $arg1 } анимирована (\t, \move, \fad или караоке). Продлевать можно только статичные покадровые строки.

tracking-line-has-no-pos = В строке { $arg1 } отсутствует тег \pos.

tracking-the-video-has-fewer-than =
    { $count ->
        [one] В видео меньше { $count } кадра до строки { $arg1 }.
        [few] В видео меньше { $count } кадров до строки { $arg1 }.
        [many] В видео меньше { $count } кадров до строки { $arg1 }.
       *[other] В видео меньше { $count } кадров до строки { $arg1 }.
    }

tracking-the-lines-can-t-be = Не удалось продлить эти строки.

tracking-paste-the-after-effects-keyframe = Вставьте данные ключевых кадров After Effects, экспортированные из Mocha или Blender. Кнопка «Применить» считывает Position, Scale и Rotation.

tracking-this-isn-t-motion-data-6850763b = Некорректные данные движения: ключевые кадры Position, Scale и Rotation из After Effects не найдены.

tracking-the-data-starts-at-frame = Данные начинаются с кадра { $arg1 }, после окончания выделения. Выберите более ранний начальный кадр.

tracking-frame-s-of-data-for =
    { $count ->
        [one] { $count } кадр данных на { $arg1 } кадров: экстраполяция { $arg2 } до и { $arg3 } после.
        [few] { $count } кадра данных на { $arg1 } кадров: экстраполяция { $arg2 } до и { $arg3 } после.
        [many] { $count } кадров данных на { $arg1 } кадров: экстраполяция { $arg2 } до и { $arg3 } после.
       *[other] { $count } кадра данных на { $arg1 } кадров: экстраполяция { $arg2 } до и { $arg3 } после.
    }

tracking-fits-poorly-at-the-start = «{ $arg1 }» плохо аппроксимируется в начале; проверьте кадры { $arg2 }–{ $arg3 }.

tracking-fits-poorly-at-the-end = «{ $arg1 }» плохо аппроксимируется в конце; проверьте кадры { $arg2 }–{ $arg3 }.

tracking-the-data-has-frame-s-4298a4da =
    { $count ->
        [one] Данные охватывают { $count } кадр, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки в пределах отслеженных кадров или включите экстраполяцию.
        [few] Данные охватывают { $count } кадра, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки в пределах отслеженных кадров или включите экстраполяцию.
        [many] Данные охватывают { $count } кадров, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки в пределах отслеженных кадров или включите экстраполяцию.
       *[other] Данные охватывают { $count } кадра, а выделение — { $arg1 } ({ $arg2 }–{ $arg3 }). Выберите строки в пределах отслеженных кадров или включите экстраполяцию.
    }

tracking-paste-the-data-the-clips = Вставьте отдельные данные трекинга для обрезки.

tracking-this-isn-t-motion-data-a6dbd2ac = Некорректные данные движения.

tracking-the-clip-data-has-frame =
    { $count ->
        [one] В данных обрезки { $count } кадр, а в данных движения — { $arg1 }.
        [few] В данных обрезки { $count } кадра, а в данных движения — { $arg1 }.
        [many] В данных обрезки { $count } кадров, а в данных движения — { $arg1 }.
       *[other] В данных обрезки { $count } кадра, а в данных движения — { $arg1 }.
    }

tracking-frame-s-moves-the-clips =
    { $count ->
        [one] { $count } кадр. Смещает обрезку начиная с кадра { $arg1 }.
        [few] { $count } кадра. Смещает обрезку начиная с кадра { $arg1 }.
        [many] { $count } кадров. Смещает обрезку начиная с кадра { $arg1 }.
       *[other] { $count } кадра. Смещает обрезку начиная с кадра { $arg1 }.
    }

tracking-the-data-doesn-t-cover = Данные не покрывают все кадры выбранных строк.

tracking-no-selected-line-has-motion = Ни одна из выбранных строк не содержит данных движения для отмены.

tracking-open-a-video-first-motion = Сначала откройте видео (данные движения привязаны к кадрам).

tracking-select-two-or-more-lines-770875cd = Выберите как минимум две покадровые строки одной надписи.

tracking-line-doesn-t-follow-on = Строка { $arg1 } не следует сразу за предыдущей строкой с тем же текстом и слоем.

tracking-line-has-no-pos-or = В строке { $arg1 } нет тега \pos или \move.

tracking-copied-frame-s-of-motion =
    { $count ->
        [one] Скопирован { $count } кадр данных движения
        [few] Скопировано { $count } кадра данных движения
        [many] Скопировано { $count } кадров данных движения
       *[other] Скопировано { $count } кадра данных движения
    }

tracking-open-a-video-first-tracking = Сначала откройте видео (данные трекинга привязаны к кадрам).

tracking-select-the-lines-to-copy = Выберите строки для копирования.

tracking-line-overlaps-another-selected-line = Строка { $arg1 } пересекается с другой выбранной строкой. Копируйте по одной надписи за раз.

tracking-line-has-move-which-a = В строке { $arg1 } используется \move, который не поддерживается в треке Power-Pin.

tracking-line-s-text-can-t = Не удалось измерить текст в строке { $arg1 }.

tracking-copied-frame-s-of-power =
    { $count ->
        [one] Скопирован { $count } кадр данных Power-Pin
        [few] Скопировано { $count } кадра данных Power-Pin
        [many] Скопировано { $count } кадров данных Power-Pin
       *[other] Скопировано { $count } кадра данных Power-Pin
    }

tracking-extrapolated-move-on-line-s =
    { $count ->
        [one] Экстраполирован \move в { $count } строке
        [few] Экстраполирован \move в { $count } строках
        [many] Экстраполирован \move в { $count } строках
       *[other] Экстраполирован \move в { $count } строках
    }

tracking-no-selected-line-has-a = Ни одна из выбранных строк не содержит тег \move с временны́ми метками.

tracking-fits-the-frames-of-the-track =
    { $count ->
        [one] Подбирает позицию, масштаб и поворот по { $count } кадру данных движения (степень { $arg1 }, погрешность { $arg2 } пикс.).
        [few] Подбирает позицию, масштаб и поворот по { $count } кадрам данных движения (степень { $arg1 }, погрешность { $arg2 } пикс.).
        [many] Подбирает позицию, масштаб и поворот по { $count } кадрам данных движения (степень { $arg1 }, погрешность { $arg2 } пикс.).
       *[other] Подбирает позицию, масштаб и поворот по { $count } кадрам данных движения (степень { $arg1 }, погрешность { $arg2 } пикс.).
    }

tracking-fits-position-scale-and-rotation =
    { $count ->
        [one] Подбирает позицию, масштаб и поворот по { $count } выбранной строке (степень { $arg1 }, погрешность { $arg2 } пикс.).
        [few] Подбирает позицию, масштаб и поворот по { $count } выбранным строкам (степень { $arg1 }, погрешность { $arg2 } пикс.).
        [many] Подбирает позицию, масштаб и поворот по { $count } выбранным строкам (степень { $arg1 }, погрешность { $arg2 } пикс.).
       *[other] Подбирает позицию, масштаб и поворот по { $count } выбранным строкам (степень { $arg1 }, погрешность { $arg2 } пикс.).
    }

tracking-fits-poorly-error-check-the = «{ $arg1 }» плохо аппроксимируется (погрешность { $arg2 }); проверьте новые кадры.

tracking-the-file-is-too-large = Файл слишком велик для данных движения.

tracking-could-not-read-the-file = Не удалось прочитать файл: { $arg1 }

tracking-paste = Вставить

tracking-open-file = Открыть файл…

tracking-open-tracking-data = Открыть данные трекинга

tracking-tracking-data-txt = Данные трекинга (*.txt)

tracking-apply-motion-data = Применить данные движения

tracking-motion-data = Данные движения

tracking-clip-data = Данные обрезки

tracking-follow = Отслеживать

tracking-absolute = Абсолютные

tracking-position-x = Позиция X

tracking-position-y = Позиция Y

tracking-outline = Контур

tracking-shadow = Тень

tracking-blur = Размытие

tracking-blur-factor-percent = Коэффициент размытия (%)

tracking-clips = Обрезка

tracking-rect-clips = Прямоугольная обрезка

tracking-vector-clips = Векторная обрезка

tracking-rect-to-vector = Прямоугольную в векторную

tracking-clips-only = Только обрезка

tracking-track-clips-with-other-data = Использовать отдельные данные трекинга для обрезки

tracking-bake-transforms-and-fades = Запечь преобразования и затухания

tracking-one-line-with-and = Одна строка с { $arg1 } и { $arg2 }

tracking-extrapolate-past-the-data = Экстраполировать за пределы данных

tracking-data-starts-at-frame = Данные начинаются с кадра

tracking-extend-tracked-lines = Продлить отслеженные строки

tracking-add = Добавить

tracking-frames-to-add = Сколько кадров добавить

tracking-frames-00d2b19d = кадров

tracking-before-the-first-line = до первой строки

tracking-after-the-last-line = после последней строки

tracking-where-to-add-them = Куда добавить

tracking-move-the-origin = Смещать начало координат ({ $arg1 })

tracking-extend = Продлить

tracking-apply-power-pin-data = Применить данные Power-Pin
