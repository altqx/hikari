project-settings-unreadable-kept-from-ai = Не удалось прочитать файл настроек этого проекта, поэтому его файлы скрыты от ИИ: { $path }

project-in-project-toml-looks-like = Параметр { $arg1 } в project.toml пропущен, так как похож на секретный ключ. Храните ключи в .hikari/credentials.toml или в переменных окружения.

project-project-settings-e7549066 = Настройки проекта

project-could-not-be-read-so-335d3d13 = Не удалось прочитать { $arg1 }, поэтому его настройки не применены.

project-a-project-can-t-set = Проект не может переопределять { $arg1 }, поэтому значение из project.toml пропущено.

project-the-project-font-folder-can = Не удалось открыть папку шрифтов проекта { $arg1 }.

project-open-folder = Открыть папку

project-is-not-a-folder = { $arg1 } не является папкой.

project-this-tab-now-uses-the = Эта вкладка теперь использует проект { $arg1 }.

project-this-project-has-its-own-5d10113c = В этом проекте есть собственные скрипты, настройки плагинов или ключи ИИ. Добавьте «{ $arg1 }» в доверенные, чтобы использовать их.

project-this-project-has-its-own-b13f822f = В этом проекте есть собственные ключи ИИ. Добавьте «{ $arg1 }» в доверенные, чтобы использовать их; пока Hikari AI работает с вашими ключами.

project-project-toml-holds-an-ai-0513fb6b = Ключ ИИ для { $arg1 } в project.toml пропущен. Храните ключи в .hikari/credentials.toml — этот файл не попадает в Git.

project-project-settings-5b75c9c0 = Настройки проекта…

project-this-file-is-in-the = Этот файл относится к проекту { $arg1 }.

project-open-project = Открыть проект

project-yours = Личные

project-uses-yours = Используются личные

project-set-in-this-project = Задано в этом проекте

project-set-in-project-local-toml = Задано в project.local.toml

project-project-a2805ad3 = Проект: { $arg1 }

project-not-set = Не задано

project-use-yours = Использовать личные

project-source-language = Язык оригинала

project-detect = Определять автоматически

project-target-language = Язык перевода

project-export-format = Формат экспорта

project-used-for-files-that-haven = Используется для файлов, которые ещё не экспортировались.

project-overridden-in-this-project = Переопределено в этом проекте

project-saving-a-file-writes-the = При сохранении файла включённые поля записываются в его раздел Script Info.

project-ask-before-changing-them-on = Спрашивать перед их изменением при сохранении

project-this-project-has-its-own-7bac3c1b = В этом проекте есть собственные скрипты или настройки плагинов. Добавьте «{ $arg1 }» в доверенные, чтобы запускать их.

project-trust-folder = Доверять папке

project-trust-folder-ask = Доверять папке…

project-trust-title = Доверять этой папке?

project-trust-question = Доверяйте { $folder }, только если знаете происхождение файлов в ней.

project-trust-runs = Код Lua в шаблонах и графах, скрипты проекта, а также хуки и фильтры Git будут запускаться с вашими правами без запроса.

project-trust-uses = Также будут использоваться настройки плагинов и ключи ИИ этого проекта.

project-trust-wide = В этой папке много подпапок. Доверие распространится на всё содержимое, включая файлы, добавленные позже.

project-trust-change-later = Это можно изменить в разделе «Настройки › Общие › Доверенные папки».

project-from = Из { $arg1 }

project-from-the-credentials-file = Из файла учётных данных

project-yours-project-not-trusted = Личные · проект не в доверенных

project-no-credentials-file-uses-yours = Нет файла учётных данных · используются личные

project-not-found-uses-yours = Не найден · используются личные

project-needs-no-key = Ключ не требуется

project-project-toml-holds-an-ai-088e0148 = Ключ ИИ для { $arg1 } в project.toml пропущен. Перенесите ключи в файл учётных данных. Если project.toml уже был закоммичен или передан другим, перевыпустите ключ у провайдера.

project-move-to-credentials-file = Перенести в файл учётных данных

project-isn-t-trusted-so-its = Папка «{ $arg1 }» не в доверенных, поэтому её ключи не используются. В этом окне Hikari AI использует ваши ключи.

project-a-key-from-this-machine = Переменные окружения или файл учётных данных проекта переопределяют ваш ключ в окнах этого проекта (переменные окружения имеют приоритет). Базовые URL, лимиты и переключатели остаются личными.

project-provider = Провайдер

project-environment-variable = Переменная окружения

project-credentials-entry = Запись в файле учётных данных

project-key-used = Используемый ключ

project-none = Нет

project-environment-variable-for = Переменная окружения для { $arg1 }

project-credentials-entry-for = Запись учётных данных для { $arg1 }

project-credentials-file = Файл учётных данных

project-git-ignores-it = { $arg1 } · игнорируется Git

project-not-created = { $arg1 } · не создан

project-create-credentials-file = Создать файл учётных данных

project-open-file = Открыть файл

project-show-in-folder = Показать в папке

project-creates-the-file-and-hikari = Создаёт файл и .hikari/.gitignore, чтобы исключить его и project.local.toml из Git. Ключи никогда не отправляются в Hikari AI или моделям.

project-hide-presence-while-this-project = Скрывать статус активности, пока открыт этот проект

project-use-this-project-s-text = Использовать текст этого проекта

project-in-this-project = В этом проекте

project-show-name = Отображаемое имя

project-an-empty-line-uses-yours = Оставьте пустым, чтобы использовать личные настройки. Пока папка не в доверенных, показывается ваш собственный статус.

project-what-shows-stays-yours-a = Настройки видимости остаются личными: проект не может раскрыть имена файлов или проектов.

project-keys-not-written = Не удалось сохранить ключи в { $arg1 }. Проверьте, что файл корректен, а его папка доступна для записи.
