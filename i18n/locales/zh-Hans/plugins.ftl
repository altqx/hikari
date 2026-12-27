plugins-the-file-is-not-a = 不是有效的插件包（应为包含 hikari-plugin.json 的 zip 压缩包）。

plugins-the-package-holds-a-link = 插件包包含符号链接，HikariSub 拒绝安装：{ $arg1 }

plugins-the-package-is-too-large = 插件包解压后超出限制（最多 { $arg1 } 个文件或 { $arg2 } MB）。

plugins-hikari-plugin-json-is-not = hikari-plugin.json 不是有效的 JSON：{ $arg1 }

plugins-hikari-plugin-json-repeats-the = hikari-plugin.json 在 { $arg2 } 处包含重复的 ID“{ $arg1 }”。

plugins-this-plugin-needs-hikari-api = 需要 Hikari API { $arg1 }，当前版本仅提供 { $arg2 }。请更新 HikariSub 后再安装。

plugins-hikari-plugin-json-fails-the = hikari-plugin.json 在 { $arg1 } 处不符合插件规范：{ $arg2 }

plugins-the-package-holds-a-file = 插件包包含不允许的文件名：{ $arg1 }

plugins-the-package-has-no-hikari = 插件包根目录缺少 hikari-plugin.json。

plugins-the-package-lacks-its-main = 插件包缺少主入口文件：{ $arg1 }。

plugins-the-package-breaks-the-media = 插件包违反媒体规则：{ $arg1 } { $arg2 }。

plugins-the-package-lacks-its-panel = 插件包缺少面板文件：{ $arg1 }。

plugins-imports-which-plugin-panels-can = { $arg1 } 导入了不允许的模块 { $arg2 }。

plugins-the-package-lacks-its-content = 插件包缺少内容文件：{ $arg1 }。

plugins-the-package-s-content-file = 无法读取内容文件 { $arg1 }：{ $arg2 }。

plugins-names-the-text-at-and = { $arg1 } 在 { $arg3 } 处引用了 { $arg2 }，但 i18n/en.json 中缺少该条目。

plugins-the-package-has-a-signature = 插件包带有签名，但清单中缺少用于验证的 publicKey。

plugins-plugins-json-in-the-user = 无法读取用户文件夹中的 plugins.json：{ $arg1 }

plugins-the-download-isn-t-the = 下载的文件与插件市场条目不匹配：{ $arg1 }。

plugins-the-package-is-signed-by = 插件包的签名公钥未列在清单中。

plugins-the-signature-doesn-t-match = 签名与插件包不匹配，文件可能已被篡改。

plugins-the-signature-s-trusted-comment = 签名的受信任注释在签名后被修改。

plugins-the-minisig-file-beside-the = 同目录的 .minisig 文件不是有效的 minisign 签名。

plugins-full-trust-it-may-show = 完全信任：可在 HikariSub 内显示自定义网页面板。

plugins-shows-its-own-panels-inside = 在 HikariSub 内显示自定义面板

plugins-read-and-edit-every-open = 读取并编辑所有已打开的字幕文件：{ $arg1 }

plugins-connect-to = 连接到 { $arg1 }：{ $arg2 }

plugins-read-git-repositories = 读取已打开的 Git 仓库（更改、分支、标签和历史记录）：{ $arg1 }

plugins-change-git-repositories = 修改已打开的 Git 仓库（暂存、提交、切换分支、贮藏、拉取和推送）。放弃更改或推送前 HikariSub 会询问确认：{ $arg1 }

plugins-use-git-sites = 使用你的 Git 托管账号读取拉取请求，并在每次经你批准后发表评论、审查、创建和合并；绝不接触你的令牌：{ $arg1 }

plugins-git-question = { $plugin } 请求执行此 Git 操作。“提交说明”、“标题”、“文本”、“贮藏”和“讨论串”中的内容来自该插件或其他用户。

plugins-git-allow = 允许这一次

plugins-git-deny = 不允许

plugins-set-text-in-your-discord = 设置你的 Discord 状态文本：{ $arg1 }

plugins-ask-you-for-a-folder-e5a4d263 = 向你请求一个可读写文件夹（{ $arg1 }）：{ $arg2 }

