grid-grid = Таблица субтитров

grid-editing = Редактирование: { $arg1 }

grid-no-document-open = Нет открытого документа

grid-bake-animations = Запечь анимации

grid-show-subtitles-preview = Показывать предпросмотр субтитров

grid-filtering = Фильтрация

grid-filter-after-loading-subtitles = Фильтровать после загрузки субтитров

grid-reverse-filtering = Обратить фильтрацию

grid-do-not-reset-previous-filtering = Не сбрасывать предыдущую фильтрацию

grid-hide-lines-with-styles = Скрыть строки со стилями

grid-start-time = Время начала

grid-style = Стиль

grid-filter-hides-selected-lines = Фильтр скрывает выбранные строки

grid-hide-comments = Скрыть комментарии

grid-show-unconfirmed = Показать неподтверждённые

grid-show-untranslated = Показать непереведённые

grid-filter = Фильтр

grid-turn-off-filtering = Выключить фильтрацию

grid-ignore-filtering-in-some-actions = Игнорировать фильтрацию в некоторых действиях

grid-hide-empty-columns = Скрывать пустые столбцы

grid-reset-column-widths = Сбросить ширину столбцов

grid-copy-columns = Копировать столбцы

grid-paste-columns = Вставить столбцы

grid-select-a-line-first = Сначала выделите одну или несколько строк

grid-the-clipboard-has-no-text = В буфере обмена нет текста для вставки

grid-delete-text = Удалить текст

grid-before = До

grid-after = После

grid-before-at-video-time = До, по времени видео

grid-after-at-video-time = После, по времени видео

grid-before-at-video-frame-time = До, по времени кадра видео

grid-after-at-video-frame-time = После, по времени кадра видео

grid-duplicate-line-s =
    { $count ->
        [1] Дублировать строку
        [one] Дублировать { $count } строку
        [few] Дублировать { $count } строки
        [many] Дублировать { $count } строк
       *[other] Дублировать { $count } строки
    }

grid-paste-special = Специальная вставка

grid-paste-translation-from-a-file = Вставить перевод из файла…

grid-join = Объединить

grid-keep-first = Оставить первую

grid-keep-last = Оставить последнюю

grid-split = Разделить

grid-at-video-time = По времени видео

grid-into-frames = По кадрам

grid-into-characters = По символам

grid-into-words = По словам

grid-by-wraps = По переносам

grid-typesetting = Тайпсеттинг

grid-interpolate-across-lines = Интерполировать между строками…

grid-select-at-least-three-lines = Выберите не менее трёх строк: первую, последнюю и строки между ними.

grid-fills-the-lines-between-the = Интерполирует значения тегов между первой и последней выбранными строками

grid-swap-lines = Поменять строки местами

grid-make-times-continuous = Сделать время непрерывным

grid-with-the-previous-line = С предыдущей строкой

grid-with-the-next-line = Со следующей строкой

grid-convert-aegisub-folds-to-line = Преобразовать свёртки Aegisub в группы строк

grid-select-lines-visible-on-video = Выбрать строки, видимые на видео

grid-translation-matching = Сопоставление перевода

grid-delete-line-s =
    { $count ->
        [1] Удалить строку
        [one] Удалить { $count } строку
        [few] Удалить { $count } строки
        [many] Удалить { $count } строк
       *[other] Удалить { $count } строки
    }

grid-no-lines-match-the-filter = Нет строк, соответствующих фильтру

grid-of-line-s-translated =
    { $count ->
        [one] Переведено { $arg1 } из { $count } строки
        [few] Переведено { $arg1 } из { $count } строк
        [many] Переведено { $arg1 } из { $count } строк
       *[other] Переведено { $arg1 } из { $count } строк
    }

grid-line-group-description = Описание группы строк

grid-rename = Переименовать

grid-add-description = Добавить описание

grid-aegisub-folds = Свёртки Aegisub

grid-this-file-has-aegisub-folds =
    { $count ->
        [one] В этом файле { $count } свёртка Aegisub.
        [few] В этом файле { $count } свёртки Aegisub.
        [many] В этом файле { $count } свёрток Aegisub.
       *[other] В этом файле { $count } свёртки Aegisub.
    }

grid-convert-to-line-groups = Преобразовать в группы строк

grid-aegisub-folds-became-line-groups =
    { $count ->
        [one] { $count } свёртка Aegisub преобразована в группу строк.
        [few] { $count } свёртки Aegisub преобразованы в группы строк.
        [many] { $count } свёрток Aegisub преобразовано в группы строк.
       *[other] { $count } свёртки Aegisub преобразовано в группы строк.
    }

