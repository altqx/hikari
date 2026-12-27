plugins-the-file-is-not-a = 不是有效的外掛封裝檔（應為包含 hikari-plugin.json 的 zip 檔案）。

plugins-the-package-holds-a-link = 封裝檔包含符號連結，HikariSub 不會安裝：{ $arg1 }

plugins-the-package-is-too-large = 封裝檔解壓縮後超過 { $arg1 } 個檔案或 { $arg2 } MB 的上限。

plugins-hikari-plugin-json-is-not = hikari-plugin.json 不是有效的 JSON：{ $arg1 }

plugins-hikari-plugin-json-repeats-the = hikari-plugin.json 在 { $arg2 } 處重複定義了 id「{ $arg1 }」。

plugins-this-plugin-needs-hikari-api = 需要 Hikari API { $arg1 }，但目前版本僅提供 { $arg2 }。請更新 HikariSub 後再安裝。

plugins-hikari-plugin-json-fails-the = hikari-plugin.json 在 { $arg1 } 處不符合外掛結構描述：{ $arg2 }

plugins-the-package-holds-a-file = 封裝檔包含不允許的檔案名稱：{ $arg1 }

plugins-the-package-has-no-hikari = 封裝檔缺少頂層的 hikari-plugin.json。

plugins-the-package-lacks-its-main = 封裝檔缺少主程式檔案：{ $arg1 }。

plugins-the-package-breaks-the-media = 封裝檔違反媒體規則：{ $arg1 } { $arg2 }。

plugins-the-package-lacks-its-panel = 封裝檔缺少面板檔案：{ $arg1 }。

plugins-imports-which-plugin-panels-can = { $arg1 } 匯入了不允許的模組 { $arg2 }。

plugins-the-package-lacks-its-content = 封裝檔缺少內容檔案：{ $arg1 }。

plugins-the-package-s-content-file = 無法讀取內容檔案 { $arg1 }：{ $arg2 }。

plugins-names-the-text-at-and = { $arg1 } 在 { $arg3 } 處引用了 { $arg2 }，但 i18n/en.json 中找不到該項目。

plugins-the-package-has-a-signature = 封裝檔已簽署，但資訊清單中缺少可用來驗證的 publicKey。

plugins-plugins-json-in-the-user = 無法讀取使用者資料夾中的 plugins.json：{ $arg1 }

plugins-the-download-isn-t-the = 下載的檔案與外掛市集清單不符：{ $arg1 }。

plugins-the-package-is-signed-by = 封裝檔的簽署金鑰未列於其資訊清單中。

plugins-the-signature-doesn-t-match = 簽章與封裝檔不符，檔案可能已遭竄改。

plugins-the-signature-s-trusted-comment = 簽章的受信任註解在簽署後遭到修改。

plugins-the-minisig-file-beside-the = 同目錄下的 .minisig 檔案不是有效的 minisign 簽章。

plugins-full-trust-it-may-show = 完全信任：可在 HikariSub 內部顯示自訂網頁面板。

plugins-shows-its-own-panels-inside = 在 HikariSub 內部顯示自訂面板

plugins-read-and-edit-every-open = 讀取並編輯所有已開啟的字幕檔案：{ $arg1 }

plugins-connect-to = 連線至 { $arg1 }：{ $arg2 }

plugins-read-git-repositories = 讀取已開啟的 Git 存放庫（變更、分支、標籤與歷程記錄）：{ $arg1 }

plugins-change-git-repositories = 修改已開啟的 Git 存放庫（暫存、提交、切換分支、儲藏、提取與推送）。捨棄或推送前 HikariSub 會先詢問：{ $arg1 }

plugins-use-git-sites = 使用您的 Git 託管帳戶讀取提取要求，並在每次經您同意後留言、審查、建立與合併。絕不會接觸您的權杖：{ $arg1 }

plugins-git-question = { $plugin } 要求執行此 Git 動作。「訊息」、「標題」、「文字」、「儲藏」與「討論串」中的內容來自該外掛程式或其他使用者。

plugins-git-allow = 僅此次允許

plugins-git-deny = 不允許

plugins-set-text-in-your-discord = 設定 Discord 狀態文字：{ $arg1 }

plugins-ask-you-for-a-folder-e5a4d263 = 請求存取資料夾以進行讀寫，{ $arg1 }：{ $arg2 }