plugins-ask-you-for-a-folder-4e2cf5f0 = 向你请求一个只读文件夹（{ $arg1 }）：{ $arg2 }

plugins-the-marketplace-revoked-this-version = 插件市场已撤销此版本。请安装其他版本后再启用。

plugins-command = 命令：{ $arg1 }

plugins-panel = 面板：{ $arg1 }

plugins-hikarisub-couldn-t-finish = HikariSub 无法完成操作：{ $arg1 }

plugins-plugins-need-a-user-folder = 插件需要用户文件夹，但当前副本没有用户文件夹。

plugins-the-package-is-larger-than = 插件包大于 1 MiB，智能体无法安装。

plugins-hikarisub-can-t-read = HikariSub 无法读取 { $arg1 }。

plugins-there-is-no-user-folder = 没有可用于写入插件的用户文件夹。

plugins-that-is-not-a-plugin = 不是有效的插件 ID。

plugins-hikari-plugin-json-isn-t = hikari-plugin.json 无效：{ $arg1 }

plugins-hikarisub-can-t-write = HikariSub 无法写入 { $arg1 }。

plugins-plugins-are-not-available = 插件功能不可用。

plugins-the-package-changed-after-the = 插件包在批准后发生了变化，安装已取消。

plugins-the-plugin-changed-while-its = 下载更新期间插件状态发生了变化。

plugins-this-package-is-not-an = 此插件包是“{ $arg1 }”，不是“{ $arg2 }”的更新。

plugins-choose-a-plugin-package-first = 请先选择一个插件包。

plugins-plugins = 插件

plugins-turned-off-206b6f8c = 已停用

plugins-didn-t-start-1830168e = 未能启动

plugins-stopped-52e7f157 = 已停止

plugins-from-the-marketplace = 来自插件市场

plugins-ok = 正常

plugins-the-signing-key-changed-the = 签名公钥已从 { $arg1 } 变更为 { $arg2 }。仅在确认作者轮换了密钥时才安装。

plugins-this-package-isn-t-signed = 此插件包未签名，而已安装副本由公钥 { $arg1 } 签名。仅在信任来源时才安装。

plugins-unverified-source-signed-by-key = 来源未验证，由公钥 { $arg1 } 签名。后续更新必须使用同一密钥签名。

plugins-unverified-the-package-isn-t = 未验证：插件包未签名，无法验证作者身份。

plugins-plugin-not-installed = 未安装插件

plugins-install-plugin = 安装插件

plugins-can-t-be-installed-while = 插件更新关闭时无法安装“{ $arg1 }”。

plugins-the-link-came-from-the = HikariSub 会对照已签名索引验证插件市场链接，因此需先启用插件更新。

plugins-turn-on-plugin-updates = 开启插件更新

plugins-update-plugin = 更新插件

plugins-reinstall-plugin = 重新安装插件

plugins-downgrade-plugin = 降级插件

plugins-install-3654a168 = 安装“{ $arg1 }” { $arg2 }？

plugins-update-from-to = 将“{ $arg1 }”从 { $arg2 } 更新到 { $arg3 }？

plugins-reinstall = 重新安装“{ $arg1 }” { $arg2 }？

plugins-replace-with-the-older = 用较旧的 { $arg3 } 替换“{ $arg1 }” { $arg2 }？

plugins-it-asks-for-these-permissions = 请求的权限

plugins-it-asks-for-no-permissions = 除当前字幕文件外，不需要额外权限。

plugins-install-it-only-if-trusted = 仅在信任 { $arg1 } 时才安装。它可在 HikariSub 内显示自定义网页面板。

plugins-signed-by-and-checked-against = 由 { $arg1 } 签名，并已对照插件市场校验。

plugins-trust-and-install = 信任并安装

plugins-install-with-full-trust = 以完全信任安装

plugins-cancelling = 正在取消…

plugins-progress = 进度

plugins-the-plugin-hasn-t-stopped = 该插件仍在运行。现在停止将丢弃尚未应用的工作。

plugins-stop = 停止

plugins-cancel = 取消

