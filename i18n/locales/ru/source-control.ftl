source-control-panel-title = Контроль версий
source-control-pull-requests-title = Запросы на слияние
source-control-start-repository = Создать репозиторий
source-control-clone-repository = Клонировать репозиторий…
source-control-switch-branch = Переключить ветку…
source-control-clone-help = Копирует репозиторий с сервера Git и открывает его как проект
source-control-show-help = Показывает изменённые файлы, коммиты и ветки проекта
source-control-pull = Получить (Pull)
source-control-push = Отправить (Push)
source-control-commit = Закоммитить
source-control-commit-all = Закоммитить всё
source-control-merge-conflicts = Конфликты слияния
source-control-staged-changes = Проиндексированные изменения
source-control-changes = Изменения
source-control-branches = Ветки
source-control-stashes = Отложенные изменения (Stash)
source-control-stage-all = Проиндексировать всё
source-control-unstage-all = Убрать всё из индекса
source-control-discard-all = Отбросить всё…
source-control-pr-filter-placeholder = Фильтр по заголовку, автору или №
source-control-pr-this-branch = Эта ветка
source-control-pr-waiting-review = Ждут вашего ревью
source-control-pr-yours = Ваши
source-control-pr-all-open = Все открытые
source-control-pr-create = Создать запрос на слияние…
source-control-pr-publish-and-create = Опубликовать ветку и создать запрос на слияние…
source-control-mr-create = Создать запрос на слияние…
source-control-mr-publish-and-create = Опубликовать ветку и создать запрос на слияние…
source-control-sign-in = Войти
source-control-connect-host = Подключить этот хостинг…
source-control-changes-lines = Строки
source-control-changes-raw = Исходный текст
source-control-merge-finish = Завершить
source-control-merge-take-yours = Взять ваши
source-control-merge-take-theirs = Взять входящие
source-control-merge-take-both = Взять оба варианта
source-control-merge-base = Базовая версия
source-control-merge-yours = Ваши изменения
source-control-merge-theirs = Входящие изменения
source-control-merge-conflicts-only = Конфликты
source-control-merge-all-changes = Все изменения
source-control-commit-disabled-conflicts = Сначала разрешите конфликты слияния
source-control-commit-disabled-no-message = Введите сообщение коммита
source-control-commit-disabled-no-changes = Нет изменений для коммита
source-control-switch-branch-tooltip = Переключить ветку ({ $branch })
source-control-changes-tab-title = { $file } · Изменения
source-control-merge-tab-title = { $file } · Слияние
source-control-pr-state-open = Открыт
source-control-pr-state-draft = Черновик
source-control-pr-state-merged = Слит
source-control-pr-state-closed = Закрыт
source-control-merge-all-resolved = Все конфликты разрешены
source-control-merge-conflicts-left =
    { $count ->
        [one] Остался { $count } конфликт
        [few] Осталось { $count } конфликта
        [many] Осталось { $count } конфликтов
       *[other] Осталось { $count } конфликта
    }
source-control-merged-alone =
    { $count ->
        [one] { $count } изменение объединено автоматически
        [few] { $count } изменения объединены автоматически
        [many] { $count } изменений объединено автоматически
       *[other] { $count } изменения объединено автоматически
    }
source-control-merge-conflict-number = Конфликт { $number } из { $count }
source-control-made-from-line = Сгенерированная строка (из строки { $number })
source-control-previous-conflict = Предыдущий конфликт
source-control-next-conflict = Следующий конфликт
source-control-resolve-conflicts = Разрешить конфликты
source-control-merge-edit = Редактировать…
source-control-merge-edit-label = Итоговый текст
source-control-merge-use-text = Использовать этот текст
source-control-merge-stop-editing = Отмена
source-control-merge-bad-text = Этот текст не соответствует ожидаемому формату. Сохраните исходную структуру строки.
source-control-merge-open-as-text = Открыть как текст
source-control-merge-stashed = Отложенные изменения
source-control-merge-no-conflicts = Всё объединилось автоматически. Нажмите «Завершить», чтобы записать и проиндексировать файл.
source-control-merge-same-as-yours = Совпадает с вашей версией
source-control-merge-file-rewritten = Файл изменился с момента открытия этой вкладки. «Завершить» перезапишет его.
source-control-merge-file-deleted = Одна из сторон удалила этот файл. Отметьте его как разрешённый, чтобы оставить удалённым.
source-control-merge-cannot-open = Не удалось открыть слияние
source-control-merge-finish-failed = Не удалось завершить слияние
source-control-merge-unsaved = В этом файле есть несохранённые изменения в другой вкладке. Сначала сохраните или отмените их.
source-control-leave-merge-title = Закрыть слияние
source-control-leave-merge-question = Закрыть эту вкладку? Ваши решения конфликтов будут потеряны.
source-control-leave-merge-now = Закрыть
source-control-merge-removed = (удалено)
source-control-merge-absent = (отсутствует)
source-control-merge-resolved-yours = Разрешено: ваши
source-control-merge-resolved-theirs = Разрешено: входящие
source-control-merge-resolved-both = Разрешено: оба
source-control-merge-resolved-edited = Разрешено: вручную
source-control-merge-unresolved = Не разрешён
source-control-no-repository = Откройте папку или файл в репозитории Git, чтобы увидеть изменения
source-control-folder-has-no-repository = Эта папка ещё не находится в репозитории Git
source-control-open-folder = Открыть папку…
source-control-wide-repository = Файлы здесь относятся к репозиторию { $name }
source-control-wide-repository-detail = Этот репозиторий охватывает вашу домашнюю папку или весь диск, поэтому HikariSub не открывает его автоматически.
source-control-open-repository = Открыть этот репозиторий
source-control-repository = Репозиторий
source-control-cannot-read = Git не удалось прочитать этот репозиторий
source-control-cannot-watch = Изменения из других программ не будут появляться автоматически
source-control-refresh = Обновить
source-control-git-missing = Git не установлен
source-control-git-missing-detail = Для контроля версий требуется Git { $name } или новее.
source-control-git-too-old = Git { $version } слишком старый: HikariSub требуется { $needed } или новее
source-control-install-git = Как установить Git
source-control-choose-git = Выбрать git…
source-control-check-again = Проверить снова
source-control-cancel = Отмена
source-control-and-more = … и ещё { $count }