plugins-ask-you-for-a-folder-4e2cf5f0 = 請求存取資料夾以進行讀取，{ $arg1 }：{ $arg2 }

plugins-the-marketplace-revoked-this-version = 外掛市集已撤銷此版本，請安裝其他版本才能啟用。

plugins-command = 命令：{ $arg1 }

plugins-panel = 面板：{ $arg1 }

plugins-hikarisub-couldn-t-finish = HikariSub 無法完成操作：{ $arg1 }

plugins-plugins-need-a-user-folder = 外掛程式需要使用者資料夾，但此版本未設定使用者資料夾。

plugins-the-package-is-larger-than = 封裝檔超過 1 MiB，代理程式無法自動安裝。

plugins-hikarisub-can-t-read = HikariSub 無法讀取 { $arg1 }。

plugins-there-is-no-user-folder = 沒有可寫入外掛程式的使用者資料夾。

plugins-that-is-not-a-plugin = 不是有效的外掛 ID。

plugins-hikari-plugin-json-isn-t = hikari-plugin.json 無效：{ $arg1 }

plugins-hikarisub-can-t-write = HikariSub 無法寫入 { $arg1 }。

plugins-plugins-are-not-available = 目前無法使用外掛程式。

plugins-the-package-changed-after-the = 封裝檔在核准後已變更，安裝已取消。

plugins-the-plugin-changed-while-its = 下載更新期間外掛程式已變更。

plugins-this-package-is-not-an = 此封裝檔是「{ $arg1 }」，並非「{ $arg2 }」的更新。

plugins-choose-a-plugin-package-first = 請先選擇外掛封裝檔。

plugins-plugins = 外掛程式

plugins-turned-off-206b6f8c = 已停用

plugins-didn-t-start-1830168e = 未啟動

plugins-stopped-52e7f157 = 已停止

plugins-from-the-marketplace = 來自外掛市集

plugins-ok = 確定

plugins-the-signing-key-changed-the = 簽署金鑰已從 { $arg1 } 變更為 { $arg2 }。請僅在確認作者已輪替金鑰時才安裝。

plugins-this-package-isn-t-signed = 此封裝檔未簽署，但已安裝的版本是由金鑰 { $arg1 } 簽署。請僅在信任來源時才安裝。

plugins-unverified-source-signed-by-key = 來源未驗證，由金鑰 { $arg1 } 簽署。後續更新必須使用同一把金鑰簽署。

plugins-unverified-the-package-isn-t = 未驗證：封裝檔未簽署，無法驗證作者身分。

plugins-plugin-not-installed = 未安裝外掛程式

plugins-install-plugin = 安裝外掛程式

plugins-can-t-be-installed-while = 停用外掛更新時無法安裝「{ $arg1 }」。

plugins-the-link-came-from-the = HikariSub 會透過已簽署的索引驗證市集連結，因此必須先啟用外掛更新。

plugins-turn-on-plugin-updates = 啟用外掛更新

plugins-update-plugin = 更新外掛程式

plugins-reinstall-plugin = 重新安裝外掛程式

plugins-downgrade-plugin = 降級外掛程式

plugins-install-3654a168 = 要安裝「{ $arg1 }」{ $arg2 } 嗎？

plugins-update-from-to = 要將「{ $arg1 }」從 { $arg2 } 更新至 { $arg3 } 嗎？

plugins-reinstall = 要重新安裝「{ $arg1 }」{ $arg2 } 嗎？

plugins-replace-with-the-older = 要將「{ $arg1 }」{ $arg2 } 取代為較舊的 { $arg3 } 嗎？

plugins-it-asks-for-these-permissions = 要求的權限

plugins-it-asks-for-no-permissions = 除了目前的字幕檔案外，不要求任何額外權限。

plugins-install-it-only-if-trusted = 請僅在信任 { $arg1 } 時安裝，它可在 HikariSub 內部顯示自訂網頁面板。

plugins-signed-by-and-checked-against = 由 { $arg1 } 簽署，並已透過外掛市集驗證。

plugins-trust-and-install = 信任並安裝

plugins-install-with-full-trust = 以完全信任模式安裝

plugins-cancelling = 正在取消…

plugins-progress = 進度

plugins-the-plugin-hasn-t-stopped = 此外掛程式仍在執行中。立即停止將捨棄尚未套用的工作。