plugins-every-plugin-can-read-and = 所有插件都可以读取和编辑当前文档，且整次修改合并为单个撤销步骤。

plugins-uninstall-keep-its-data = 卸载并保留数据

plugins-uninstall-and-remove-its-data = 卸载并删除数据

plugins-uninstall-65596b44 = 卸载

plugins-uninstall-plugin = 卸载插件

plugins-uninstall-75389a99 = 卸载“{ $arg1 }”？

plugins-it-has-saved-data-in = 已保存的数据位于用户文件夹中。如果打算以后重新安装，可以选择保留。

plugins-plugin-not-uninstalled = 未卸载插件

plugins-updates = 更新

plugins-disabled = 已停用

plugins-installed-4005b21d = 已安装

plugins-marketplace = 插件市场

plugins-check-for-updates = 检查更新

plugins-filter = 筛选

plugins-filter-plugins = 筛选插件

plugins-no-plugins-installed-install-one = 尚未安装插件。可从 .hikariplugin 文件安装。

plugins-no-plugin-matches-the-filter = 没有符合筛选条件的插件。

plugins-no-plugin-is-disabled = 没有已停用的插件。

plugins-every-plugin-is-up-to = 所有插件均已是最新版本。

plugins-checking-for-updates = 正在检查更新…

plugins-no-check-for-updates-yet = 尚未检查更新。

plugins-installed-plugins = 已安装的插件

plugins-unverified-signed-by-key = 未验证，由公钥 { $arg1 } 签名

plugins-unverified-unsigned = 未验证，未签名

plugins-full-trust = 完全信任

plugins-revoked = 已撤销

plugins-waits-for-you = { $arg1 } 正在等待你操作

plugins-by-hikarisub = HikariSub 官方

plugins-new = 新版

plugins-allowed-now = 当前已允许

plugins-it-asks-for-more-than-8839cfad = 请求的权限多于 { $arg1 }

plugins-changes-in = { $arg1 } 中的变更

plugins-keep = 保留 { $arg1 }

plugins-this-project-turns-plugins-on = 此项目覆盖了插件的启停状态或设置。

plugins-trust-this-folder-to-use = 信任此文件夹以应用项目配置

plugins-this-project-uses-which-isn = 此项目使用了 { $arg1 }，但尚未安装。

plugins-install-from-the-marketplace = 从插件市场安装

plugins-search-plugins = 搜索插件

plugins-all-categories = 全部分类

plugins-category = 分类

plugins-loading-the-marketplace = 正在加载插件市场…

plugins-the-marketplace-lists-no-plugins = 插件市场暂未收录任何插件。

plugins-no-plugin-matches-the-search = 没有符合搜索条件的插件。

plugins-try-again = 重试

plugins-marketplace-plugins = 插件市场中的插件

plugins-update = 更新

plugins-downloading-f881517a = 正在下载…

plugins-update-to = 更新到 { $arg1 }

plugins-install-ee473786 = 安装

plugins-it-needs-hikarisub-or-later = 需要 HikariSub { $arg1 } 或更高版本。请更新 HikariSub 后再安装。

plugins-nothing-beyond-the-basics-no = 仅访问当前文档；不访问网络、文件夹或其他文档。

plugins-what-s-new-in = { $arg1 } 新增内容

plugins-needs = 运行要求

plugins-hikarisub-or-later = HikariSub { $arg1 } 或更高版本

plugins-licence = 许可证

plugins-updated = 更新时间

plugins-source = 来源

plugins-is-in-the-marketplace-signed = 插件市场中已收录“{ $arg1 }”且签名公钥一致。切换到插件市场版本即可获得自动更新。

plugins-not-now = 暂不

plugins-move-to-the-marketplace = 切换到插件市场版本

plugins-the-marketplace-revoked-version-so = 插件市场已撤销版本 { $arg1 }，HikariSub 已将其停用：{ $arg2 }

plugins-install-cdc12bbe = 安装 { $arg1 }

plugins-asks-for-more-than-does = { $arg1 } 请求的权限多于 { $arg2 }，需要你批准。

plugins-review = 审查…

