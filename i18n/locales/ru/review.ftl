review-review = Проверка

review-line-24de805a = Строка

review-line-11b8d75f = Строка { $arg1 }

review-deleted-line = Удалённая строка

review-new-line = Новая строка { $arg1 }

review-style = Стиль { $arg1 }

review-script-info = Свойства скрипта { $arg1 }

review-deleted = Удалено

review-new = Новое

review-removed = Удалено

review-text =
    { $count ->
        [one] { $arg1 }: { $count }
        [few] { $arg1 }: { $count }
        [many] { $arg1 }: { $count }
       *[other] { $arg1 }: { $count }
    }

review-changed = Изменено, { $arg1 }

review-new-file = Новый файл, { $arg1 }

review-new-file-line-s =
    { $count ->
        [one] Новый файл, { $count } строка
        [few] Новый файл, { $count } строки
        [many] Новый файл, { $count } строк
       *[other] Новый файл, { $count } строки
    }

review-changed-lines = Изменено, +{ $arg1 } −{ $arg2 } строк

review-re-view = П&роверка

review-show-in-review-panel = Показать в панели проверки

review-ai-change-s-to-review =
    { $count ->
        [one] { $count } изменение ИИ на проверке
        [few] { $count } изменения ИИ на проверке
        [many] { $count } изменений ИИ на проверке
       *[other] { $count } изменения ИИ на проверке
    }

review-restore-checkpoint = Восстановить контрольную точку

review-every-ai-change-from-this = Отменяет все изменения ИИ начиная с этого шага (включая принятые) во всех затронутых вкладках — по одному шагу истории на вкладку.

review-other-change-s =
    { $count ->
        [one] { $count } другое изменение
        [few] { $count } других изменения
        [many] { $count } других изменений
       *[other] { $count } других изменения
    }

review-line-s =
    { $count ->
        [one] { $count } строка
        [few] { $count } строки
        [many] { $count } строк
       *[other] { $count } строки
    }

review-also-undo-my-edits-to =
    { $count ->
        [one] Также отменить мои правки в { $count } строке, изменённой после ИИ
        [few] Также отменить мои правки в { $count } строках, изменённых после ИИ
        [many] Также отменить мои правки в { $count } строках, изменённых после ИИ
       *[other] Также отменить мои правки в { $count } строках, изменённых после ИИ
    }

review-your-other-edits-stay-undo = Остальные ваши правки сохранятся. Вы можете отменить это действие, чтобы вернуть изменения ИИ.

review-restore = Восстановить

review-cancel = Отмена

review-quit = Выйти

review-keep-the-ai-s-file = Сохранить изменения ИИ в файлах?

review-and-more =
    { $count ->
        [one] и ещё { $count }
        [few] и ещё { $count }
        [many] и ещё { $count }
       *[other] и ещё { $count }
    }

review-discard-all = Отбросить все

review-some-files-weren-t-kept = Не удалось сохранить некоторые файлы.

review-they-changed-on-disk-after = Они либо изменились на диске после записи ИИ, либо их не удалось записать. Они остались в панели проверки.

review-the-file-couldn-t-be = Не удалось записать файл.

review-it-stays-in-the-review = Он остался на проверке. Убедитесь, что папка существует и доступна для записи, затем повторите попытку.

review-project-files = Файлы проекта

review-file-s =
    { $count ->
        [one] { $count } файл
        [few] { $count } файла
        [many] { $count } файлов
       *[other] { $count } файла
    }

review-also-put-back-file-s =
    { $count ->
        [one] Также восстановить { $count } файл, изменённый на диске после принятия
        [few] Также восстановить { $count } файла, изменённых на диске после принятия
        [many] Также восстановить { $count } файлов, изменённых на диске после принятия
       *[other] Также восстановить { $count } файла, изменённых на диске после принятия
    }

review-keep-ai-change = Принять изменение ИИ

review-undo-ai-change = Отменить изменение ИИ

review-next-ai-change = Следующее изменение ИИ

review-previous-ai-change = Предыдущее изменение ИИ

review-keep-all = Принять все

review-undo-all = Отменить все

review-before-turn = До шага { $arg1 }

review-ai-change = Изменение ИИ

review-changed-by = Изменено: { $arg1 }

review-undo = Отменить

review-keep = Принять

review-of = { $arg1 } из { $arg2 }

review-the-ai-added-this-line = ИИ добавил эту строку.

review-you-changed-this-line-after = Вы изменили эту строку после ИИ. Отмена вернёт версию до ИИ и сбросит вашу правку.

review-undo-anyway = Всё равно отменить

review-change-s-to-review =
    { $count ->
        [one] { $count } изменение на проверке
        [few] { $count } изменения на проверке
        [many] { $count } изменений на проверке
       *[other] { $count } изменения на проверке
    }

review-nothing-to-review = Нечего проверять

review-turn = Шаг { $arg1 }

review-sub-agent = Подагент { $arg1 }

review-by = Автор: { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [one] Вы изменили { $count } строку после этого изменения ИИ. Отмена вернёт версию до ИИ и сбросит вашу правку.
        [few] Вы изменили { $count } строки после этого изменения ИИ. Отмена вернёт версию до ИИ и сбросит ваши правки.
        [many] Вы изменили { $count } строк после этого изменения ИИ. Отмена вернёт версию до ИИ и сбросит ваши правки.
       *[other] Вы изменили { $count } строки после этого изменения ИИ. Отмена вернёт версию до ИИ и сбросит ваши правки.
    }

review-all-kept-or-undone = Всё принято или отменено

review-you-edited-it-since = изменено вами

review-you-changed-it-after-this = Вы изменили это после правки ИИ. Отмена вернёт прежнюю версию и сбросит вашу правку.

review-changed-on-disk-since = { $arg1 } · изменено на диске

review-the-file-changed-on-disk = Этот файл изменился на диске после записи ИИ. Принятие перезапишет его версией ИИ.

review-keep-anyway = Всё равно принять

review-not-a-text-file-or = Не текстовый файл или слишком велик для сравнения.

review-you-edited-some-of-these = Вы изменили часть этих строк после ИИ. Выберите, оставить ваши правки или тоже отменить их.

review-undo-all-anyway = Всё равно отменить все

review-leave-my-edits = Оставить мои правки

review-changes-the-ai-makes-to = Изменения, внесённые ИИ в эту вкладку, отображаются здесь, пока вы их не примете или не отмените.

review-also-to-review = Также на проверке

review-change-s =
    { $count ->
        [one] { $count } изменение
        [few] { $count } изменения
        [many] { $count } изменений
       *[other] { $count } изменения
    }

review-go-to-tab = Перейти ко вкладке

review-show-the-review-panel = Показать панель проверки

review-sub-agents = Подагенты: { $arg1 }

review-keeps-or-undoes-the-ai = Принимает или отменяет изменения ИИ

review-keeps-the-ai-s-change = Принимает изменение ИИ в этой строке

review-undoes-the-ai-s-change = Отменяет изменение ИИ в этой строке

review-goes-to-the-next-line = Переходит к следующей строке с изменением ИИ

review-goes-to-the-previous-line = Переходит к предыдущей строке с изменением ИИ

review-keeps-every-waiting-ai-change = Принимает все ожидающие изменения ИИ

review-undoes-every-waiting-ai-change = Отменяет все ожидающие изменения ИИ

review-shows-the-review-panel = Показывает панель проверки