plugins-stop = 停止

plugins-cancel = 取消

plugins-every-plugin-can-read-and = 所有外掛程式皆可在單一復原步驟中讀取並編輯目前文件。

plugins-uninstall-keep-its-data = 解除安裝並保留資料

plugins-uninstall-and-remove-its-data = 解除安裝並移除資料

plugins-uninstall-65596b44 = 解除安裝

plugins-uninstall-plugin = 解除安裝外掛程式

plugins-uninstall-75389a99 = 要解除安裝「{ $arg1 }」嗎？

plugins-it-has-saved-data-in = 已儲存的資料位於使用者資料夾中。若日後打算重新安裝，可選擇保留。

plugins-plugin-not-uninstalled = 未解除安裝外掛程式

plugins-updates = 更新

plugins-disabled = 已停用

plugins-installed-4005b21d = 已安裝

plugins-marketplace = 外掛市集

plugins-check-for-updates = 檢查更新

plugins-filter = 篩選

plugins-filter-plugins = 篩選外掛程式

plugins-no-plugins-installed-install-one = 尚未安裝任何外掛程式，可從 .hikariplugin 檔案安裝。

plugins-no-plugin-matches-the-filter = 找不到符合篩選條件的外掛程式。

plugins-no-plugin-is-disabled = 沒有已停用的外掛程式。

plugins-every-plugin-is-up-to = 所有外掛程式皆為最新版本。

plugins-checking-for-updates = 正在檢查更新…

plugins-no-check-for-updates-yet = 尚未檢查更新。

plugins-installed-plugins = 已安裝的外掛程式

plugins-unverified-signed-by-key = 未驗證，由金鑰 { $arg1 } 簽署

plugins-unverified-unsigned = 未驗證，未簽署

plugins-full-trust = 完全信任

plugins-revoked = 已撤銷

plugins-waits-for-you = { $arg1 } 正在等候您的操作

plugins-by-hikarisub = 由 HikariSub 提供

plugins-new = 新增

plugins-allowed-now = 目前已允許

plugins-it-asks-for-more-than-8839cfad = 要求的權限多於 { $arg1 }

plugins-changes-in = { $arg1 } 的變更

plugins-keep = 保留 { $arg1 }

plugins-this-project-turns-plugins-on = 此專案覆寫了外掛程式的啟用狀態或設定。

plugins-trust-this-folder-to-use = 信任此資料夾即可套用

plugins-this-project-uses-which-isn = 此專案使用了尚未安裝的 { $arg1 }。

plugins-install-from-the-marketplace = 從外掛市集安裝

plugins-search-plugins = 搜尋外掛程式

plugins-all-categories = 所有分類

plugins-category = 分類

plugins-loading-the-marketplace = 正在載入外掛市集…

plugins-the-marketplace-lists-no-plugins = 外掛市集目前沒有列出任何外掛程式。

plugins-no-plugin-matches-the-search = 找不到符合搜尋條件的外掛程式。

plugins-try-again = 重試

plugins-marketplace-plugins = 市集外掛程式

plugins-update = 更新

plugins-downloading-f881517a = 下載中…

plugins-update-to = 更新至 { $arg1 }

plugins-install-ee473786 = 安裝

plugins-it-needs-hikarisub-or-later = 需要 HikariSub { $arg1 } 或更新版本。請更新 HikariSub 後再安裝。

plugins-nothing-beyond-the-basics-no = 僅限目前文件；無網路、資料夾或其他文件的存取權限。

plugins-what-s-new-in = { $arg1 } 的更新內容

plugins-needs = 系統需求

plugins-hikarisub-or-later = HikariSub { $arg1 } 或更新版本

plugins-licence = 授權條款

plugins-updated = 更新日期

plugins-source = 來源

plugins-is-in-the-marketplace-signed = 「{ $arg1 }」已上架至外掛市集且簽署金鑰相同。切換至市集版本即可接收自動更新。

plugins-not-now = 稍後再說

plugins-move-to-the-marketplace = 切換至外掛市集

plugins-the-marketplace-revoked-version-so = 外掛市集已撤銷版本 { $arg1 }，HikariSub 已將其停用：{ $arg2 }

plugins-install-cdc12bbe = 安裝 { $arg1 }

plugins-asks-for-more-than-does = { $arg1 } 要求的權限多於 { $arg2 }，需要您先核准。