plugins-roll-back-to = 回退到 { $arg1 }

plugins-plugin-not-rolled-back = 未回退插件

plugins-on = 开

plugins-off = 关

plugins-plugin-not-changed = 未更改插件

plugins-install-updates-automatically = 自动安装更新

plugins-trust-tool-marks-from = 信任来自 { $arg1 } 的工具标记

plugins-its-tools-that-only-read = 仅执行读取的工具将直接运行，不再提示；在此之前，每个工具都需要先经你批准。

plugins-it-didn-t-start = 未能启动。

plugins-sandbox-not-applied = 未启动：HikariSub 无法在此电脑上为其启用沙盒（{ $arg1 }）。

plugins-a-program-didn-t-start = { $arg1 } 的某个外部程序未能启动。

plugins-its-program-wasn-t-started = 外部程序未启动：HikariSub 无法在此电脑上为其启用沙盒（{ $arg1 }）。

plugins-plugins-run-without-a-complete = 在此系统上，插件在未启用完整沙盒的环境下运行：{ $arg1 }

plugins-it-stopped = 已停止。

plugins-start-again = 重新启动

plugins-copy-0be4419c = 复制

plugins-permissions = 权限

plugins-hikarisub-keeps-it-to-these = HikariSub 会强制限制为以上权限，但此系统不支持操作系统级沙盒。

plugins-remembered-folders = 已记住的文件夹

plugins-remembered-folder = { $arg1 }：{ $arg2 }

# A plugin's background job: the plugin's name, then what the job does
plugins-text-c31e6138 = { $arg1 }：{ $arg2 }

plugins-forget = 忘记

plugins-asks-again-the-next-time = 下次 { $arg1 } 需要访问此文件夹时会重新询问

plugins-marks = 标记

plugins-clear-marks = 清除标记

plugins-removes-s-marks-from-the = 从 { $arg2 } 的字幕列表中移除 { $arg1 } 的标记

plugins-what-it-adds = 提供的内容

plugins-settings = 设置

plugins-open-in-settings = 在“设置”中打开…

plugins-update-from-file = 从文件更新…

plugins-open-data-folder = 打开数据文件夹

plugins-open-plugins-folder = 打开插件文件夹

plugins-uninstall-3361dfee = 卸载…

plugins-install-from-file = 从文件安装…

plugins-marks-line-s-in = 在 { $arg1 } 中标记了 { $count } 行

plugins-check-for-plugin-updates = 检查插件更新

plugins-at-start-and-once-a = 启动时和每天检查一次。仅下载完整索引，不会发送你的已安装插件列表。

plugins-only-for-marketplace-plugins-once = 仅适用于插件市场插件，空闲时更新。需要新权限的更新会等待你批准。

plugins-close = 关闭

plugins-also-in-settings-updates-and = 也可在“设置 › 更新与隐私”中调整

plugins-choose-a-plugin-package = 选择插件包

plugins-hikarisub-plugins-hikariplugin = HikariSub 插件（*.hikariplugin）

plugins-the-plugin-isn-t-installed = 该插件未安装、已停用，或不再提供此命令

plugins-it-stopped-unexpectedly = 插件意外停止。

plugins-it-was-force-stopped = 插件已被强制停止。

plugins-can-t-start = 无法启动：{ $arg1 }

plugins-its-nodes-can-t-run = 其节点无法运行：{ $arg1 }

# $arg1: a node's id. $arg2: its code file in the plugin's folder. Shown inside "Its nodes can’t run: …".
plugins-node-code-unreadable = 节点“{ $arg1 }”：无法读取 { $arg2 }

# $arg1: a node's id. $arg2: its code file in the plugin's folder. Shown inside "Its nodes can’t run: …".
plugins-node-code-too-large = 节点“{ $arg1 }”：{ $arg2 } 超过 1 MiB

plugins-the-plugin-didn-t-start = 插件未能启动。

plugins-failed = “{ $arg1 }”执行失败。

plugins-its-handler-failed = 其 { $arg1 } 处理程序失败：{ $arg2 }

plugins-the-plugin-stopped-unexpectedly-its = 插件意外停止，下次执行命令时会自动重启。