grid-folds-were-skipped-they-overlap =
    { $count ->
        [one] Пропущена { $count } свёртка: она пересекается с группой строк или не имеет пары.
        [few] Пропущены { $count } свёртки: они пересекаются с группой строк или не имеют пары.
        [many] Пропущено { $count } свёрток: они пересекаются с группой строк или не имеют пары.
       *[other] Пропущено { $count } свёртки: они пересекаются с группой строк или не имеют пары.
    }

grid-this-would-leave-lines-outside = Это оставит строки за пределами их группы строк

grid-nothing-was-changed = Ничего не изменено.

grid-this-would-break-the-line = Это нарушит группу строк «{ $arg1 }».

grid-nothing-was-changed-remove-the = Ничего не изменено. Удаление группы стирает её строку описания. Удалите её и повторите попытку, либо отмените действие.

grid-cancel = Отмена

grid-line-group = Группа строк

grid-columns = Столбцы

grid-add-selected-line-s =
    { $count ->
        [1] Добавить выбранную строку
        [one] Добавить { $count } выбранную строку
        [few] Добавить { $count } выбранные строки
        [many] Добавить { $count } выбранных строк
       *[other] Добавить { $count } выбранной строки
    }

grid-copy-line-group = Копировать группу строк

grid-select-the-group-s-lines = Выбрать строки группы

grid-change-description = Изменить описание…

grid-ungroup = Разгруппировать

grid-insert = Вставить

grid-make-line-group = Создать группу строк

grid-cut = Вырезать

grid-remove-group = Удалить группу

grid-subtitle-lines = Строки субтитров

grid-line = Строка { $arg1 }

grid-text-9c9b054a = { $arg1 }: { $arg2 }

grid-layer = Слой

grid-end-time = Время окончания

grid-actor = Персонаж

grid-speaker = Говорящий

grid-left-margin = Левый отступ

grid-right-margin = Правый отступ

grid-vertical-margin = Вертикальный отступ

grid-effect = Эффект

grid-status = Статус

grid-status-draft = Черновик

grid-status-translated = Переведено

grid-status-edited = Отредактировано

grid-status-checked = Проверено

grid-status-final = Финал

grid-line-details = Сведения о строке

grid-set-style = Задать стиль

grid-set-style-ask = Задать стиль…

grid-show-notes = Показать заметки

grid-speaker-ask = Говорящий…

grid-line-speaker = Кто произносит выбранные строки

grid-new-speaker = Новый говорящий…

grid-uses-the-actor = Использует персонажа

grid-forced = Принудительная

grid-sound-description = Описание звука

grid-show-only = Показать только

grid-show-all-lines = Показать все строки

grid-shown-statuses = Статус: { $values }

grid-shown-speakers = Говорящий: { $values }

grid-stop-showing-only = Отключить «{ $filter }»

grid-karaoke-kanji = Кандзи

grid-text-de40cea7 = Текст

grid-text-without-tags = Текст без тегов

grid-text-into-original = Текст в оригинал

grid-text-into-translation = Текст в перевод

grid-start-tag-block = Начальный блок тегов

grid-clip-clip-or-iclip = Обрезка (\clip или \iclip)

grid-only-these-tags = Только эти теги

grid-changed = изменена

grid-changed-saved = изменена, сохранена

grid-unconfirmed = не подтверждено

grid-bookmarked = в закладках

grid-qc-note-s =
    { $count ->
        [one] { $count } заметка QC
        [few] { $count } заметки QC
        [many] { $count } заметок QC
       *[other] { $count } заметки QC
    }

grid-note-s =
    { $count ->
        [one] { $count } заметка
        [few] { $count } заметки
        [many] { $count } заметок
       *[other] { $count } заметки
    }

grid-read-only = только чтение

grid-marked-by = отмечено: { $arg1 }

grid-uncommitted = не применено

grid-runs-not-placed = не вставлены фрагменты

grid-selected-hidden =
    { $count ->
        [one] Выбрана { $count }, скрыто { $arg1 }
        [few] Выбраны { $count }, скрыто { $arg1 }
        [many] Выбрано { $count }, скрыто { $arg1 }
       *[other] Выбрано { $count }, скрыто { $arg1 }
    }

grid-selected =
    { $count ->
        [one] Выбрана { $count }
        [few] Выбраны { $count }
        [many] Выбрано { $count }
       *[other] Выбрано { $count }
    }

grid-original-text = Оригинал

grid-l = Сл.

grid-start = Начало

grid-end = Конец

grid-left = Слева