source-control-untrusted-banner = Добавьте «{ $name }» в доверенные, чтобы делать коммиты, pull и push
source-control-trust-first = Сначала добавьте эту папку в доверенные
source-control-needs-repository = Сначала откройте файл или папку в репозитории Git
source-control-publish-git-is-busy = Git занят в этом репозитории. Дождитесь завершения операции.
source-control-publish-needs-commit = Перед публикацией сделайте первый коммит
source-control-publish-needs-branch = Сначала переключитесь на ветку
source-control-publish-has-remote = У этого репозитория уже есть удалённый репозиторий. «Отправить» загрузит ваши коммиты туда.
source-control-trust-to-commit = Добавьте эту папку в доверенные, чтобы делать коммиты
source-control-merge-in-progress =
    { $conflicts ->
        [0] Слияние { $name } в { $into }: сделайте коммит для завершения
        [one] Слияние { $name } в { $into }: конфликт в { $conflicts } файле
        [few] Слияние { $name } в { $into }: конфликты в { $conflicts } файлах
        [many] Слияние { $name } в { $into }: конфликты в { $conflicts } файлах
       *[other] Слияние { $name } в { $into }: конфликты в { $conflicts } файлах
    }
source-control-unnamed-merge-in-progress =
    { $conflicts ->
        [0] Слияние в { $into }: сделайте коммит для завершения
        [one] Слияние в { $into }: конфликт в { $conflicts } файле
        [few] Слияние в { $into }: конфликты в { $conflicts } файлах
        [many] Слияние в { $into }: конфликты в { $conflicts } файлах
       *[other] Слияние в { $into }: конфликты в { $conflicts } файлах
    }
source-control-rebase-in-progress =
    { $conflicts ->
        [0] Перебазирование { $name }: продолжите для завершения
        [one] Перебазирование { $name }: конфликт в { $conflicts } файле
        [few] Перебазирование { $name }: конфликты в { $conflicts } файлах
        [many] Перебазирование { $name }: конфликты в { $conflicts } файлах
       *[other] Перебазирование { $name }: конфликты в { $conflicts } файлах
    }
source-control-abort-merge = Прервать слияние…
source-control-abort-rebase = Прервать перебазирование…

source-control-message = Сообщение коммита
source-control-write-message = Написать сообщение коммита
source-control-stop-writing-message = Остановить генерацию сообщения
source-control-writing-message = Чтение изменений…
source-control-write-message-failed = Не удалось написать сообщение
source-control-message-all-kept = Ничего не отправлено, так как все изменённые файлы скрыты от ИИ.
source-control-message-files-kept =
    { $count ->
        [one] { $count } файл скрыт от ИИ
        [few] { $count } файла скрыты от ИИ
        [many] { $count } файлов скрыто от ИИ
       *[other] { $count } файла скрыто от ИИ
    }
source-control-ai-said-nothing = Модель вернула пустой ответ. Повторите попытку.
source-control-ai-no-answer = Ответ не получен. Повторите попытку.
source-control-message-placeholder = Сообщение ({ $key } для коммита в { $branch })
source-control-commit-and-push = Закоммитить и отправить
source-control-continue-rebase = Продолжить перебазирование
source-control-more-ways-to-commit = Другие способы коммита
source-control-only-media = «Проиндексировать всё» пропускает видео- и аудиофайлы. Добавьте их в индекс по отдельности, если нужно закоммитить.
source-control-left-out = Пропущено при «Проиндексировать всё»
source-control-nothing-staged-now = Нет проиндексированных изменений
source-control-amend = Дополнить последний коммит
source-control-undo-commit = Отменить последний коммит

source-control-remote-branches = Удалённые ветки
source-control-tags = Теги
source-control-modified = изменён
source-control-added = добавлен
source-control-new = новый
source-control-deleted = удалён
source-control-renamed = переименован
source-control-in-conflict = конфликт
source-control-upstream-gone = удалённая ветка удалена
source-control-just-now = Только что
source-control-minutes-ago =
    { $count ->
        [one] { $count } минуту назад
        [few] { $count } минуты назад
        [many] { $count } минут назад
       *[other] { $count } минуты назад
    }
source-control-hours-ago =
    { $count ->
        [one] { $count } час назад
        [few] { $count } часа назад
        [many] { $count } часов назад
       *[other] { $count } часа назад
    }
source-control-days-ago =
    { $count ->
        [one] { $count } день назад
        [few] { $count } дня назад
        [many] { $count } дней назад
       *[other] { $count } дня назад
    }

source-control-open-changes = Открыть изменения
source-control-open-file = Открыть файл
source-control-stage = Проиндексировать
source-control-unstage = Убрать из индекса
source-control-mark-resolved = Отметить как разрешённый
source-control-discard-ellipsis = Отбросить…
source-control-add-to-gitignore = Добавить в .gitignore
source-control-copy-path = Копировать путь
source-control-show-in-folder = Показать в папке
source-control-show-in-explorer = Показать в проводнике
source-control-settings = Настройки…
source-control-switch-to = Переключиться на
source-control-new-branch = Новая ветка…
source-control-new-branch-from-here = Новая ветка отсюда…
source-control-merge-into-current = Слить в текущую ветку
source-control-rename-branch = Переименовать…
source-control-delete-branch = Удалить…
source-control-stash = Отложить (Stash)
source-control-stash-changes = Отложить изменения
source-control-stash-staged = Отложить проиндексированные изменения
source-control-stash-apply-latest = Применить последнее
source-control-stash-pop-latest = Извлечь последнее
source-control-stash-apply = Применить
source-control-stash-pop = Извлечь
source-control-stash-drop = Удалить…
source-control-stash-show = Показать изменения
source-control-stash-show-failed = Не удалось прочитать отложенные изменения