plugins-force-stopped = 已强制停止。

plugins-the-plugin-isn-t-running = 插件未在运行。

plugins-from = { $arg1 }，来自 { $arg2 }

plugins-about = 关于 { $arg1 }

plugins-rolled-back-to = { $arg1 } 已回退到 { $arg2 }

plugins-automatic-updates-skip-the-version = 自动更新将跳过你回退前的那个版本。

plugins-undo = 撤销

plugins-turned-off-104fb34a = 已停用 { $arg1 }

plugins-the-marketplace-revoked-version = 插件市场已撤销版本 { $arg1 }：{ $arg2 }。

plugins-show = 显示

plugins-hikarisub-closed-while-s-panel = 上次关闭 HikariSub 时 { $arg1 } 的面板正处于打开状态。

plugins-loading-the-panel = 正在加载面板…

plugins-the-panel-couldn-t-load = 无法加载面板。

plugins-its-panels-stay-closed-until = 在你选择“重新加载”前，其面板将保持关闭。

plugins-load-again = 重新加载

plugins-isn-t-installed = 未安装 { $arg1 }。

plugins-its-plugin = 所属插件

plugins-is-turned-off = { $arg1 } 已停用。

plugins-is-turned-off-by-this-project = 当前项目已停用 { $arg1 }。

plugins-didn-t-start-6ba6a093 = { $arg1 } 未能启动。

plugins-stopped-a051c57e = { $arg1 } 已停止。

plugins-the-layout-keeps-this-place = 当前布局为面板“{ $arg1 }”保留了此位置。

plugins-open-plugins = 打开插件管理…

plugins-turn-on = 启用

plugins-details = 详情

plugins-the-marketplace-s-list-isn = 已忽略插件市场索引：未使用插件市场公钥签名。

plugins-the-marketplace-s-signature-belongs = 已忽略插件市场索引：签名属于其他文件。

plugins-the-marketplace-sent-an-older = 已忽略插件市场索引：版本旧于本地缓存。

plugins-couldn-t-read-the-marketplace = 无法读取插件市场列表：{ $arg1 }

plugins-hikarisub-couldn-t-reach-the = HikariSub 无法连接到插件市场：{ $arg1 }

plugins-isn-t-in-the-marketplace = 适用于此版本 HikariSub 的插件市场中未找到“{ $arg1 }”。

plugins-the-marketplace-lists-a-download = 已拒绝下载：下载地址超出插件市场域名范围。

plugins-couldn-t-download-the-plugin = 无法下载插件：{ $arg1 }

plugins-asks-for-a-folder-to-308d051e = { $arg1 } 请求读取和写入文件夹：{ $arg2 }

plugins-asks-for-a-folder-to-b7bd0b0f = { $arg1 } 请求读取文件夹：{ $arg2 }

plugins-remember-this-folder-for = 为 { $arg1 } 记住此文件夹

plugins-choose-folder = 选择文件夹…

plugins-save-a-file = { $arg1 }：保存文件

plugins-choose-a-file = { $arg1 }：选择文件

plugins-all-files = 所有文件（*）

plugins-hikarisub-closed-while-its-panel = 上次关闭 HikariSub 时其面板正处于打开状态，因此在你选择“重新加载”前，其面板将保持关闭。

plugins-its-panel-couldn-t-load = 面板“{ $arg1 }”无法加载：{ $arg2 }

plugins-works-in-the-background-while = 在 HikariSub 打开期间于后台运行：{ $arg1 }

# A plugin's command or event has run for more than 10 seconds
plugins-is-still-working = { $arg1 } 仍在运行

plugins-a-timer = 定时器

plugins-suggestions = 建议

plugins-starting = 正在启动

plugins-the-plugin-is-stopped-start = 插件已停止。请在详情面板中重新启动。

plugins-has-too-much-to-do = 插件正忙，请稍后再试。

plugins-runs-programs-that-come-with-253dd197 = 运行自带的外部程序：{ $arg1 }

plugins-runs-programs-that-come-with-0586728c = 运行自带的外部程序：{ $arg1 }：{ $arg2 }

