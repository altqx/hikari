hss-not-saved = Не сохранено: формат .hss не может представить всё содержимое этого документа. Файл на диске не изменён.

hss-not-saved-read-only = Не сохранено: файл доступен только для чтения.

hss-not-saved-other-format = Не сохранено: документ .hss сохраняется только в формате .hss. Для других форматов используйте «Экспорт».

hss-not-saved-file = Не сохранено: не удалось записать { $file }. Файл на диске не изменён.

hss-not-saved-unreadable = Не сохранено: не удалось проверить сформированный файл .hss. Файл на диске не изменён.

hss-not-saved-no-ids = Не сохранено: не удалось создать идентификаторы для новых строк. Файл на диске не изменён.

hss-path-not-in-file = Эти пути нельзя сохранить в .hss, поэтому они не перенесутся вместе с файлом:

hss-files-out-of-reach = Из новой папки этот файл .hss не сможет найти связанные файлы, поэтому их содержимое пропадёт при повторном открытии:

hss-lost-included-line = Строка { $line } взята из подключённого файла, поэтому её нельзя изменить или удалить здесь.

hss-lost-karaoke-line = Строка { $line } принадлежит блоку караоке, поэтому её нельзя изменить здесь.

hss-lost-group = Строка { $line } имеет структуру групп, которую формат .hss не может представить.

hss-lost-line = Строка { $line } изменилась бы при повторной загрузке.

hss-lost-included-order = Строки из подключённых файлов были перемещены.

hss-lost-included-style = Стиль «{ $name }» взят из подключённого файла, поэтому его нельзя удалить здесь.

hss-lost-style = Стиль «{ $name }» изменился бы при повторной загрузке.

hss-lost-twin-style = Дублирующийся стиль «{ $name }»: в .hss допускается только один. Переименуйте или удалите один из них.

hss-lost-style-order = Порядок стилей невозможно сохранить.

hss-lost-property = Свойство скрипта «{ $name }» невозможно сохранить.

hss-lost-fonts = Вложенные шрифты и графику невозможно сохранить.

hss-lost-section = Раздел «{ $name }» невозможно сохранить.

hss-lost-record = Невозможно сохранить: { $name }

hss-lost-more =
    { $count ->
        [one] и ещё { $count }
        [few] и ещё { $count }
        [many] и ещё { $count }
       *[other] и ещё { $count }
    }

hss-locked-lines = Эти строки пропущены, так как принадлежат подключённому файлу или блоку караоке:

hss-saved = Сохранён файл { $file }

hss-players-cant-open-hss = Плееры не открывают файлы .hss.

hss-export-as = Экспортировать как…

hss-always-write-an-ass = Всегда записывать также .ass

hss-saved-without-ass = Сохранён { $file }, но не { $ass }

hss-ass-is-another-file = Файл { $ass } создан не из .hss, поэтому остался без изменений. Переименуйте или переместите его, чтобы записывать сюда скомпилированный .ass.

hss-ass-was-changed = Файл { $ass } был изменён извне, поэтому остался без изменений.

hss-ass-not-written = Не удалось записать { $ass }. Существующий файл не изменён.

hss-making-lines =
    { $count ->
        [one] Создание { $count } строки…
        [few] Создание { $count } строк…
        [many] Создание { $count } строк…
       *[other] Создание { $count } строк…
    }

hss-stop-making-lines = Отмена

hss-ass-not-made = Строка { $row } в { $file }: { $why }

hss-convert-title = Преобразовать в .hss

hss-convert-makes-beside = Создаёт { $hss } рядом с { $ass } и открывает его.

hss-convert-makes = Создаёт { $hss } и открывает его.

hss-convert-looks-same = Субтитры выглядят так же.

hss-convert-looks-same-otherwise = Субтитры выглядят так же, за исключением чтений ниже.

hss-convert-changes = Что изменится

hss-convert-notes =
    { $count ->
        [one] { $count } заметка QC сохранена как заметка
        [few] { $count } заметки QC сохранены как заметки
        [many] { $count } заметок QC сохранены как заметки
       *[other] { $count } заметки QC сохранены как заметки
    }

