project-settings-unreadable-kept-from-ai = 无法读取此项目的设置文件，因此其文件对 AI 保持隐藏：{ $path }

project-in-project-toml-looks-like = 已忽略 project.toml 中的 { $arg1 }，因为其内容疑似凭据。请将密钥放入 .hikari/credentials.toml 或环境变量中。

project-project-settings-e7549066 = 项目设置

project-could-not-be-read-so-335d3d13 = 无法读取 { $arg1 }，未应用其设置。

project-a-project-can-t-set = 项目不能覆盖 { $arg1 }，已忽略 project.toml 中的该值。

project-the-project-font-folder-can = 无法打开项目字体文件夹 { $arg1 }。

project-open-folder = 打开文件夹

project-is-not-a-folder = { $arg1 } 不是文件夹。

project-this-tab-now-uses-the = 此标签页现已使用项目 { $arg1 }。

project-this-project-has-its-own-5d10113c = 此项目包含专属的脚本、插件设置或 AI 密钥。信任“{ $arg1 }”即可使用它们。

project-this-project-has-its-own-b13f822f = 此项目包含专属的 AI 密钥。信任“{ $arg1 }”后即可使用；在此之前，Hikari AI 将使用你的个人密钥。

project-project-toml-holds-an-ai-0513fb6b = 已忽略 project.toml 中用于 { $arg1 } 的 AI 密钥。请将密钥放入不会被 Git 提交的 .hikari/credentials.toml。

project-project-settings-5b75c9c0 = 项目设置…

project-this-file-is-in-the = 此文件位于项目 { $arg1 } 中。

project-open-project = 打开项目

project-yours = 个人

project-uses-yours = 使用个人设置

project-set-in-this-project = 在此项目中设置

project-set-in-project-local-toml = 在 project.local.toml 中设置

project-project-a2805ad3 = 项目：{ $arg1 }

project-not-set = 未设置

project-use-yours = 使用个人设置

project-source-language = 源语言

project-detect = 自动检测

project-target-language = 目标语言

project-export-format = 导出格式

project-used-for-files-that-haven = 用于尚未导出过的文件。

project-overridden-in-this-project = 已在此项目中覆盖

project-saving-a-file-writes-the = 保存文件时，会将已启用的字段写入其 Script Info。

project-ask-before-changing-them-on = 保存时修改前先询问

project-this-project-has-its-own-7bac3c1b = 此项目包含专属的脚本或插件设置。信任“{ $arg1 }”即可运行它们。

project-trust-folder = 信任文件夹

project-trust-folder-ask = 信任文件夹…

project-trust-title = 信任此文件夹？

project-trust-question = 仅在确认 { $folder } 内文件来源可靠时才予以信任。

project-trust-runs = 模板和节点图中的 Lua 代码、项目脚本以及 Git 钩子和过滤器将以你的权限自动运行，不再提示。

project-trust-uses = 同时也会启用此项目的插件设置和 AI 密钥。

project-trust-wide = 此文件夹包含许多子文件夹。其中的所有内容（包括以后新增的文件）都将被一并信任。

project-trust-change-later = 你可以随时在“设置 › 常规 › 受信任的文件夹”中更改此设置。

project-from = 来自 { $arg1 }

project-from-the-credentials-file = 来自凭据文件

project-yours-project-not-trusted = 个人（项目未受信任）

project-no-credentials-file-uses-yours = 无凭据文件（使用个人设置）

project-not-found-uses-yours = 未找到（使用个人设置）

project-needs-no-key = 无需密钥

project-project-toml-holds-an-ai-088e0148 = 已忽略 project.toml 中用于 { $arg1 } 的 AI 密钥。请改用凭据文件存放密钥。若 project.toml 已被提交或分享，请在服务商处轮换该密钥。

project-move-to-credentials-file = 移至凭据文件

project-isn-t-trusted-so-its = “{ $arg1 }”未受信任，因此不会使用其密钥。Hikari AI 在此窗口中使用你的个人密钥。

project-a-key-from-this-machine = 在此项目的窗口内，环境变量或项目凭据文件会覆盖你的个人密钥（环境变量优先）。基础 URL、额度上限和开关设置仍沿用你的个人设置。

project-provider = 服务商

project-environment-variable = 环境变量

project-credentials-entry = 凭据条目

project-key-used = 当前使用的密钥

project-none = 无

project-environment-variable-for = { $arg1 } 的环境变量

project-credentials-entry-for = { $arg1 } 的凭据条目

project-credentials-file = 凭据文件

project-git-ignores-it = { $arg1 } · Git 已忽略

project-not-created = { $arg1 } · 尚未创建

project-create-credentials-file = 创建凭据文件

project-open-file = 打开文件

project-show-in-folder = 在文件夹中显示

project-creates-the-file-and-hikari = 创建该文件以及 .hikari/.gitignore，以确保凭据文件和 project.local.toml 不会被提交到 Git。密钥绝不会发送给 Hikari AI 或模型。

project-hide-presence-while-this-project = 打开此项目时隐藏在线状态

project-use-this-project-s-text = 使用此项目的文本

project-in-this-project = 在此项目中

project-show-name = 显示名称

project-an-empty-line-uses-yours = 留空则使用你的个人设置。信任此文件夹前，将显示你自己的在线状态。

project-what-shows-stays-yours-a = 可见性设置始终由你掌控：项目无法主动公开文件名或项目名。

project-keys-not-written = 无法将密钥保存到 { $arg1 }。请检查文件内容是否有效，以及所在文件夹是否为只读。