plugins-review = 檢視…

plugins-roll-back-to = 回復至 { $arg1 }

plugins-plugin-not-rolled-back = 未回復外掛程式版本

plugins-on = 開啟

plugins-off = 關閉

plugins-plugin-not-changed = 外掛程式狀態未變更

plugins-install-updates-automatically = 自動安裝更新

plugins-trust-tool-marks-from = 信任來自 { $arg1 } 的工具標記

plugins-its-tools-that-only-read = 唯讀工具會直接執行而不再詢問；在此之前，每次呼叫工具都會先徵求您的同意。

plugins-it-didn-t-start = 未能啟動。

plugins-sandbox-not-applied = 未啟動：HikariSub 無法在此電腦上為其套用沙箱保護（{ $arg1 }）。

plugins-a-program-didn-t-start = { $arg1 } 的外部程式未能啟動。

plugins-its-program-wasn-t-started = 未啟動外部程式：HikariSub 無法在此電腦上為其套用沙箱保護（{ $arg1 }）。

plugins-plugins-run-without-a-complete = 在此系統上外掛程式無法在完整沙箱中執行：{ $arg1 }

plugins-it-stopped = 已停止執行。

plugins-start-again = 重新啟動

plugins-copy-0be4419c = 複製

plugins-permissions = 權限

plugins-hikarisub-keeps-it-to-these = 即使此系統無法使用作業系統層級的沙箱，HikariSub 仍會強制限制這些權限。

plugins-remembered-folders = 已記住的資料夾

plugins-remembered-folder = { $arg1 }：{ $arg2 }

# A plugin's background job: the plugin's name, then what the job does
plugins-text-c31e6138 = { $arg1 }：{ $arg2 }

plugins-forget = 忘記

plugins-asks-again-the-next-time = { $arg1 } 下次需要此資料夾時將再次詢問

plugins-marks = 標記

plugins-clear-marks = 清除標記

plugins-removes-s-marks-from-the = 從 { $arg2 } 的字幕清單中移除 { $arg1 } 的標記

plugins-what-it-adds = 新增項目

plugins-settings = 設定

plugins-open-in-settings = 在設定中開啟…

plugins-update-from-file = 從檔案更新…

plugins-open-data-folder = 開啟資料資料夾

plugins-open-plugins-folder = 開啟外掛資料夾

plugins-uninstall-3361dfee = 解除安裝…

plugins-install-from-file = 從檔案安裝…

plugins-marks-line-s-in = 在 { $arg1 } 中標記了 { $count } 列

plugins-check-for-plugin-updates = 檢查外掛程式更新

plugins-at-start-and-once-a = 於啟動時及每日檢查一次。會下載完整索引，不會傳送您已安裝的外掛清單。

plugins-only-for-marketplace-plugins-once = 僅適用於市集外掛程式，於閒置時更新。要求新權限的更新會等候您核准。

plugins-close = 關閉

plugins-also-in-settings-updates-and = 也可在「設定 › 更新與隱私權」調整

plugins-choose-a-plugin-package = 選擇外掛封裝檔

plugins-hikarisub-plugins-hikariplugin = HikariSub 外掛程式（*.hikariplugin）

plugins-the-plugin-isn-t-installed = 此外掛程式尚未安裝、已停用，或不再提供此命令

plugins-it-stopped-unexpectedly = 發生未預期的中止。

plugins-it-was-force-stopped = 已被強制停止。

plugins-can-t-start = 無法啟動：{ $arg1 }

plugins-its-nodes-can-t-run = 其節點無法執行：{ $arg1 }

# $arg1: a node's id. $arg2: its code file in the plugin's folder. Shown inside "Its nodes can’t run: …".
plugins-node-code-unreadable = 節點「{ $arg1 }」：無法讀取 { $arg2 }

# $arg1: a node's id. $arg2: its code file in the plugin's folder. Shown inside "Its nodes can’t run: …".
plugins-node-code-too-large = 節點「{ $arg1 }」：{ $arg2 } 超過 1 MiB

plugins-the-plugin-didn-t-start = 外掛程式未能啟動。

plugins-failed = 「{ $arg1 }」執行失敗。

plugins-its-handler-failed = 其 { $arg1 } 處理常式失敗：{ $arg2 }