plugins-connects-to-the-internet = 连接互联网

plugins-can-read-your-files = 读取你的文件

plugins-hikari-plugin-json-names-the = hikari-plugin.json 在 { $arg2 } 处引用了未声明的命令“{ $arg1 }”。

plugins-hikari-plugin-json-binds-twice = hikari-plugin.json 在 { $arg2 } 处重复绑定了 { $arg1 }。

plugins-status-bar-item = 状态栏项：{ $arg1 }

plugins-shortcut-for = 快捷键：{ $arg1 }（用于 { $arg2 }）

plugins-is-taken-by = { $arg1 } 已被 { $arg2 } 占用

plugins-needs-an-open-file = 需要已打开的文件

plugins-works-only-without-an-open-076acc74 = 仅在未打开文件时可用

plugins-needs-a-selection = 需要先选择字幕行

plugins-works-only-without-a-selection = 仅在未选择字幕行时可用

plugins-needs-two-or-more-selected = 需要至少选择两行字幕

plugins-works-only-with-one-line = 仅在选择了 0 或 1 行时可用

plugins-needs-an-open-video = 需要已打开的视频

plugins-works-only-without-an-open-a9d41019 = 仅在未打开视频时可用

plugins-needs-open-audio = 需要已打开的音频

plugins-works-only-without-open-audio = 仅在未打开音频时可用

plugins-needs-a-karaoke-line = 需要卡拉OK 行

plugins-works-only-on-a-line = 仅适用于非卡拉OK 行

plugins-needs-translation-mode = 需要处于翻译模式

plugins-works-only-outside-translation-mode = 仅在非翻译模式下可用

plugins-the-package-lacks-its-program = 插件包缺少适用于此电脑的外部程序（{ $arg1 }）。

plugins-downloads-from = 从 { $arg2 } 下载 { $arg1 }（{ $arg3 }）

plugins-not-available-for-this-computer = 不适用于此电脑

plugins-programs = 外部程序

plugins-isn-t-available-for-this = { $arg1 } 不适用于此电脑

plugins-isn-t-downloaded = { $arg1 } 尚未下载

plugins-downloading-4aa09d1c = 正在下载 { $arg1 }…

plugins-download-now = 立即下载

plugins-downloads-the-programs-needs = 下载 { $arg1 } 所需的外部程序

plugins-its-programs-aren-t-downloaded = 其外部程序尚未下载：“允许插件连接互联网”已关闭。

plugins-couldn-t-be-downloaded = 无法下载 { $arg1 }：{ $arg2 }

plugins-it-isn-t-the-file = 与插件指定的文件不匹配。

plugins-it-couldn-t-be-unpacked = 无法解压（{ $arg1 }）。

plugins-it-doesn-t-hold = 不包含 { $arg1 }。

plugins-it-couldn-t-be-kept = 无法保存。

plugins-the-plugin-is-the-program = 此插件即外部程序 { $arg1 }，不适用于此电脑。

plugins-offers-mcp-servers-in-settings = 在“设置 › AI”中提供 MCP 服务器（默认关闭，需手动启用）：{ $arg1 }

plugins-text-71d2fba9 = { $arg1 }（{ $arg2 }）

plugins-the-plugin-isn-t-on = 插件未启用。

plugins-colour-theme = 配色主题：{ $arg1 }

plugins-icon-theme = 图标主题：{ $arg1 }

plugins-a-theme-can-t-be = 无法使用主题：{ $arg1 }

plugins-it-asks-for-more-than-f7459256 = 请求新权限，等待你审查。

# The badge on a plugin run from a folder while its author works on it
plugins-dev = 开发

plugins-dev-plugin-runs-from = 开发插件，运行自 { $arg1 }

plugins-load-dev-plugin = 加载开发插件

plugins-reload-dev-plugin = 重新加载开发插件

plugins-load-from-its-folder = 从文件夹加载“{ $arg1 }” { $arg2 }？

plugins-reload-from-its-folder = 从文件夹重新加载“{ $arg1 }” { $arg2 }？

plugins-it-asks-for-more-than-29bb32b3 = 请求新权限