source-control-fetching = Загрузка сведений (Fetch)…
source-control-pulling = Получение изменений…
source-control-pushing = Отправка…
source-control-staging = Индексация…
source-control-thread-changes = ИИ изменяет репозиторий…
source-control-plugin-changes = Плагин изменяет репозиторий…
source-control-unstaging = Удаление из индекса…
source-control-discarding = Отбрасывание изменений…
source-control-committing = Создание коммита…
source-control-undoing-commit = Отмена последнего коммита…
source-control-rebasing = Перебазирование…
source-control-switching = Переключение ветки…
source-control-renaming = Переименование…
source-control-deleting = Удаление…
source-control-merging = Слияние…
source-control-going-back = Возврат…
source-control-aborting = Прерывание…
source-control-stashing = Сохранение в Stash…
source-control-applying-stash = Применение Stash…

source-control-fetch-failed = Не удалось выполнить fetch
source-control-pull-failed = Получение остановлено
source-control-push-failed = Не удалось отправить
source-control-clone-failed = Не удалось клонировать репозиторий
source-control-stage-failed = Не удалось проиндексировать
source-control-unstage-failed = Не удалось убрать из индекса
source-control-ignore-failed = Не удалось добавить в .gitignore
source-control-discard-failed = Не удалось отбросить изменения
source-control-commit-failed = Не удалось создать коммит
source-control-undo-commit-failed = Не удалось отменить последний коммит
source-control-rebase-failed = Перебазирование остановлено
source-control-switch-failed = Не удалось переключить ветку
source-control-create-branch-failed = Не удалось создать ветку
source-control-rename-branch-failed = Не удалось переименовать ветку
source-control-delete-branch-failed = Не удалось удалить ветку
source-control-merge-failed = Слияние остановлено
source-control-go-back-failed = Не удалось вернуться
source-control-moved-since = С тех пор ветка или проиндексированные изменения изменились, поэтому ничего не отменено.
source-control-abort-failed = Не удалось прервать операцию
source-control-stash-failed = Не удалось отложить изменения
source-control-apply-stash-failed = Не удалось применить все отложенные изменения
source-control-drop-stash-failed = Не удалось удалить отложенные изменения
source-control-save-failed = Не удалось сохранить документ
source-control-start-failed = Не удалось создать репозиторий
source-control-has-conflicts = В некоторых файлах есть конфликты. Разрешите их в разделе «Конфликты слияния».
source-control-took-too-long = Операция Git заняла слишком много времени и была остановлена
source-control-git-was-busy = Другая команда Git уже использует этот репозиторий. Повторите попытку.
source-control-not-staged-again = Ваши изменения возвращены, но ранее проиндексированные файлы теперь убраны из индекса.
source-control-loose-commits-title = Сохранить эти коммиты?
source-control-loose-commits-question =
    { $count ->
        [one] { $count } коммит не принадлежит ни одной ветке. Если вы переключитесь, он здесь больше не появится.
        [few] { $count } коммита не принадлежат ни одной ветке. Если вы переключитесь, они здесь больше не появятся.
        [many] { $count } коммитов не принадлежат ни одной ветке. Если вы переключитесь, они здесь больше не появятся.
       *[other] { $count } коммита не принадлежат ни одной ветке. Если вы переключитесь, они здесь больше не появятся.
    }
source-control-loose-commits-leave = Уйти без них
source-control-unmerged-title = Отметить как разрешённый?
source-control-unmerged-question = Файл { $name } всё ещё выглядит неслитым: он содержит маркеры конфликтов Git или изменения только одной стороны.
source-control-unmerged-anyway = Всё равно отметить
source-control-still-stashed = Не удалось восстановить ваши изменения на этой ветке. Они сохранены в самой свежей записи Stash.
source-control-stash-message = HikariSub: отложенные изменения
source-control-stash-left-behind = Ваши отложенные изменения всё ещё находятся в самой свежей записи Stash. Извлеките её, чтобы восстановить их.

source-control-discard-title = Отбросить изменения
source-control-discard = Отбросить
source-control-discard-question =
    { $count ->
        [one] Отбросить изменения в { $count } файле? Это действие нельзя отменить. Новый файл переместится в корзину.
        [few] Отбросить изменения в { $count } файлах? Это действие нельзя отменить. Новые файлы переместятся в корзину.
        [many] Отбросить изменения в { $count } файлах? Это действие нельзя отменить. Новые файлы переместятся в корзину.
       *[other] Отбросить изменения в { $count } файлах? Это действие нельзя отменить. Новые файлы переместятся в корзину.
    }