plugins-the-plugin-stopped-unexpectedly-its = 外掛程式發生未預期的中止，下次執行命令時將自動重新啟動。

plugins-force-stopped = 已強制停止。

plugins-the-plugin-isn-t-running = 外掛程式目前未執行。

plugins-from = { $arg1 }，來自 { $arg2 }

plugins-about = 關於 { $arg1 }

plugins-rolled-back-to = 已將 { $arg1 } 回復至 { $arg2 }

plugins-automatic-updates-skip-the-version = 自動更新將會略過您剛剛回復掉的版本。

plugins-undo = 復原

plugins-turned-off-104fb34a = 已停用 { $arg1 }

plugins-the-marketplace-revoked-version = 外掛市集已撤銷版本 { $arg1 }：{ $arg2 }。

plugins-show = 顯示

plugins-hikarisub-closed-while-s-panel = { $arg1 } 的面板開啟期間 HikariSub 意外關閉。

plugins-loading-the-panel = 正在載入面板…

plugins-the-panel-couldn-t-load = 無法載入面板。

plugins-its-panels-stay-closed-until = 在您選擇「重新載入」之前，其面板會維持關閉狀態。

plugins-load-again = 重新載入

plugins-isn-t-installed = 未安裝 { $arg1 }。

plugins-its-plugin = 所屬外掛程式

plugins-is-turned-off = { $arg1 } 已停用。

plugins-is-turned-off-by-this-project = { $arg1 } 已被此專案停用。

plugins-didn-t-start-6ba6a093 = { $arg1 } 未能啟動。

plugins-stopped-a051c57e = { $arg1 } 已停止。

plugins-the-layout-keeps-this-place = 版面配置已為其面板「{ $arg1 }」保留此位置。

plugins-open-plugins = 開啟外掛程式…

plugins-turn-on = 啟用

plugins-details = 詳細資訊

plugins-the-marketplace-s-list-isn = 已忽略市集索引：並非由外掛市集金鑰簽署。

plugins-the-marketplace-s-signature-belongs = 已忽略市集索引：簽章屬於其他檔案。

plugins-the-marketplace-sent-an-older = 已忽略市集索引：版本比已快取的索引更舊。

plugins-couldn-t-read-the-marketplace = 無法讀取外掛市集清單：{ $arg1 }

plugins-hikarisub-couldn-t-reach-the = HikariSub 無法連線至外掛市集：{ $arg1 }

plugins-isn-t-in-the-marketplace = 「{ $arg1 }」未收錄於適用於此版本 HikariSub 的外掛市集中。

plugins-the-marketplace-lists-a-download = 已拒絕下載：網址超出外掛市集網域。

plugins-couldn-t-download-the-plugin = 無法下載外掛程式：{ $arg1 }

plugins-asks-for-a-folder-to-308d051e = { $arg1 } 請求讀寫資料夾：{ $arg2 }

plugins-asks-for-a-folder-to-b7bd0b0f = { $arg1 } 請求讀取資料夾：{ $arg2 }

plugins-remember-this-folder-for = 為 { $arg1 } 記住此資料夾

plugins-choose-folder = 選擇資料夾…

plugins-save-a-file = { $arg1 }：儲存檔案

plugins-choose-a-file = { $arg1 }：選擇檔案

plugins-all-files = 所有檔案（*）

plugins-hikarisub-closed-while-its-panel = 面板開啟期間 HikariSub 意外關閉，因此在您選擇「重新載入」前其面板會保持關閉。

plugins-its-panel-couldn-t-load = 無法載入面板「{ $arg1 }」：{ $arg2 }

plugins-works-in-the-background-while = 在 HikariSub 開啟期間於背景執行：{ $arg1 }

# A plugin's command or event has run for more than 10 seconds
plugins-is-still-working = { $arg1 } 仍在處理中

plugins-a-timer = 計時器

plugins-suggestions = 建議

plugins-starting = 啟動中

plugins-the-plugin-is-stopped-start = 外掛程式已停止，請從其詳細資訊面板重新啟動。

plugins-has-too-much-to-do = 外掛程式目前忙碌中，請稍後再試。

plugins-runs-programs-that-come-with-253dd197 = 執行隨附的外部程式：{ $arg1 }

plugins-runs-programs-that-come-with-0586728c = 執行隨附的外部程式：{ $arg1 }：{ $arg2 }

