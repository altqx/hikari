pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.Home"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Templates as T
import Hikari.Ui

FocusScope {
    id: home
    required property var app
    property string version: ""
    property StartupOffer offer: null
    property date now: new Date()

    signal newRequested()
    signal openRequested()
    signal openVideoRequested()
    signal restoreRequested()
    signal autosavesRequested()
    signal recentChosen(string path)
    signal projectChosen(string path)
    signal openFolderRequested()
    signal quickOpenRequested(string typed)
    signal commandRequested(string command)
    signal settingRequested(string setting)
    signal pluginsRequested(string view, string plugin)
    signal allNewsRequested()
    signal aiTurnOnRequested()

    property int shellWindow: 0
    property var rows: []
    property var projectRows: []
    property var sessionNames: []
    property string projectName: ""
    property var lastTabs: []

    readonly property var settings: app.settings
    property int settingsRevision: 0
    function setting(id) {
        void settingsRevision
        return settings ? settings.value(id) : undefined
    }
    readonly property string recentTab: setting("home.recentTab") === "projects" ? "projects" : "files"
    function setRecentTab(tab) { settings.setValue("home.recentTab", tab) }
    readonly property bool checksPluginUpdates: setting("plugins.checkUpdates") === true
    readonly property string styleCatalog: setting("new.styleCatalog") ?? ""
    readonly property bool whatsNewShown: whatsNewContent.items.length > 0 && setting("home.whatsNewClosed") !== version
    function closeWhatsNew() { settings.setValue("home.whatsNewClosed", version) }
    readonly property bool aiCardShown: setting("ai.off") === true && setting("home.aiCardClosed") !== true
    function closeAiCard() { settings.setValue("home.aiCardClosed", true) }
    Connections {
        target: home.settings
        function onChanged() { home.settingsRevision++ }
    }

    function reload() {
        rows = app.homeRecent()
        projectRows = app.homeRecentProjects()
        sessionNames = app.lastSessionSummary().names
        reloadProject()
        now = new Date()
    }
    function reloadProject() {
        projectName = app.projectName(shellWindow)
        lastTabs = app.projectLastTabs(shellWindow).names
    }
    function takeFocus() {
        if (recent.list.count > 0)
            recent.list.forceActiveFocus(Qt.OtherFocusReason)
        else
            newTile.forceActiveFocus(Qt.OtherFocusReason)
    }
    function namesText(names) {
        const shown = names.slice(0, 3).join(", ")
        return names.length > 3 ? shown + " " + qsTr("and %n more", "", names.length - 3) : shown
    }
    function openedText(opened) {
        if (!opened || isNaN(opened.getTime()))
            return ""
        const day = d => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()
        const days = Math.round((day(home.now) - day(opened)) / 86400000)
        const time = opened.toLocaleTimeString(Qt.locale(), Locale.ShortFormat)
        if (days === 0)
            return qsTr("Today %1").arg(time)
        if (days === 1)
            return qsTr("Yesterday %1").arg(time)
        return opened.toLocaleDateString(Qt.locale(), Locale.ShortFormat)
    }

    Timer {
        objectName: "homeMidnight"
        running: home.visible
        repeat: true
        interval: {
            const n = home.now
            const next = new Date(n.getFullYear(), n.getMonth(), n.getDate() + 1)
            return Math.max(1000, next.getTime() - n.getTime() + 1000)
        }
        onTriggered: home.now = new Date()
    }

    // MUST KILL: reload waits a callLater for the closing tab's session write
    onVisibleChanged: if (visible) Qt.callLater(reload)
    Component.onCompleted: reload()
    Connections {
        target: home.app
        function onRecentChanged() { home.rows = home.app.homeRecent() }
        function onRecentProjectsChanged() { home.projectRows = home.app.homeRecentProjects() }
        function onProjectsChanged() { home.reloadProject() }
    }

    Keys.onPressed: event => {
        if (event.matches(StandardKey.Find) && recent.filter.visible) {
            recent.filter.forceActiveFocus(Qt.ShortcutFocusReason)
            event.accepted = true
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: qsTr("Home")

    Label { id: fontSource; visible: false }
    function fontAt(size, weight) {
        const base = fontSource.font
        const f = Qt.font({family: base.family, weight: weight})
        if (base.pointSize > 0)
            f.pointSize = Math.max(base.pointSize * size / TypeRoles.bodySize, 8)
        else
            f.pixelSize = Math.max(Math.round(base.pixelSize * size / TypeRoles.bodySize), 11)
        return f
    }
    readonly property font brandFont: fontAt(20, Font.DemiBold)
    readonly property font headingFont: fontAt(13.5, Font.DemiBold)
    readonly property font titleFont: fontAt(13, Font.DemiBold)
    readonly property font nameFont: fontAt(TypeRoles.bodySize, Font.DemiBold)
    readonly property font bodyFont: fontAt(12.5, Font.Normal)
    readonly property font smallFont: fontAt(11.5, Font.Normal)
    readonly property font monoSmallFont: {
        const f = fontAt(11.5, Font.Normal)
        f.family = "monospace"
        return f
    }

    WhatsNewContent {
        id: whatsNewContent
        version: home.version
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.background
    }

    readonly property bool narrow: width < 1000
    readonly property bool newsShown: whatsNewShown || aiCardShown || pluginsCard.shown

    RowLayout {
        id: page
        anchors.fill: parent
        anchors.margins: 24
        anchors.leftMargin: Math.max(24, (home.width - 1120) / 2)
        anchors.rightMargin: anchors.leftMargin
        spacing: 20

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 16

            RowLayout {
                spacing: 10
                Layout.fillWidth: true
                Label {
                    text: "HikariSub"
                    font: home.brandFont
                }
                Label {
                    objectName: "homeVersion"
                    visible: home.version.length > 0
                    text: home.version
                    font: home.smallFont
                    color: Theme.muted
                    leftPadding: 6
                    rightPadding: 6
                    topPadding: 1
                    bottomPadding: 1
                    background: Rectangle {
                        color: "transparent"
                        border.color: Theme.line
                        radius: height / 2
                    }
                }
                Item { Layout.fillWidth: true }
                QuickOpenField {
                    id: quickOpenField
                    Layout.preferredWidth: 360
                    Layout.maximumWidth: 360
                    Layout.fillWidth: true
                }
            }

            RowLayout {
                id: tiles
                spacing: 8
                Layout.fillWidth: true
                ActionTile {
                    id: newTile
                    objectName: "homeNew"
                    iconRole: "new-subtitle-file"
                    text: qsTr("New")
                    command: "GLOBAL_ADD_PAGE"
                    isDefault: true
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("New subtitles in a new tab")
                    onClicked: home.newRequested()
                }
                ActionTile {
                    objectName: "homeOpen"
                    iconRole: "open-subtitles"
                    text: qsTr("Open…")
                    command: "GLOBAL_OPEN_SUBS"
                    onClicked: home.openRequested()
                }
                ActionTile {
                    objectName: "homeOpenFolder"
                    iconRole: "open-project"
                    text: qsTr("Open folder…")
                    command: "GLOBAL_OPEN_FOLDER"
                    onClicked: home.openFolderRequested()
                }
                ActionTile {
                    objectName: "homeOpenVideo"
                    iconRole: "open-video"
                    text: qsTr("Open video…")
                    command: "GLOBAL_OPEN_VIDEO"
                    onClicked: home.openVideoRequested()
                }
                ActionTile {
                    id: moreTile
                    objectName: "homeMore"
                    iconRole: "panel-menu"
                    text: qsTr("More")
                    narrowTile: true
                    Accessible.role: Accessible.ButtonMenu
                    onClicked: moreMenu.popup(moreTile, 0, moreTile.height)
                }
            }

            HomeContinueCard {
                home: home
                Layout.fillWidth: true
            }

            Item {
                id: narrowNewsSlot
                visible: home.narrow && home.newsShown
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(200, news.implicitHeight)
            }

            RecentList {
                id: recent
                page: home
                Layout.fillWidth: true
                Layout.fillHeight: true
            }
        }

        Item {
            id: wideNewsSlot
            visible: !home.narrow && home.newsShown
            Layout.preferredWidth: 320
            Layout.fillHeight: true
        }
    }

    GridLayout {
        id: news
        parent: home.narrow ? narrowNewsSlot : wideNewsSlot
        anchors.fill: parent
        columns: home.narrow ? 3 : 1
        columnSpacing: 12
        rowSpacing: 12
        WhatsNewCard {
            home: home
            news: whatsNewContent
            visible: home.whatsNewShown
            showsPicture: !home.narrow
            fitsItemsToHeight: home.narrow
            itemCount: !home.narrow && continueShown ? 2 : whatsNewContent.items.length
            readonly property bool continueShown: home.offer !== null && home.offer.active
                                                  || home.sessionNames.length > 0
                                                  || (home.projectName.length > 0 && home.lastTabs.length > 0)
            Layout.fillWidth: true
            Layout.fillHeight: home.narrow
            Layout.alignment: Qt.AlignTop
        }
        HomePluginsCard {
            id: pluginsCard
            home: home
            readonly property bool shown: manager !== null && (manager.available || rows.length > 0)
            visible: shown
            Layout.fillWidth: true
            Layout.fillHeight: home.narrow
            Layout.alignment: Qt.AlignTop
        }
        HomeAiCard {
            home: home
            visible: home.aiCardShown
            Layout.fillWidth: true
            Layout.fillHeight: home.narrow
            Layout.alignment: Qt.AlignTop
        }
        Item {
            visible: !home.narrow
            Layout.fillHeight: true
        }
    }

    ShellMenu {
        id: moreMenu
        objectName: "homeMoreMenu"
        ShellMenuItem {
            objectName: "homeMoreImportText"
            command: "GLOBAL_IMPORT_TEXT"
            iconRole: "import"
            text: qsTranslate("HikariSub.MainWindow", "Import text…")
            onTriggered: home.commandRequested("GLOBAL_IMPORT_TEXT")
        }
        ShellMenuItem {
            objectName: "homeMoreImportSettings"
            command: "GLOBAL_IMPORT_LEGACY_SETTINGS"
            iconRole: "import"
            text: qsTranslate("HikariSub.Hotkeys", "Import settings…")
            onTriggered: home.commandRequested("GLOBAL_IMPORT_LEGACY_SETTINGS")
        }
        ShellMenuItem {
            objectName: "homeMoreLoadSession"
            command: "GLOBAL_LOAD_EXTERNAL_SESSION"
            iconRole: "session-open"
            text: qsTranslate("HikariSub.MainWindow", "Load session from file…")
            onTriggered: home.commandRequested("GLOBAL_LOAD_EXTERNAL_SESSION")
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "homeMoreCatalogue"
            iconRole: "styles"
            text: home.styleCatalog.length > 0 ? qsTr("New files use: %1…").arg(home.styleCatalog)
                                               : qsTr("New files use no catalogue…")
            onTriggered: home.settingRequested("new.styleCatalog")
        }
    }

    component QuickOpenField: T.AbstractButton {
        id: field
        readonly property string keys: MenuKeys.text("GLOBAL_QUICK_OPEN", 0)
        objectName: "homeQuickOpen"
        implicitHeight: Theme.controlHeight
        focusPolicy: Qt.StrongFocus
        text: qsTr("Search files, projects and commands")
        Accessible.role: Accessible.Button
        Accessible.name: qsTranslate("HikariSub.QuickPick", "Quick Open…")
        Accessible.description: text
        onClicked: home.quickOpenRequested("")
        Keys.onPressed: event => {
            if (event.text.length === 1 && event.text >= " " && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))) {
                home.quickOpenRequested(event.text)
                event.accepted = true
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                home.quickOpenRequested("")
                event.accepted = true
            }
        }
        background: Rectangle {
            color: Theme.field
            border.color: field.visualFocus ? Theme.focus : field.hovered ? Theme.focus : Theme.control
            radius: Theme.radius
        }
        contentItem: RowLayout {
            spacing: 6
            Icon {
                iconRole: "search"
                size: 14
                color: Theme.muted
                Layout.leftMargin: 8
            }
            Label {
                text: field.text
                font: home.bodyFont
                color: Theme.muted
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            KeyCap {
                visible: field.keys.length > 0
                text: field.keys
                Layout.rightMargin: 4
            }
        }
    }

    component KeyCap: Label {
        font: home.smallFont
        color: Theme.muted
        leftPadding: 5
        rightPadding: 5
        topPadding: 1
        bottomPadding: 1
        background: Rectangle {
            color: "transparent"
            border.color: Theme.line
            radius: 3
        }
    }

    component ActionTile: T.AbstractButton {
        id: tile
        property string iconRole
        property string command
        property bool isDefault: false
        property bool narrowTile: false
        readonly property string keys: command.length > 0 ? MenuKeys.text(command, 0) : ""
        focusPolicy: Qt.StrongFocus
        Layout.fillWidth: !narrowTile
        Layout.preferredWidth: narrowTile ? implicitWidth : 1
        implicitWidth: contentItem.implicitWidth + leftPadding + rightPadding
        implicitHeight: contentItem.implicitHeight + topPadding + bottomPadding
        padding: 12
        Accessible.role: Accessible.Button
        Accessible.name: text
        Accessible.description: keys
        Keys.onLeftPressed: tile.nextItemInFocusChain(false).forceActiveFocus(Qt.TabFocusReason)
        Keys.onRightPressed: tile.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
        background: Rectangle {
            color: tile.down ? Theme.pressed : tile.hovered ? Theme.hover : Theme.panel
            border.color: tile.isDefault ? Theme.accent : Theme.line
            border.width: tile.isDefault && Theme.highContrast ? 2 : 1
            radius: Theme.popupRadius
            Rectangle {
                anchors.fill: parent
                anchors.margins: -2
                radius: parent.radius + 2
                color: "transparent"
                border.color: Theme.focus
                visible: tile.visualFocus
            }
        }
        contentItem: ColumnLayout {
            spacing: 4
            Icon {
                iconRole: tile.iconRole
                size: 20
                color: tile.isDefault ? Theme.accent : IconTheme.normal
                Layout.alignment: tile.narrowTile ? Qt.AlignHCenter : Qt.AlignLeft
            }
            Label {
                text: tile.text
                font: home.nameFont
                elide: Text.ElideRight
                Layout.fillWidth: true
                horizontalAlignment: tile.narrowTile ? Text.AlignHCenter : Text.AlignLeft
            }
            Label {
                text: tile.keys.length > 0 ? tile.keys : " "
                opacity: tile.keys.length > 0 ? 1 : 0
                font: home.smallFont
                color: Theme.muted
                Layout.fillWidth: true
                horizontalAlignment: tile.narrowTile ? Text.AlignHCenter : Text.AlignLeft
                Accessible.ignored: true
            }
        }
    }
}