plugins-a-dev-plugin-runs-from = 从 { $arg1 } 以未签名方式运行，并在文件更改时自动重载。数据、设置和文件夹与已安装副本相互独立。

plugins-unload-and-remove-its-data = 卸载并删除数据

plugins-unload-dev-plugin = 卸载开发插件

plugins-unload-a440ee98 = 卸载“{ $arg1 }”？

plugins-the-installed-runs-again = 已安装的 { $arg1 } 将恢复运行。

plugins-its-folder-stays-as-it = 其文件夹内容将保持不变。

plugins-unload-b54e1656 = 卸载

plugins-plugin-not-unloaded = 未卸载插件

plugins-install-dev-plugin = 加载开发插件…

plugins-its-files-changed-but-hikarisub = 文件已更改但包含错误，已继续运行上一个可用版本：{ $arg1 }

plugins-its-files-changed-and-ask = 文件已更改并请求新权限，等待你批准。

plugins-the-installed-is-overridden-by = 开发插件已覆盖已安装的 { $arg1 }，卸载后将恢复。

plugins-choose-a-plugin-folder = 选择插件文件夹

plugins-unload-85f14665 = 卸载…

plugins-its-manifest-now-says-the = 清单 ID 已更改为“{ $arg1 }”。请卸载后重新加载该文件夹。

plugins-stopped-020af7ed = { $arg1 } 已停止：{ $arg2 }

plugins-theme-gone = 来自 { $plugin } 的“{ $theme }”已不可用，已切换为 { $instead }。

plugins-icon-theme-gone = 来自 { $plugin } 的图标“{ $theme }”已不可用，已恢复 HikariSub 默认图标。

plugins-save-a-copy-as-a = 另存为独立主题插件…

plugins-choose-where-to-save-the = 选择主题插件保存位置

# disambiguation: a theme plugin saved from a theme
plugins-copy-192718eb = { $arg1 } 副本

plugins-can-t-write-the-theme = 无法将主题插件写入 { $arg1 }。

plugins-takes-text = “{ $arg1 }”需要传入文本

plugins-no-system-keychain-to-keep = 没有可用的系统钥匙串来保存它

plugins-couldn-t-keep-in-the = 无法将“{ $arg1 }”保存到系统钥匙串

plugins-webview-needs-x11 = 此面板需要 X11

plugins-webview-restart-xwayland = 在 XWayland 下重启

plugins-webview-disabled-almalinux9 = AlmaLinux 9 上已禁用网页视图面板。

plugins-settings-ellipsis = 设置…

plugins-built-in-since = 自 { $version } 起内置

plugins-node-plugin-turned-off = 插件 { $name }（{ $id }）已停用

plugins-made-for-an-older-hikarisub = 面向旧版 HikariSub 构建，与当前版本不兼容。请安装更新版本。

plugins-sync-pending-heading = 等待批准（已同步）（{ $count }）

plugins-sync-pending-subtitle = 安装已同步的插件前，请先在此电脑上验证签名并批准权限。

plugins-sync-approve-install = 审查并安装…

plugins-sync-approving = 正在验证…

plugins-sync-skip = 跳过

plugins-sync-source-marketplace = 来源：插件市场（{ $origin }）

plugins-sync-source-marketplace-author = 来源：插件市场 · { $author }

plugins-sync-permissions-label = 请求的权限：{ $permissions }

plugins-sync-permissions-none = 未请求额外权限

plugins-sync-permissions-unverified = 尚未加载插件市场索引；安装前将核验权限

plugins-sync-revoked-in-marketplace = 已在插件市场中被撤销，无法安装

plugins-sync-not-in-marketplace = 未在已签名的插件市场索引中找到

plugins-sync-remote-file-heading = 来自其他设备（从文件安装）

plugins-sync-remote-file-subtitle = 从本地文件安装；仅作记录，不会自动同步。请通过“从文件安装…”手动添加。

plugins-sync-local-file-note = 从本地文件安装；仅作记录，不会跨设备同步。

plugins-sync-marketplace-unavailable = 插件市场不可用，无法验证此已同步插件。

plugins-sync-install-approved = 已安装同步插件“{ $name }”。