plugins-connects-to-the-internet = 連線至網際網路

plugins-can-read-your-files = 可讀取您的檔案

plugins-hikari-plugin-json-names-the = hikari-plugin.json 在 { $arg2 } 處引用了未宣告的命令「{ $arg1 }」。

plugins-hikari-plugin-json-binds-twice = hikari-plugin.json 在 { $arg2 } 處重複繫結了 { $arg1 }。

plugins-status-bar-item = 狀態列項目：{ $arg1 }

plugins-shortcut-for = 快速鍵：{ $arg2 } 使用 { $arg1 }

plugins-is-taken-by = { $arg1 } 已被 { $arg2 } 使用

plugins-needs-an-open-file = 需要開啟檔案

plugins-works-only-without-an-open-076acc74 = 僅在未開啟檔案時可用

plugins-needs-a-selection = 需要選取字幕列

plugins-works-only-without-a-selection = 僅在未選取字幕列時可用

plugins-needs-two-or-more-selected = 需要選取兩列以上

plugins-works-only-with-one-line = 僅在選取單列或未選取時可用

plugins-needs-an-open-video = 需要開啟影片

plugins-works-only-without-an-open-a9d41019 = 僅在未開啟影片時可用

plugins-needs-open-audio = 需要開啟音訊

plugins-works-only-without-open-audio = 僅在未開啟音訊時可用

plugins-needs-a-karaoke-line = 需要卡拉OK 列

plugins-works-only-on-a-line = 僅適用於非卡拉OK 列

plugins-needs-translation-mode = 需要翻譯模式

plugins-works-only-outside-translation-mode = 僅在非翻譯模式下可用

plugins-the-package-lacks-its-program = 封裝檔缺少適用於此電腦的外部程式 { $arg1 }。

plugins-downloads-from = 從 { $arg2 } 下載 { $arg1 }（{ $arg3 }）

plugins-not-available-for-this-computer = 不適用於此電腦

plugins-programs = 外部程式

plugins-isn-t-available-for-this = { $arg1 } 不適用於此電腦

plugins-isn-t-downloaded = 尚未下載 { $arg1 }

plugins-downloading-4aa09d1c = 正在下載 { $arg1 }…

plugins-download-now = 立即下載

plugins-downloads-the-programs-needs = 下載 { $arg1 } 所需的外部程式

plugins-its-programs-aren-t-downloaded = 未下載其外部程式：「允許外掛程式連線至網際網路」已關閉。

plugins-couldn-t-be-downloaded = 無法下載 { $arg1 }：{ $arg2 }

plugins-it-isn-t-the-file = 與外掛程式指定的檔案不符。

plugins-it-couldn-t-be-unpacked = 無法解壓縮（{ $arg1 }）。

plugins-it-doesn-t-hold = 不包含 { $arg1 }。

plugins-it-couldn-t-be-kept = 無法保存檔案。

plugins-the-plugin-is-the-program = 此外掛程式即為外部程式 { $arg1 }，但不適用於此電腦。

plugins-offers-mcp-servers-in-settings = 在「設定 › AI」中提供 MCP 伺服器，需手動啟用：{ $arg1 }

plugins-text-71d2fba9 = { $arg1 }（{ $arg2 }）

plugins-the-plugin-isn-t-on = 外掛程式未啟用。

plugins-colour-theme = 色彩主題：{ $arg1 }

plugins-icon-theme = 圖示主題：{ $arg1 }

plugins-a-theme-can-t-be = 無法使用此主題：{ $arg1 }

plugins-it-asks-for-more-than-f7459256 = 要求新的權限，正在等候您檢視。

# The badge on a plugin run from a folder while its author works on it
plugins-dev = 開發

plugins-dev-plugin-runs-from = 開發中外掛，執行路徑：{ $arg1 }

plugins-load-dev-plugin = 載入開發中外掛

plugins-reload-dev-plugin = 重新載入開發中外掛

plugins-load-from-its-folder = 要從資料夾載入「{ $arg1 }」{ $arg2 } 嗎？

plugins-reload-from-its-folder = 要從資料夾重新載入「{ $arg1 }」{ $arg2 } 嗎？

plugins-it-asks-for-more-than-29bb32b3 = 要求新的權限

plugins-a-dev-plugin-runs-from = 以未簽署狀態從 { $arg1 } 執行，檔案變更時會自動重新載入，且資料、設定與資料夾皆與已安裝版本隔離。