source-control-abort-merge-title = Прервать слияние
source-control-abort-merge-question = Прервать слияние? Файлы вернутся к прежнему состоянию, а разрешённые конфликты будут потеряны.
source-control-abort-merge-now = Прервать слияние
source-control-abort-rebase-title = Прервать перебазирование
source-control-abort-rebase-question = Прервать перебазирование? Ветка вернётся к прежнему состоянию, а разрешённые конфликты будут потеряны.
source-control-abort-rebase-now = Прервать перебазирование
source-control-drop-stash-title = Удалить запись Stash
source-control-drop-stash-question = Удалить «{ $name }»? Сохранённые в ней изменения будут потеряны.
source-control-drop-stash-now = Удалить
source-control-delete-branch-title = Удалить ветку
source-control-delete-branch-question = Удалить локальную ветку { $name }?
source-control-delete-branch-now = Удалить
source-control-delete-unmerged-question = В ветке { $name } есть неслитые коммиты. Всё равно удалить? Эти коммиты могут быть потеряны.
source-control-delete-anyway = Всё равно удалить
source-control-undo-commit-title = Отменить последний коммит
source-control-undo-commit-question = Отменить последний коммит? Его изменения останутся в индексе.
source-control-undo-commit-joins-staged = Они окажутся в индексе вместе с уже проиндексированными изменениями.
source-control-commit-undone-title = Последний коммит отменён
source-control-commit-undone = Его изменения остались в индексе. Git всё ещё хранит этот коммит как { $commit }.
source-control-undo-commit-now = Отменить коммит
source-control-amend-title = Дополнить последний коммит
source-control-amend-anyway = Всё равно дополнить
source-control-commit-is-published = Последний коммит уже отправлен в { $name }. Его изменение потребует принудительной отправки (force push).
source-control-committer-title = Кто делает коммит?
source-control-committer-about = Git требует имя и адрес электронной почты. Они записываются в каждый коммит и видны всем, у кого есть доступ к репозиторию.
source-control-committer-name = Имя
source-control-committer-email = Электронная почта
source-control-committer-go = Сохранить и продолжить
source-control-no-committer = Git нужны ваши имя и почта. Сделайте коммит здесь один раз, чтобы задать их.
source-control-merge-title = Слияние
source-control-merge-question = Слить { $name } в { $into }?
source-control-merge-over-changes = Есть незафиксированные изменения. Если слияние остановится из-за конфликтов, после его прерывания они могут восстановиться не полностью.
source-control-merged = Ветка { $name } слита в { $into }. До слияния { $into } указывала на { $commit }.
source-control-merge-nothing-new = В { $name } нет ничего нового для { $into }.
source-control-merge-now = Слить
source-control-lock-title = Репозиторий заблокирован
source-control-lock-question = Git оставил файл блокировки в { $name }, вероятно из-за прерванной команды. HikariSub сейчас не запускает там Git. Если Git работает в другой программе или терминале, дайте ему завершиться. Иначе удалите блокировку, чтобы продолжить. Ваши файлы не пострадают.
source-control-lock-remove = Удалить блокировку
source-control-lock-removed = Блокировка удалена. Повторите попытку.
source-control-lock-not-removed = Не удалось удалить блокировку. Возможно, ею всё ещё пользуется другой процесс.
source-control-large-files-title = Крупные файлы
source-control-large-file = { $name } — { $size }
source-control-large-files-why = Крупные файлы замедляют работу с репозиторием для всех участников.
source-control-track-with-lfs = Отслеживать через Git LFS
source-control-commit-anyway = Всё равно закоммитить
source-control-unsaved-title = Несохранённые изменения
source-control-unsaved-question =
    { $count ->
        [one] В { $count } открытом документе есть несохранённые изменения. Git видит только сохранённые файлы.
        [few] В { $count } открытых документах есть несохранённые изменения. Git видит только сохранённые файлы.
        [many] В { $count } открытых документах есть несохранённые изменения. Git видит только сохранённые файлы.
       *[other] В { $count } открытых документах есть несохранённые изменения. Git видит только сохранённые файлы.
    }