hss-convert-groups =
    { $count ->
        [one] { $count } группа получит собственный блок
        [few] { $count } группы получат собственные блоки
        [many] { $count } групп получат собственные блоки
       *[other] { $count } группы получат собственные блоки
    }

hss-convert-readings =
    { $count ->
        [one] { $count } строка караоке больше не показывает чтения (|) и метки подсветки (#) как текст поверх видео
        [few] { $count } строки караоке больше не показывают чтения (|) и метки подсветки (#) как текст поверх видео
        [many] { $count } строк караоке больше не показывают чтения (|) и метки подсветки (#) как текст поверх видео
       *[other] { $count } строки караоке больше не показывают чтения (|) и метки подсветки (#) как текст поверх видео
    }

hss-convert-left-behind = Не переносится

hss-convert-everything = Переносится всё.

hss-convert-hidden-style = Дублирующийся стиль «{ $name }», перекрытый более поздним определением

hss-convert-file = Нечитаемый вложенный файл { $name }

hss-convert-local-path = { $path } (.hss не хранит абсолютные пути)

hss-convert-unreachable = { $path } (недоступен из папки файла .hss)

hss-convert-unused-extradata = Неиспользуемые extradata Aegisub

hss-convert-section = Раздел { $name }

hss-convert-project-key = Настройка проекта { $name }

hss-convert-hikari-section = Данные раздела прежней версии HikariSub

hss-convert-scripts = Скрипты, загружаемые при повторном открытии .hss

hss-convert-scripts-ask = HikariSub запрашивает подтверждение перед запуском скрипта, если он ещё не разрешён.

hss-convert-delete = Удалить { $ass } после преобразования

hss-convert-commit = Зафиксировать оба изменения вместе: «{ $message }»

hss-convert-commit-message = Преобразовать { $ass } в { $hss }

hss-convert-commit-only = Фиксирует только эти два файла; остальные изменения останутся нетронутыми.

hss-convert-not-committed = Ничего не зафиксировано.

hss-convert-convert = Преобразовать

hss-convert-other-name = Выбрать другое имя…

hss-converted = Преобразовано в { $hss }

hss-convert-ass-stays = Файл { $ass } остался в папке.

hss-convert-ass-changed = Файл { $ass } изменился после чтения, поэтому не был удалён.

hss-convert-not-confirmed = Не удалось подтвердить запись { $hss } на диск, поэтому { $ass } не удалён.

hss-file-appeared = Другая программа успела создать этот файл; ничего не записано.

hss-convert-same-file = { $hss } ссылается на { $ass }; ничего не записано. Выберите другое имя.

hss-convert-ass-not-deleted = Не удалось переместить { $ass } в корзину; файл остался в папке.

hss-not-converted = Не удалось преобразовать этот файл. Ничего не записано.

hss-convert-is-hss = Уже является файлом .hss

hss-convert-only-ass = Преобразовать можно только файл .ass

hss-offer = Исходный файл HikariSub (.hss) аккуратно хранит караоке, эффекты, заметки и группы в текстовом формате, удобном для Git.

hss-offer-mkv = Субтитры ASS импортированы из { $mkv }. Перенести их в исходный файл HikariSub (.hss), чтобы удобно хранить караоке, эффекты, заметки и группы в формате, удобном для Git?

hss-offer-convert = Преобразовать в .hss…

hss-offer-not-now = Не сейчас

hss-bar-newer = Файл { $file } создан в более новой версии HikariSub и открыт только для чтения.

hss-bar-feature = Файл { $file } использует неподдерживаемую возможность «{ $name }». Открыт только для чтения; экспорт отключён.

hss-bar-errors =
    { $count ->
        [one] В файле { $file } найдена { $count } ошибка; он открыт только для чтения.
        [few] В файле { $file } найдены { $count } ошибки; он открыт только для чтения.
        [many] В файле { $file } найдено { $count } ошибок; он открыт только для чтения.
       *[other] В файле { $file } найдено { $count } ошибки; он открыт только для чтения.
    }

hss-bar-show-problems = Показать проблемы

hss-bar-save-copy = Сохранить копию…

hss-bar-templates =
    { $count ->
        [one] В этом файле есть { $count } шаблон, который ещё не запускался на этом компьютере, поэтому его строки отсутствуют.
        [few] В этом файле есть { $count } шаблона, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.
        [many] В этом файле есть { $count } шаблонов, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.
       *[other] В этом файле есть { $count } шаблона, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.
    }

hss-bar-graphs =
    { $count ->
        [one] В этом файле есть { $count } граф нод с кодом Lua, который ещё не запускался на этом компьютере, поэтому его строки отсутствуют.
        [few] В этом файле есть { $count } графа нод с кодом Lua, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.
        [many] В этом файле есть { $count } графов нод с кодом Lua, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.
       *[other] В этом файле есть { $count } графа нод с кодом Lua, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.
    }

hss-bar-templates-waiting =
    { $count ->
        [one] В этом файле есть { $count } шаблон, для запуска которого требуется ваше разрешение.
        [few] В этом файле есть { $count } шаблона, для запуска которых требуется ваше разрешение.
        [many] В этом файле есть { $count } шаблонов, для запуска которых требуется ваше разрешение.
       *[other] В этом файле есть { $count } шаблона, для запуска которых требуется ваше разрешение.
    }

hss-bar-graphs-waiting =
    { $count ->
        [one] В этом файле есть { $count } граф нод с кодом Lua, для запуска которого требуется ваше разрешение.
        [few] В этом файле есть { $count } графа нод с кодом Lua, для запуска которых требуется ваше разрешение.
        [many] В этом файле есть { $count } графов нод с кодом Lua, для запуска которых требуется ваше разрешение.
       *[other] В этом файле есть { $count } графа нод с кодом Lua, для запуска которых требуется ваше разрешение.
    }

hss-bar-templates-and-graphs = В этом файле есть шаблоны и графы нод с кодом Lua, которые ещё не запускались на этом компьютере, поэтому их строки отсутствуют.

hss-bar-templates-and-graphs-waiting = В этом файле есть шаблоны и графы нод с кодом Lua, для запуска которых требуется ваше разрешение.

hss-bar-run-templates = Запустить шаблоны

hss-bar-run-graphs = Запустить графы нод

hss-bar-run-templates-and-graphs = Запустить шаблоны и графы нод

hss-run-lua-title = Выполнить код Lua из этого файла?

hss-run-lua-text = Запускайте его только в том случае, если доверяете источнику файла.

hss-copy-saved = Копия сохранена как { $file }

hss-copy-stays-open = В этой вкладке по-прежнему открыт { $file }.

hss-copy-over-open = Этот файл открыт в другой вкладке и не был заменён. Выберите другое имя.

hss-copy-not-written = Не удалось записать копию. Существующий файл не изменён.

hss-problem-include-cycle = Циклическое подключение файлов.

hss-problem-not-utf8 = Файл не является корректным текстом UTF-8.

hss-problem-too-large = Файл превышает максимальный размер .hss.

hss-problem-first-line = Первой строкой должно быть «HikariSub Source 1».

hss-problem-newer-version = Создано в более новой версии HikariSub.

hss-problem-unknown-feature = Требуется неподдерживаемая возможность «{ $name }».

hss-problem-text-format = Неподдерживаемый текстовый формат «{ $name }».

hss-problem-git-conflict = Неразрешённый конфликт Git.

hss-problem-syntax = Некорректный синтаксис .hss.

hss-problem-needs-value = Полю «{ $key }» требуется значение.

hss-problem-no-body = Поле «{ $key }» принимает значение в той же строке.

hss-problem-id = «{ $value }» — недопустимый идентификатор.

hss-problem-same-id = Повторяющийся идентификатор { $id }.

hss-problem-no-such-id = Поле «{ $key }» ссылается на отсутствующий идентификатор { $id }.

hss-problem-repeated = Повторяющееся поле «{ $key }».

hss-problem-time = «{ $value }» — недопустимое значение времени.

hss-problem-negative-time = Время { $value } не может быть отрицательным.

hss-problem-value = Недопустимое значение «{ $value }» для поля «{ $key }».

hss-problem-missing = Отсутствует поле «{ $key }».

hss-problem-same-style = Дублирующийся стиль «{ $name }».

hss-problem-same-plugin = У плагина «{ $name }» есть дублирующиеся блоки.

hss-problem-default-editions = Изданием по умолчанию может быть только одно издание.

hss-problem-two-effects = Другой блок уже генерирует строки из { $id }. Сначала запеките его, чтобы применить оба.

hss-problem-two-effects-on-line = Другой блок уже генерирует строки из строки { $line }. Сначала запеките его, чтобы применить оба.

hss-problem-chapter-parent = Глава не может быть вложена сама в себя.

hss-problem-chapter-end = Для глав в упорядоченном издании требуется время окончания.

hss-problem-syllable-order = Слог начинается раньше предыдущего слога.

hss-problem-syllable-end = Слог начинается после окончания блока караоке.

hss-problem-empty-end = Поле «{ $key }» заканчивается пустой строкой.

hss-problem-no-text = В этой строке нет текста.

hss-problem-text-last = Текст должен указываться один раз после всех остальных полей.

hss-problem-unknown = Неизвестное поле «{ $name }».

hss-problem-playres = Разрешение скрипта отличается от файла, который его подключает.

hss-problem-chapters-dropped = Главы из этого подключённого файла игнорируются.

hss-problem-change-without-line = Эта правка больше не соответствует ни одной сгенерированной строке и игнорируется, хотя остаётся в файле.

hss-problem-script-path = ASS не может ссылаться на { $file }; скрипт пропущен.

hss-problem-script-found = Скрипт { $file } найден рядом с файлом.

hss-failure-lua = Выполнение Lua ещё не разрешено

hss-failure-stopped = Остановлено

hss-failure-not-supported = Не поддерживается этой версией HikariSub

hss-failure-frame-times = Требуется время кадров видео

hss-failure-too-many-lines = Генерируется слишком много строк. Уменьшите число итераций цикла или примените к меньшему числу слогов.

hss-failure-field = Поле «{ $key }» отсутствует или некорректно

hss-failure-too-many-frames = Строка охватывает слишком много кадров или заканчивается слишком поздно

hss-failure-gradient-points = «from» и «to» должны быть разными точками

hss-generated-lines = Сгенерированные строки

hss-bake-bar = Сгенерировано из строки { $line }.

hss-bake-bar-edit = Редактировать строку { $line }

hss-bake-bar-change = Изменить только эту строку

hss-bake-bar-leave-out = Исключить только эту строку

hss-bake-bar-bake = Запечь в обычные строки

hss-generated-bake = Запечь

hss-generated-bake-all = Запечь все

hss-generated-reroll = Новый вариант

hss-generated-reroll-all = Новые варианты для всех

hss-reroll-previews = Выбрать вариант…

hss-reroll-title = Выбрать вариант

hss-reroll-choose = Выберите вариант или нажмите Esc, чтобы оставить текущий.

hss-reroll-try = Вариант { $number }

hss-reroll-making = Создание…

hss-picture-not-drawn = Не удалось отрисовать предпросмотр.

hss-reroll-six-more = Ещё шесть

hss-reroll-also-changes =
    { $count ->
        [one] Ещё { $count } строка использует этот же эффект и изменится вместе с ней.
        [few] Ещё { $count } строки используют этот же эффект и изменятся вместе с ней.
        [many] Ещё { $count } строк используют этот же эффект и изменятся вместе с ней.
       *[other] Ещё { $count } строки используют этот же эффект и изменятся вместе с ней.
    }

hss-reroll-all-alike = Все варианты выглядят одинаково: этот эффект не использует случайность.

hss-gallery-open = Шаблоны караоке…

hss-gallery-title = Шаблоны караоке

hss-gallery-this-file = В этом файле

hss-gallery-yours = Ваши шаблоны

hss-gallery-shipped = Из HikariSub

hss-gallery-plugins = Из плагинов

hss-gallery-of-style = Шаблоны стиля «{ $style }»

hss-gallery-in-use = Используется

hss-gallery-keeps = Сейчас у стиля «{ $style }» заданы эти шаблоны.

hss-gallery-changes =
    { $count ->
        [one] Применяется к стилю «{ $style }»: изменится { $count } строка караоке.
        [few] Применяется к стилю «{ $style }»: изменятся { $count } строки караоке.
        [many] Применяется к стилю «{ $style }»: изменится { $count } строк караоке.
       *[other] Применяется к стилю «{ $style }»: изменится { $count } строки караоке.
    }

hss-gallery-replaces =
    { $count ->
        [one] Заменяет { $count } существующий шаблон.
        [few] Заменяет { $count } существующих шаблона.
        [many] Заменяет { $count } существующих шаблонов.
       *[other] Заменяет { $count } существующих шаблона.
    }

hss-gallery-removes-graphs =
    { $count ->
        [one] Удаляет { $count } граф нод для этого караоке: { $names }.
        [few] Удаляет { $count } графа нод для этого караоке: { $names }.
        [many] Удаляет { $count } графов нод для этого караоке: { $names }.
       *[other] Удаляет { $count } графа нод для этого караоке: { $names }.
    }

hss-gallery-stays =
    { $count ->
        [one] { $count } общий или подключённый шаблон останется без изменений.
        [few] { $count } общих или подключённых шаблона останутся без изменений.
        [many] { $count } общих или подключённых шаблонов останутся без изменений.
       *[other] { $count } общих или подключённых шаблона останутся без изменений.
    }

hss-gallery-graphs-stay =
    { $count ->
        [one] { $count } граф нод останется и продолжит генерировать строки.
        [few] { $count } графа нод останутся и продолжат генерировать строки.
        [many] { $count } графов нод останутся и продолжат генерировать строки.
       *[other] { $count } графа нод останутся и продолжат генерировать строки.
    }

hss-gallery-apply = Применить

hss-gallery-loop = Зациклить строку

hss-gallery-save-ask = Сохранить в ваши шаблоны…

hss-gallery-save = Сохранить

hss-gallery-name = Название

hss-gallery-name-empty = Введите название.

hss-gallery-name-taken = Шаблон с таким названием уже существует.

hss-gallery-not-saved = Не удалось сохранить в папку пользователя.

hss-gallery-delete-ask = Удалить…

hss-gallery-delete = Удалить

hss-gallery-delete-title = Удалить этот шаблон?

hss-gallery-delete-text = Удаляет «{ $title }» из ваших шаблонов. В файлах, которые уже его используют, сохранится копия.

hss-gallery-not-deleted = Не удалось удалить шаблон.

hss-gallery-holds-lua = Содержит сторонний код Lua и ещё не запускался.

hss-gallery-run-ask = Запустить и показать…

hss-gallery-run = Запустить и показать

hss-gallery-run-title = Выполнить код Lua из этого шаблона?

hss-gallery-run-text = Запускайте «{ $title }» только в том случае, если доверяете его источнику.

hss-gallery-no-karaoke = В этом файле нет строк караоке

hss-gallery-step = Применить шаблоны караоке

hss-generated-remove = Удалить эффект

hss-generated-undo = Отменить

hss-change-line = Изменить только эту строку

hss-change-line-menu = Изменить только эту строку…

hss-change-stays = Сгенерировано из строки { $line }. Ваша правка сохранится при пересоздании строк.

hss-change-text = Текст

hss-change-start = Начало

hss-change-end = Конец

hss-change-layer = Слой

hss-change-style = Стиль

hss-change-apply = Изменить

hss-change-leave-out = Исключить эту строку

hss-change-step-leave-out = Исключить одну сгенерированную строку

hss-undo-this-change = Отменить это изменение

hss-undo-its-changes = Отменить изменения в её сгенерированных строках

hss-change-not-ready = Не изменено: сгенерированные строки ещё не готовы. Повторите попытку чуть позже.

hss-change-moved = Не изменено: строки пересозданы, и этот индекс теперь указывает на другую строку. Повторите попытку.

hss-change-stale = Не изменено: строка изменилась. Откройте это окно снова и повторите попытку.

hss-change-no-place = Эту сгенерированную строку нельзя редактировать отдельно, так как её генератор не задаёт устойчивых ключей. Запеките её.

hss-changes-left-out =
    { $count ->
        [one] Сброшена { $count } правка сгенерированной строки. Отмена вернёт её.
        [few] Сброшены { $count } правки сгенерированных строк. Отмена вернёт их.
        [many] Сброшено { $count } правок сгенерированных строк. Отмена вернёт их.
       *[other] Сброшено { $count } правки сгенерированных строк. Отмена вернёт их.
    }

hss-edit-gradient = Изменить градиент…

hss-edit-layers = Изменить слои…

hss-edit-motion = Изменить движение…

hss-edit-graph = Изменить граф нод…

hss-edit-template = Изменить шаблон…

hss-remove-gradient = Удалить градиент

hss-remove-layers = Удалить слои

hss-remove-frames = Удалить кадры

hss-remove-motion = Удалить движение

hss-bar-ass-was-changed = Файл { $ass } был отредактирован извне. Пересоздание строк перезапишет эти изменения.

hss-bar-bake-the-edits = Запечь правки

hss-bar-make-them-again = Пересоздать…

hss-make-the-lines-again = Пересоздать строки?

hss-changes-in-the-ass-are-lost = Внешние правки в { $ass } будут потеряны.

hss-make-them-again = Пересоздать

hss-baked-lines =
    { $count ->
        [one] Запечена { $count } строка
        [few] Запечены { $count } строки
        [many] Запечено { $count } строк
       *[other] Запечено { $count } строки
    }

hss-baked-left =
    { $count ->
        [one] { $count } источник остался генерируемым (ещё не готов или находится в подключённом файле).
        [few] { $count } источника остались генерируемыми (ещё не готовы или находятся в подключённом файле).
        [many] { $count } источников остались генерируемыми (ещё не готовы или находятся в подключённом файле).
       *[other] { $count } источника остались генерируемыми (ещё не готовы или находятся в подключённом файле).
    }

hss-edits-left-in-includes =
    { $count ->
        [one] { $count } источник в подключённом файле не был запечён. Внешние правки его строк в { $ass } пропадут при повторной компиляции.
        [few] { $count } источника в подключённых файлах не были запечены. Внешние правки их строк в { $ass } пропадут при повторной компиляции.
        [many] { $count } источников в подключённых файлах не были запечены. Внешние правки их строк в { $ass } пропадут при повторной компиляции.
       *[other] { $count } источника в подключённых файлах не были запечены. Внешние правки их строк в { $ass } пропадут при повторной компиляции.
    }

hss-hide-in-the-preview = Скрыть в предпросмотре

hss-update-rules = Обновить правила

hss-update-rules-title = Обновить уровень правил?

hss-update-rules-text = Сгенерированные строки могут слегка измениться. Это действие можно отменить.

hss-generated-included = Не запечено: строка { $line } взята из подключённого файла. Запеките её в том файле.

hss-generated-nothing = Ничего не изменено: у строки { $line } нет сгенерированных строк.

hss-generated-nothing-to-bake = Ничего не изменено: в этом файле нет сгенерированных строк.

hss-generated-not-ready = Не запечено: часть сгенерированных строк ещё не готова. Ничего не изменено.

hss-generated-read-only = Этот файл доступен только для чтения.

hss-generated-no-seed = Ничего не изменено: не удалось создать случайное зерно.

hss-only-in-hss = Это доступно только для файлов .hss.

hss-generated-none = В этом файле нет генераторов.

hss-generated-none-selected = У выбранных строк нет генераторов.

hss-rules-are-newest = Уже используется последний уровень правил.

hss-edits-not-baked = Не удалось запечь правки

hss-file-and-ass-are-unchanged = Файлы .hss и .ass не изменены.

hss-bar-no-include = Отсутствует подключённый файл { $file }; его строки и стили пропущены.

hss-bar-include-unused = Нельзя использовать подключённый файл { $file }; его строки и стили пропущены. { $why }

hss-bar-find-file = Найти файл…

hss-bar-remove-include = Убрать из этого файла

hss-include-not-changed = Ничего не изменено. { $why }

hss-include-must-be-inside = Подключённые файлы должны находиться в папке проекта.

hss-include-stale = Документ изменился. Повторите попытку.

hss-problem-group-split = Группа «{ $name }» разорвана.

hss-move-together = Собрать вместе

hss-step-find-include = Найти подключённый файл

hss-step-remove-include = Убрать подключённый файл

hss-problem-unreadable = Этот файл невозможно прочитать.

hss-problem-no-file = Файл не найден: { $file }.

hss-problem-full-path = { $file } — абсолютный путь. Укажите путь относительно файла .hss.

hss-problem-outside = { $file } находится за пределами папки проекта и не будет прочитан.

hss-problem-not-a-file = { $file } не является файлом.

hss-problem-includes-too-large = Слишком много подключённых файлов или слишком большой их размер.

hss-problem-id-in-two-files = Дублирующийся идентификатор { $id } в { $first } и { $second }.

hss-bar-other-frames = В этом видео { $now } кадров; субтитры размечены под { $was }.

hss-bar-other-rate = Частота кадров этого видео — { $now } кадр/с; субтитры размечены под { $was } кадр/с.

hss-bar-other-length = Длительность этого видео — { $now }; субтитры размечены под { $was }.

hss-bar-use-this-video = Использовать это видео

hss-bar-open-another-video = Открыть другое видео…

hss-bar-local-video = Файл { $file } находится вне папки проекта. Он запомнен только локально и не сохранён в .hss.

hss-bar-choose-another-video = Выбрать другое видео…

hss-compile-warning = Предупреждение: { $text }

hss-compile-no-format = Не удаётся определить формат по { $file }. Укажите --format.

hss-compile-only-for-ass = Параметр { $option } работает только для ASS.

hss-compile-over-its-source = Путь вывода совпадает с исходным файлом этого .hss; ничего не записано. Выберите другое имя.

hss-compile-not-written = Не удалось записать файл. Существующий файл не изменён.

hss-compile-names-no-video = Этому блоку требуется время кадров видео. Укажите «video: ep01.mkv» в заголовке .hss или выполните экспорт из HikariSub.

hss-compile-video-unread = Не удаётся прочитать { $video } для получения времени кадров. Исправьте заголовок «video:» в .hss или выполните экспорт из HikariSub.

hss-problem-cant-make-lines = Этот тип блока пока не поддерживает генерацию строк.

hss-problem-lua-not-allowed = Выполнение Lua для этого файла ещё не разрешено.

hss-problem-lines-stopped = Генерация строк отменена.

hss-problem-no-frame-times = Требуется время кадров видео. Откройте связанное видео.

hss-problem-bad-field = Поле «{ $field }» отсутствует или некорректно.

hss-problem-script = Ошибка скрипта в этом блоке: { $text }

hss-problem-file-changed = Файл { $file } изменился после сохранения этого .hss.

hss-problem-font-not-found = Шрифт «{ $name }» не найден в файле, видео или системе; измерения выполнены резервным шрифтом.

hss-problem-video-not-read = Не удаётся прочитать { $video }, поэтому его вложенные шрифты не использовались. Исправьте заголовок «video:».

hss-effect-not-split = Не разбито по кадрам

hss-effect-other-generator = Другой эффект или граф нод уже генерирует здесь строки. Сначала запеките или удалите его.

hss-effect-not-a-line = Нельзя добавить эффект к блокам караоке, подключённым строкам или заголовкам групп.

hss-effect-not-saved = Эффект нельзя добавить в этот файл.

hss-slow-to-play =
    { $count ->
        [one] Тяжёлый рендеринг: { $count } строка
        [few] Тяжёлый рендеринг: { $count } строки
        [many] Тяжёлый рендеринг: { $count } строк
       *[other] Тяжёлый рендеринг: { $count } строки
    }

hss-slow-menu = Тяжёлый рендеринг

hss-slow-detail = { $ms } мс/кадр (бюджет { $budget } мс)

hss-slow-looking = Поиск более быстрых настроек…

hss-slow-nothing-quicker = Ни одна настройка не ускоряет рендеринг

hss-slow-ignore = Не предупреждать об этой строке

hss-quicker-way = { $change }: экономит { $ms } мс/кадр

hss-quicker-strips = Полосы шириной { $to } вместо { $from }

hss-quicker-spacing = Шаг строк маски { $to } вместо { $from }

hss-quicker-glows =
    { $to ->
        [one] { $to } слой свечения вместо { $from }
        [few] { $to } слоя свечения вместо { $from }
        [many] { $to } слоёв свечения вместо { $from }
       *[other] { $to } слоя свечения вместо { $from }
    }

hss-quicker-shadow =
    { $to ->
        [one] Тень за { $to } шаг вместо { $from }
        [few] Тень за { $to } шага вместо { $from }
        [many] Тень за { $to } шагов вместо { $from }
       *[other] Тень за { $to } шага вместо { $from }
    }

hss-quicker-shadow-steps =
    { $to ->
        [one] Тень за { $to } шаг
        [few] Тень за { $to } шага
        [many] Тень за { $to } шагов
       *[other] Тень за { $to } шага
    }

hss-quicker-loop =
    { $to ->
        [one] Цикл шаблона выполняется { $to } раз вместо { $from }
        [few] Цикл шаблона выполняется { $to } раза вместо { $from }
        [many] Цикл шаблона выполняется { $to } раз вместо { $from }
       *[other] Цикл шаблона выполняется { $to } раза вместо { $from }
    }

hss-quicker-named-loop =
    { $to ->
        [one] Цикл «{ $name }» выполняется { $to } раз вместо { $from }
        [few] Цикл «{ $name }» выполняется { $to } раза вместо { $from }
        [many] Цикл «{ $name }» выполняется { $to } раз вместо { $from }
       *[other] Цикл «{ $name }» выполняется { $to } раза вместо { $from }
    }

hss-quicker-copies =
    { $to ->
        [one] Нода «{ $node }» создаёт { $to } копию вместо { $from }
        [few] Нода «{ $node }» создаёт { $to } копии вместо { $from }
        [many] Нода «{ $node }» создаёт { $to } копий вместо { $from }
       *[other] Нода «{ $node }» создаёт { $to } копии вместо { $from }
    }

hss-quicker-bar = Предпросмотр: { $change } ({ $ms } мс/кадр вместо { $before } мс).

hss-quicker-bar-others =
    { $count ->
        [one] Это также изменит ещё { $count } исходную строку.
        [few] Это также изменит ещё { $count } исходные строки.
        [many] Это также изменит ещё { $count } исходных строк.
       *[other] Это также изменит ещё { $count } исходные строки.
    }

hss-quicker-use = Применить

hss-quicker-step = Ускорить рендеринг строк

hss-quicker-stale = Документ изменился. Повторите попытку.

hss-problem-row-and-column = Строка { $row }, столбец { $column }

hss-problem-in-line = в строке { $line }

hss-problem-before-line = перед строкой { $line }

hss-problem-after-line = после строки { $line }

hss-problem-include-has-error = В файле { $file } ошибка в строке { $row }, столбец { $column }.

hss-problem-file-unreadable = Файл { $file } невозможно прочитать.

hss-problem-id-missing = Отсутствует идентификатор.

hss-problem-time-missing = Отсутствует время.

hss-copy-effect = Копировать эффект

hss-paste-effect = Вставить эффект

hss-effect-copied = Скопирован эффект строки { $line }

hss-no-effect-copied = Сначала скопируйте эффект строки

hss-effect-pasted =
    { $count ->
        [one] Эффект вставлен в { $count } строку
        [few] Эффект вставлен в { $count } строки
        [many] Эффект вставлен в { $count } строк
       *[other] Эффект вставлен в { $count } строки
    }

hss-effect-not-pasted = Эффект не вставлен

hss-effect-replaced =
    { $count ->
        [one] Заменён существующий эффект в { $count } строке.
        [few] Заменены существующие эффекты в { $count } строках.
        [many] Заменены существующие эффекты в { $count } строках.
       *[other] Заменены существующие эффекты в { $count } строках.
    }

hss-effect-outside-track =
    { $count ->
        [one] Данные движения не охватывают { $count } строку.
        [few] Данные движения не охватывают { $count } строки.
        [many] Данные движения не охватывают { $count } строк.
       *[other] Данные движения не охватывают { $count } строки.
    }

hss-effect-unfit =
    { $count ->
        [one] Пропущена { $count } несовместимая строка (эффекты применяются к обычным строкам, шаблоны — к караоке).
        [few] Пропущены { $count } несовместимые строки (эффекты применяются к обычным строкам, шаблоны — к караоке).
        [many] Пропущено { $count } несовместимых строк (эффекты применяются к обычным строкам, шаблоны — к караоке).
       *[other] Пропущено { $count } несовместимые строки (эффекты применяются к обычным строкам, шаблоны — к караоке).
    }

hss-effect-is-there = У этих строк уже есть такой эффект.