plugins-unload-and-remove-its-data = 卸載並移除資料

plugins-unload-dev-plugin = 卸載開發中外掛

plugins-unload-a440ee98 = 要卸載「{ $arg1 }」嗎？

plugins-the-installed-runs-again = 將恢復執行已安裝的 { $arg1 }。

plugins-its-folder-stays-as-it = 其資料夾內容會原封不動保留。

plugins-unload-b54e1656 = 卸載

plugins-plugin-not-unloaded = 未卸載外掛程式

plugins-install-dev-plugin = 安裝開發中外掛…

plugins-its-files-changed-but-hikarisub = 檔案變更時發生錯誤，因此繼續執行上一個正常版本：{ $arg1 }

plugins-its-files-changed-and-ask = 檔案已變更並要求新的權限，正在等候核准。

plugins-the-installed-is-overridden-by = 開發中外掛目前覆寫了已安裝的 { $arg1 }，直到卸載為止。

plugins-choose-a-plugin-folder = 選擇外掛資料夾

plugins-unload-85f14665 = 卸載…

plugins-its-manifest-now-says-the = 資訊清單的 id 已變更為「{ $arg1 }」，請卸載並重新載入該資料夾。

plugins-stopped-020af7ed = { $arg1 } 已停止：{ $arg2 }

plugins-theme-gone = 來自 { $plugin } 的主題「{ $theme }」已無法使用，已切換為 { $instead }。

plugins-icon-theme-gone = 來自 { $plugin } 的圖示「{ $theme }」已無法使用，已改用 HikariSub 預設圖示。

plugins-save-a-copy-as-a = 另存副本為主題外掛…

plugins-choose-where-to-save-the = 選擇主題外掛的儲存位置

# disambiguation: a theme plugin saved from a theme
plugins-copy-192718eb = { $arg1 } 副本

plugins-can-t-write-the-theme = 無法將主題外掛寫入 { $arg1 }。

plugins-takes-text = 「{ $arg1 }」需要文字輸入

plugins-no-system-keychain-to-keep = 沒有可保存金鑰的系統鑰匙圈

plugins-couldn-t-keep-in-the = 無法將「{ $arg1 }」保存至系統鑰匙圈

plugins-webview-needs-x11 = 此面板需要 X11

plugins-webview-restart-xwayland = 改以 XWayland 重新啟動

plugins-webview-disabled-almalinux9 = AlmaLinux 9 上已停用網頁檢視面板。

plugins-settings-ellipsis = 設定…

plugins-built-in-since = 自 { $version } 起內建

plugins-node-plugin-turned-off = 外掛程式 { $name }（{ $id }）已停用

plugins-made-for-an-older-hikarisub = 此版本是為較舊的 HikariSub 建置，與目前版本不相容。請安裝較新版本。

plugins-sync-pending-heading = 等待核准（已同步）（{ $count }）

plugins-sync-pending-subtitle = 安裝已同步的外掛程式前，請先在此電腦上驗證簽章並核准權限。

plugins-sync-approve-install = 檢視並安裝…

plugins-sync-approving = 驗證中…

plugins-sync-skip = 略過

plugins-sync-source-marketplace = 來源：外掛市集（{ $origin }）

plugins-sync-source-marketplace-author = 來源：外掛市集 · { $author }

plugins-sync-permissions-label = 要求的權限：{ $permissions }

plugins-sync-permissions-none = 未要求額外權限

plugins-sync-permissions-unverified = 尚未載入外掛市集索引，安裝前將進行權限檢查

plugins-sync-revoked-in-marketplace = 已於外掛市集撤銷，無法安裝

plugins-sync-not-in-marketplace = 未收錄於已簽署的外掛市集索引中

plugins-sync-remote-file-heading = 來自另一台電腦（從檔案安裝）

plugins-sync-remote-file-subtitle = 由本機檔案安裝，僅列出清單而不會自動同步。若要在此安裝，請選擇從檔案安裝。

plugins-sync-local-file-note = 由本機檔案安裝，僅供列示，不會跨電腦同步。

plugins-sync-marketplace-unavailable = 目前無法連線至外掛市集以驗證此已同步外掛。

plugins-sync-install-approved = 已安裝同步的外掛程式「{ $name }」。