source-control-save-and-continue = Сохранить и продолжить
source-control-stash-and-continue = Отложить и продолжить
source-control-start-title = Создать репозиторий
source-control-start-about = Git будет вести историю изменений этой папки. Файл .gitignore исключит из неё следующие файлы:
source-control-start-now = Создать
source-control-start-without-gitignore = Создать без .gitignore
source-control-new-branch-title = Новая ветка
source-control-rename-branch-title = Переименовать ветку
source-control-branch-name = Имя ветки
source-control-branch-name-not-allowed = Недопустимое имя ветки Git. Не используйте пробелы и символы вроде ~ ^ : ? * [
source-control-branch-name-taken = Ветка с именем { $name } уже существует

source-control-fetch = Загрузить сведения (Fetch)
source-control-pull-rebase = Получить (rebase)
source-control-publish-branch = Опубликовать ветку
source-control-pull-first = В удалённой ветке есть более новые коммиты. Сначала получите их.
source-control-no-push-remote = Git не знает, куда отправлять эту ветку. Отправьте её один раз из терминала командой: git push -u <remote> <branch>
source-control-pushed-to-unknown-site = Отправлено в { $name }. Чтобы видеть здесь запросы на слияние, выберите «Подключить этот хостинг…» на панели запросов на слияние.
source-control-sign-in-first = Для отправки в { $name } требуется вход.
source-control-use-password = Использовать пароль или токен
source-control-rejected-title = Отправка отклонена
source-control-rejected-question = В { $name } есть более новые коммиты. Сначала получите их, затем отправьте снова.
source-control-pull-and-push = Получить, затем отправить
source-control-force-push = Принудительная отправка (with lease)…
source-control-force-push-title = Принудительная отправка
source-control-force-push-question = Заменить { $name } вашей веткой? Коммиты, которые есть только на сервере, будут потеряны. Если кто-то отправил новые коммиты, которых у вас ещё нет, отправка отменится.
source-control-force-push-now = Отправить принудительно

source-control-sign-in-to = Git требуется вход на { $name }
source-control-sign-in-as = Git требуется пароль или токен для { $user } на { $name }
source-control-sign-in-not-encrypted = Это соединение не зашифровано. Другие в сети могут перехватить ваш пароль.
source-control-user-name = Имя пользователя
source-control-password-or-token = Пароль или токен
source-control-password = Пароль
source-control-ssh-password-for = SSH требуется пароль для { $name }
source-control-passphrase-for = SSH требуется парольная фраза для ключа { $name }
source-control-git-asks = Git запрашивает: { $name }
source-control-touch-key = Коснитесь ключа безопасности для продолжения
source-control-new-host-title = Неизвестный сервер
source-control-new-host-question = Первое подключение по SSH к { $name }. Доверяйте ему, только если этот отпечаток совпадает с ключом владельца сервера:
source-control-trust-host = Доверять этому серверу
source-control-no-password-store = Системное хранилище паролей недоступно
source-control-not-signed-in = Вход не выполнен, или сервер отклонил ваши учётные данные
source-control-server-not-trusted = SSH не доверяет ключу сервера. Подробности указаны ниже.

source-control-clone-title = Клонировать репозиторий
source-control-clone-now = Клонировать
source-control-clone-address = Адрес
source-control-clone-parent = Папка для размещения
source-control-clone-choose = Выбрать…
source-control-clone-name = Имя новой папки
source-control-clone-trust = Доверять этой папке
source-control-clone-name-not-allowed = Недопустимое имя папки
source-control-clone-name-taken = Файл или папка с таким именем уже существует
source-control-clone-connecting = Подключение…
source-control-clone-downloading = Загрузка…
source-control-clone-unpacking = Распаковка…
source-control-clone-writing = Запись файлов…

source-control-ahead-and-behind = { $ahead } к отправке, { $behind } к получению
source-control-options-git = Git
source-control-options-git-path = Программа Git
source-control-options-git-path-help = Оставьте пустым, чтобы использовать системный Git
source-control-options-git-at = Git { $version } · { $path }
source-control-options-git-bundled = Git { $version } · встроен в HikariSub
source-control-options-fetching = Обновление сведений
source-control-options-fetch = Загружать сведения автоматически
source-control-options-fetch-help = Проверяет новые коммиты каждые 5 минут и при возвращении в HikariSub. Никогда не запрашивает вход.

source-control-disk-and-staged = На диске ↔ в индексе
source-control-staged-and-commit = В индексе ↔ последний коммит
source-control-disk-and-before-merge = На диске (с маркерами конфликтов) ↔ до слияния
source-control-commit-and-parent = Коммит { $name } ↔ родительский коммит
source-control-stashed-and-before = В Stash ↔ предыдущий коммит
source-control-previous-change = Предыдущее изменение
source-control-next-change = Следующее изменение
source-control-changes-mode = Показывать изменения как
source-control-changes-layout = Вид
source-control-inline = В одну колонку
source-control-side-by-side = Рядом
source-control-unchanged-lines =
    { $count ->
        [one] { $count } строка без изменений
        [few] { $count } строки без изменений
        [many] { $count } строк без изменений
       *[other] { $count } строки без изменений
    }
source-control-unchanged-text-lines =
    { $count ->
        [one] { $count } строка без изменений
        [few] { $count } строки без изменений
        [many] { $count } строк без изменений
       *[other] { $count } строки без изменений
    }
source-control-column-start = Начало
source-control-column-end = Конец
source-control-column-style = Стиль
source-control-column-actor = Персонаж
source-control-column-effect = Эффект
source-control-column-layer = Слой
source-control-column-margins = Отступы
source-control-column-text = Текст
source-control-became-comment = Стало комментарием
source-control-became-dialogue = Больше не комментарий
source-control-no-differences = Различий нет
source-control-no-file = нет файла
source-control-megabytes = { $size } МБ
source-control-binary-file = Двоичный файл · { $old } → { $new }
source-control-file-too-large = Файл слишком велик для сравнения · { $old } → { $new }
source-control-stage-line = Проиндексировать эту строку
source-control-stage-change = Проиндексировать это изменение
source-control-unstage-line = Убрать эту строку из индекса
source-control-unstage-change = Убрать это изменение из индекса
source-control-discard-line = Отбросить эту строку…
source-control-discard-change = Отбросить это изменение…
source-control-discard-line-title = Отбросить изменение строки
source-control-discard-line-question = Вернуть эту строку в прежнее состояние? Это действие нельзя отменить.
source-control-discard-change-title = Отбросить изменение
source-control-discard-change-question = Вернуть это изменение? Это действие нельзя отменить.
source-control-changed-meanwhile = Файл изменился с момента загрузки этого окна, поэтому ничего не применено. Обновите и повторите попытку.

source-control-compare-rows-with = Сравнить строки с…
source-control-last-commit = Последний коммит (HEAD)
source-control-recent-commits = Недавние коммиты
source-control-added-since = Добавлено после { $name }
source-control-changed-since = Изменено после { $name }: { $fields }
source-control-removed-since =
    { $count ->
        [one] Удалена { $count } строка после { $name }
        [few] Удалено { $count } строки после { $name }
        [many] Удалено { $count } строк после { $name }
       *[other] Удалено { $count } строки после { $name }
    }
source-control-field-comment = Комментарий

source-control-line-history = История строки…
source-control-line-history-failed = Не удалось прочитать историю строки
source-control-not-committed-yet = Ещё не закоммичено
source-control-line-added = Добавлена
source-control-line-changed-text = { $fields } · «{ $old }» → «{ $new }»
source-control-line-converted-from = Преобразована из { $name }
source-control-line-not-found-before = В более ранних коммитах совпадений для этой строки не найдено
source-control-line-more-before = Возможны более ранние изменения
source-control-line-shallow-clone = В этом клоне нет более ранних коммитов

source-control-set-up-drivers = Слияние субтитров с помощью HikariSub…
source-control-drivers-title = Слияние субтитров с помощью HikariSub
source-control-drivers-question =
    Git будет объединять и сравнивать файлы .ass и .hss в этом репозитории построчно, в том числе из терминала. Это запишет путь к HikariSub в .git/config этого клона.

    Git также перестанет преобразовывать переводы строк в этих файлах и заново выгрузит неизменённые файлы с ранее преобразованными окончаниями строк.
source-control-drivers-lines =
    Добавит эти строки в .gitattributes отдельным коммитом:

    { $lines }
source-control-drivers-now = Настроить
source-control-drivers-missing = Этот репозиторий объединяет субтитры с помощью HikariSub. Настройте это для текущего клона.
source-control-define-drivers = Настроить
source-control-setting-up-drivers = Настройка…
source-control-drivers-failed = Не удалось настроить слияние через HikariSub
source-control-drivers-unavailable = Git не может запустить HikariSub из этого формата пакета
source-control-drivers-done = Теперь Git объединяет и сравнивает субтитры здесь с помощью HikariSub.
source-control-attributes-not-committed = В .gitattributes уже были изменения, поэтому файл пока не закоммичен.
source-control-attributes-commit-failed = Не удалось закоммитить .gitattributes: { $reason }
source-control-attributes-kept =
    Эти строки .gitattributes уже задают другой драйвер и оставлены без изменений:
    { $name }
source-control-line-ends-left =
    Эти файлы пока сохраняют свои переводы строк:
    { $name }
source-control-line-ends-failed = Не все файлы удалось выгрузить заново: { $reason }
source-control-left-has-changes = в нём есть изменения
source-control-left-has-unsaved-edits = в нём есть несохранённые правки
source-control-left-failed = его не удалось заменить

source-control-accounts-sites = Хостинги Git
source-control-accounts-keywords = GitHub, GitLab, Codeberg, Forgejo, Gitea, вход, токен
source-control-accounts-about = Ваши учётные записи на хостингах Git для клонирования, получения, отправки и запросов на слияние. Токены хранятся в системном хранилище паролей.
source-control-account-signed-out = Вход не выполнен
source-control-account-signed-in = Выполнен вход как { $name }
source-control-account-until-closed = Выполнен вход как { $name } до закрытия HikariSub
source-control-account-sign-in = Войти…
source-control-account-sign-out = Выйти
source-control-sign-out-failed = Не удалось выйти
source-control-remove-host = Удалить
source-control-connect-another = Подключить другой хостинг…
source-control-account-sign-in-title = Вход
source-control-type-this-code = Введите этот код на странице хостинга
source-control-copy-code = Копировать
source-control-open-page = Открыть { $name }
source-control-open-page-again = Открыть страницу снова
source-control-code-ends-in = Код истечёт через { $time }
source-control-sign-in-starting = Запрос кода у { $name }…
source-control-sign-in-in-browser = Войдите в { $name } в браузере, затем вернитесь сюда.
source-control-sign-in-checking = Выполняется вход на { $name }…
source-control-sign-in-denied = { $name } сообщил, что вход был отменён.
source-control-sign-in-too-late = Время ожидания входа на { $name } истекло.
source-control-sign-in-not-offered = { $name } не поддерживает этот способ входа.
source-control-site-unreachable = Не удаётся подключиться к { $name }. Проверьте соединение.
source-control-site-asked-too-much = { $name } ограничивает частоту запросов. HikariSub подождёт перед повтором.
source-control-token-refused = { $name } отклонил этот вход.
source-control-try-again = Повторить
source-control-use-a-code = Использовать код
source-control-use-the-browser = Войти через браузер
source-control-use-a-token = Использовать токен
source-control-token = Токен
source-control-token-help-github = Создайте токен в настройках разработчика. Для классических токенов нужны права repo, workflow и read:org. Для детальных токенов нужны чтение и запись для Contents, Pull requests и Actions, а также чтение для Commit statuses и Metadata.
source-control-token-help-gitlab = Создайте персональный токен доступа в настройках профиля с областью api.
source-control-token-help-forgejo = Создайте токен в разделе Settings › Applications с правами write:repository, write:issue, read:user и read:organization. Для публикации новых репозиториев добавьте write:user или write:organization.
source-control-stay-until-closed = Оставаться в системе до закрытия HikariSub
source-control-connect-title = Подключить хостинг Git
source-control-connect = Подключить
source-control-host-address = Адрес
source-control-look-up = Определить
source-control-looking-up = Определение…
source-control-host-is-known = { $name } уже есть в списке.
source-control-host-not-recognised = Не удалось определить тип хостинга. Выберите тип и введите адрес API.
source-control-host-kind = Тип хостинга
source-control-host-api-url = Адрес API
source-control-host-client-id = Client ID (необязательно)
source-control-host-uses-app = Client ID: { $name }
source-control-client-id-help-github = Для входа по коду устройства создайте OAuth-приложение в настройках разработчика с URL обратного вызова { $name } и включённым device flow (секрет клиента не нужен). Без Client ID используйте токен.
source-control-client-id-help-gitlab = Для входа через браузер или по коду устройства добавьте приложение в настройках профиля с redirect URI { $name }, областью api и снятой галочкой Confidential (секрет не нужен). Без Client ID используйте токен.
source-control-client-id-help-forgejo = Для входа через браузер добавьте приложение OAuth2 в разделе Settings › Applications с redirect URI { $name } и снятой галочкой Confidential client (секрет не нужен). Без Client ID используйте токен.
source-control-edit-host = Изменить…
source-control-edit-host-title = Изменить хостинг Git
source-control-edit-host-save = Сохранить
source-control-signed-in-by-code = Код устройства
source-control-signed-in-by-browser = Браузер
source-control-signed-in-by-token = Токен
source-control-signed-in-with-rights = { $method } · { $scopes }
source-control-clone-from = С { $name }…
source-control-clone-pick = Клонировать один из ваших репозиториев
source-control-show-pull-requests-help = Показывает запросы на слияние репозитория проекта
source-control-publish = Опубликовать на…
source-control-publish-title = Опубликовать репозиторий
source-control-publish-now = Опубликовать
source-control-publish-site = Хостинг
source-control-publish-owner = Владелец
source-control-publish-name = Название
source-control-publish-about = Описание (необязательно)
source-control-publish-private = Приватный
source-control-publish-private-help = Виден только вам и приглашённым пользователям.
source-control-publish-private-shared-help = Виден участникам организации или группы и приглашённым пользователям.
source-control-publish-public-help = Виден всем.
source-control-publish-sign-in-first = Войдите на хостинг Git, где хотите опубликовать репозиторий.
source-control-publish-by-hand = Создайте пустой репозиторий на странице { $name } в браузере, затем вставьте сюда его адрес.
source-control-publish-address = Адрес
source-control-publishing = Публикация…
source-control-publish-failed = Не удалось опубликовать репозиторий
source-control-published = Репозиторий опубликован. «Отправить» будет загружать новые коммиты туда.
source-control-sign-in-at = Войти на { $name }
source-control-pr-no-remote = Опубликуйте этот репозиторий на хостинге Git, чтобы работать с запросами на слияние.
source-control-pr-not-at-site = Удалённый репозиторий не размещён на хостинге Git, поэтому у него нет запросов на слияние.
source-control-pr-unknown-site = HikariSub пока не распознаёт { $name }.
source-control-pr-signed-out = Войдите, чтобы увидеть здесь запросы на слияние.
source-control-pr-show-more = Показать ещё
source-control-pr-open-at-site = Открыть в браузере
source-control-pr-copy-link = Копировать ссылку
source-control-pr-verified = Подтверждён
source-control-pr-detail = { $author } · { $branch } → { $base } · { $age }
source-control-pr-approved = Одобрен
source-control-pr-changes-requested = Запрошены правки
source-control-pr-approvals = { $given } из { $needed } одобрений
source-control-pr-status = #{ $number } { $title }. { $state }
source-control-pr-asks-for-review = Запрошено ревью
source-control-checks-passed = Проверки пройдены
source-control-checks-failed = Проверки не пройдены
source-control-checks-running = Выполняются проверки
source-control-pr-create-title = Создать запрос на слияние
source-control-mr-create-title = Создать запрос на слияние
source-control-pr-create-now = Создать
source-control-pr-title = Заголовок
source-control-pr-description = Описание
source-control-pr-base = Базовая ветка
source-control-pr-as-draft = Черновик
source-control-pr-creating = Создание запроса на слияние…
source-control-pr-pushes-and-asks = Отправляет { $branch } в { $from } и открывает запрос на слияние в { $to }.
source-control-pr-asks = Открывает запрос на слияние { $branch } из { $from } в { $to }.
source-control-pr-not-created = Не удалось создать запрос на слияние
source-control-pr-created = Создан запрос на слияние #{ $number }.
source-control-mr-created = Создан запрос на слияние !{ $number }.
source-control-options-notifications = Уведомления рабочего стола
source-control-options-notifications-help = Уведомляет, когда у вас запрашивают ревью или завершаются проверки в вашей ветке.
source-control-options-grid = Таблица субтитров
source-control-options-row-marks = Отмечать изменённые строки
source-control-options-row-marks-help = Помечает строки, изменённые после последнего коммита
source-control-options-line-history = Показывать, кто последним изменил строку
source-control-options-line-history-help = Наведите на номер строки, чтобы увидеть коммит
source-control-pr-open = Открыть запрос на слияние
source-control-mr-open = Открыть запрос на слияние
source-control-pr-conversation = Обсуждение
source-control-pr-files = Файлы ({ $count })
source-control-pr-files-label = Изменённые файлы
source-control-pr-checks = Проверки ({ $count })
source-control-pr-checks-label = Проверки
source-control-pr-wants = { $author } хочет слить { $branch } в { $base }
source-control-pr-check-out = Переключиться
source-control-pr-checked-out = Текущая ветка
source-control-pr-merge = Слить
source-control-pr-merge-methods = Другие способы слияния
source-control-pr-merge-commit = Коммит слияния
source-control-pr-squash = Объединить (Squash) и слить
source-control-pr-rebase = Перебазировать и слить
source-control-pr-merge-question = Слить #{ $number } в { $base }?
source-control-pr-mark-ready = Отметить готовым к ревью
source-control-pr-to-draft = Перевести в черновик
source-control-pr-close = Закрыть…
source-control-pr-close-title = Закрыть запрос на слияние
source-control-pr-close-question = Закрыть #{ $number } без слияния?
source-control-pr-close-now = Закрыть
source-control-more = Ещё
source-control-pr-blocked-account = Ваша учётная запись не может выполнять слияние здесь
source-control-pr-blocked-draft = Черновики нельзя слить
source-control-pr-blocked-conflicts = Есть конфликты
source-control-pr-blocked-behind = Ветка отстаёт от базовой
source-control-pr-blocked-approvals =
    { $count ->
        [one] Требуется { $count } одобрение
        [few] Требуется { $count } одобрения
        [many] Требуется { $count } одобрений
       *[other] Требуется { $count } одобрения
    }
source-control-pr-blocked-approval = Требуется одобрение
source-control-pr-blocked-threads = Сначала закройте открытые обсуждения
source-control-pr-blocked-unknown = Проверка возможности слияния…
source-control-pr-blocked-rule = Заблокировано правилом репозитория
source-control-pr-no-description = Без описания
source-control-pr-did-approve = { $author } одобрил(а)
source-control-pr-did-request-changes = { $author } запросил(а) правки
source-control-pr-did-review = { $author } оставил(а) ревью
source-control-pr-was-dismissed = Ревью от { $author } отозвано
source-control-pr-write-comment = Написать комментарий
source-control-pr-write-reply = Написать ответ
source-control-pr-comment = Комментировать
source-control-pr-comment-here = Комментировать эту строку
source-control-pr-approve = Одобрить
source-control-pr-request-changes = Запросить правки
source-control-pr-review-summary = Итог вашего ревью
source-control-pr-pending =
    { $count ->
        [one] Черновик ревью · { $count } комментарий
        [few] Черновик ревью · { $count } комментария
        [many] Черновик ревью · { $count } комментариев
       *[other] Черновик ревью · { $count } комментария
    }
source-control-pr-submit = Отправить ревью
source-control-pr-submit-as = Отправить как…
source-control-pr-maybe-sent = Время ожидания { $name } истекло. Возможно, ответ уже отправлен — проверьте перед повторной отправкой.
source-control-pr-new-commits = Есть новые коммиты.
source-control-pr-default-branch = Основная ветка
source-control-pr-new-commits-wait = Доступны новые коммиты. Отправьте или отбросьте черновые комментарии, чтобы загрузить их.
source-control-pr-show-new-commits = Показать их
source-control-pr-read-the-rest = Читать дальше в браузере
source-control-pr-leave-title = Неотправленные комментарии
source-control-pr-leave-question = Ваши черновые комментарии не отправлены и будут потеряны.
source-control-pr-leave-now = Отбросить и закрыть
source-control-pr-resolved = Закрыто
source-control-pr-outdated = Устарело
source-control-pr-comment-count =
    { $count ->
        [one] { $count } комментарий
        [few] { $count } комментария
        [many] { $count } комментариев
       *[other] { $count } комментария
    }
source-control-pr-thread-count =
    { $count ->
        [one] { $count } ветка обсуждения
        [few] { $count } ветки обсуждения
        [many] { $count } веток обсуждения
       *[other] { $count } ветки обсуждения
    }
source-control-pr-reply = Ответить
source-control-pr-resolve = Закрыть
source-control-pr-unresolve = Открыть снова
source-control-pr-new-comment = Новый комментарий
source-control-pr-pending-comment = Черновой комментарий
source-control-pr-draft-by-ai = Черновик · ИИ
source-control-pr-review-with-ai = Провести ревью с ИИ
source-control-pr-ai-reviewing = Подготовка черновика ревью. Ничего не публикуется, пока вы не отправите его.
source-control-pr-stop-ai-review = Остановить
source-control-pr-ai-review-failed = Не удалось составить ревью
source-control-pr-ai-review-ready = Ревью готово
source-control-pr-ai-no-review = Модель не вернула корректного ревью. Повторите попытку.
source-control-pr-ai-read-a-part = Этот запрос на слияние велик, поэтому проверена только часть изменений.
source-control-pr-add-to-review = Добавить к ревью
source-control-pr-edit-comment = Изменить
source-control-pr-remove-comment = Удалить
source-control-pr-suggested-change = Предложенное изменение
source-control-pr-took-seconds = { $seconds } с
source-control-pr-took-minutes = { $minutes } мин { $seconds } с
source-control-pr-no-checks = Для этого запроса на слияние проверки не запускались.
source-control-pr-run-failed-again = Перезапустить упавшие
source-control-pr-skipped = Пропущено
source-control-pr-open-log = Открыть журнал
source-control-pr-fetching = Загрузка запроса на слияние…
source-control-pr-not-fetched = Не удалось прочитать изменённые файлы
source-control-pr-reading-files = Чтение изменённых файлов…
source-control-pr-trust-to-fetch = Доверьтесь этой папке, чтобы загрузить изменённые файлы.
source-control-pr-try-again = Повторить
source-control-pr-apply-suggestion = Применить предложение
source-control-pr-open-to-apply = Откройте файл, чтобы применить
source-control-pr-suggestion-applied = Предложение применено к { $name }. Изменения ещё не сохранены.
source-control-pr-suggestion-does-not-fit = Не удалось применить предложение: строка изменилась или предложение добавляет/удаляет строки.
source-control-open-review-thread = Открыть ветку обсуждения
source-control-clone-url-invalid = Введите адрес репозитория в формате https://, ssh:// или git@
source-control-clone-your-github-repos = Ваши репозитории GitHub
source-control-clone-filter-repos = Фильтр репозиториев…
source-control-clone-include-private = Включить приватные репозитории…
source-control-clone-connecting-github = Подключение…
source-control-clone-cancel-connect = Отмена
source-control-clone-loading-repos = Загрузка репозиториев…
source-control-clone-no-repos = Репозитории не найдены.
source-control-clone-no-matching-repos = Подходящих репозиториев нет.
source-control-clone-private-badge = Приватный
source-control-clone-refresh-repos = Обновить
source-control-clone-retry = Повторить
source-control-github-clone-section = Клонирование с GitHub
source-control-github-clone-description = Подключите приложение GitHub «HikariSub Repository Reader» с доступом только на чтение (Contents: read, Metadata: read), чтобы просматривать и клонировать приватные репозитории GitHub. Коммиты, pull и push остаются в «Контроле версий».
source-control-github-clone-connected = Приватные репозитории GitHub подключены.
source-control-github-clone-not-connected = Пока вы не подключите приватные репозитории, отображаются только публичные репозитории GitHub.
source-control-github-clone-connect = Подключить приватные репозитории…
source-control-github-clone-disconnect = Отключить
source-control-github-clone-open-browser = Открыть браузер снова