grid-right = Справа

grid-vert = Верт.

grid-cps = CPS

grid-wraps = Переносы

grid-translation = Перевод

grid-characters-per-second = Символов в секунду

grid-line-wraps = Переносы строк

grid-fold-generated-lines = Сворачивать сгенерированные строки

grid-show-generated-lines = Показывать сгенерированные строки

grid-generated-lines =
    { $count ->
        [one] { $count } сгенерированная строка
        [few] { $count } сгенерированные строки
        [many] { $count } сгенерированных строк
       *[other] { $count } сгенерированной строки
    }

grid-drawing = Рисунок

grid-folded = свёрнуто

grid-unfolded = развёрнуто

grid-paste-the-clipboard-into-these-a30b0dbe = Вставить в эти столбцы выбранной строки

grid-paste-the-clipboard-into-these-bf955ccc = Вставить в эти столбцы выбранных строк ({ $arg1 })

grid-columns-to-copy-from-the-e239d240 = Столбцы для копирования из выбранной строки

grid-columns-to-copy-from-the-3dde3264 = Столбцы для копирования из выбранных строк ({ $arg1 })

grid-tags = Теги

grid-paste-puts-each-tag-into = При вставке каждый тег помещается в начальный блок и заменяет существующий тег того же типа.

grid-select-all = Выбрать все

grid-none = Ничего

grid-paste = Вставить

grid-copy = Копировать

grid-at-tag-blocks = По блокам тегов

grid-every-n-frames-or-seconds = Каждые N кадров или секунд…

grid-split-every = Разделить каждые

grid-every = Каждые

grid-piece-length = Длина фрагмента

grid-frames = Кадров

grid-seconds = Секунд

grid-unit = Единица

grid-frames-need-a-video = Требуется открытое видео.

grid-no-line-is-longer-than-a-piece = Среди выделенных строк нет строк длиннее одного отрезка.

grid-save-audio-of-selected-lines = Сохранить аудио выбранных строк…

grid-snap-to-the-scene = Привязать к сцене

grid-error-s =
    { $count ->
        [one] { $count } ошибка
        [few] { $count } ошибки
        [many] { $count } ошибок
       *[other] { $count } ошибки
    }

grid-warning-s =
    { $count ->
        [one] { $count } предупреждение
        [few] { $count } предупреждения
        [many] { $count } предупреждений
       *[other] { $count } предупреждения
    }

grid-info =
    { $count ->
        [one] { $count } сведение
        [few] { $count } сведения
        [many] { $count } сведений
       *[other] { $count } сведения
    }

grid-hint-s =
    { $count ->
        [one] { $count } подсказка
        [few] { $count } подсказки
        [many] { $count } подсказок
       *[other] { $count } подсказки
    }

grid-problem-s-cd0372f4 =
    { $count ->
        [one] { $count } проблема: { $arg1 }
        [few] { $count } проблемы: { $arg1 }
        [many] { $count } проблем: { $arg1 }
       *[other] { $count } проблемы: { $arg1 }
    }

grid-filter-the-grid = Фильтр таблицы

grid-move-lines-up = Переместить строки вверх

grid-move-lines-down = Переместить строки вниз

grid-delete-text-keep-tags = Удалить текст, оставить теги

grid-tags-in-the-grid-show = Теги в таблице: показывать

grid-tags-in-the-grid-replace = Теги в таблице: заменять символом

grid-tags-in-the-grid-hide = Теги в таблице: скрывать

grid-as-karaoke = Как караоке

grid-by-karaoke-syllables = По слогам караоке

grid-keep-layout = Сохранить расположение

grid-open-a-subtitle-file-to-start = Откройте файл субтитров, чтобы начать редактирование.

grid-clear-or-adjust-the-active-filter = Очистите или измените активный фильтр, чтобы увидеть строки.

grid-marks-since = Отметки: { $name }
grid-stop-marks-since = Отмечать изменения с последнего коммита вместо { $name }

grid-making-lines = Генерация…

grid-stopped-making-lines = Остановлено

grid-made-lines = { $count } · { $by }

grid-couldnt-make-lines = ! { $reason }

grid-hidden-in-the-preview = Скрыто в предпросмотре; по-прежнему включается в экспорт

grid-undo-this-change = Отменить это изменение

grid-made-by-template = шаблон { $class }

grid-made-by-graph = граф { $name }

grid-made-by-gradient = градиент

grid-made-by-layers = слои

grid-made-by-frames = кадры

grid-made-by-motion = движение

grid-ask-ai-about-selection = Спросить ИИ о выделении…
