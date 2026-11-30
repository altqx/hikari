pragma Translator: "HikariSub.Home"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

ColumnLayout {
    id: recent
    required property HomePage page
    readonly property string prefix: "home"
    readonly property bool hasProjects: page.projectRows.length > 0
    readonly property bool projects: hasProjects && page.recentTab === "projects"
    readonly property var rows: projects ? page.projectRows : page.rows
    property alias list: recentList
    property alias filter: filterField

    readonly property var shownRows: {
        const query = filterField.text.trim().toLocaleLowerCase()
        if (query.length === 0)
            return rows
        return rows.filter(r => r.name.toLocaleLowerCase().includes(query) || r.path.toLocaleLowerCase().includes(query))
    }
    readonly property bool anyMissing: rows.some(r => r.missing)

    function open(row) {
        if (!row || row.missing)
            return
        if (projects)
            page.projectChosen(row.path)
        else
            page.recentChosen(row.path)
    }
    function remove(row) {
        if (!row)
            return
        const index = recentList.currentIndex
        if (projects)
            page.app.removeRecentProject(row.path)
        else
            page.app.removeRecent(row.path)
        recentList.currentIndex = Math.min(index, recentList.count - 1)
    }
    function removeMissing() {
        if (projects)
            page.app.removeMissingRecentProjects()
        else
            page.app.removeMissingRecent()
    }
    function folderOf(path) {
        const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"))
        return cut > 0 ? path.slice(0, cut) : path
    }

    objectName: prefix + "Recent"
    spacing: 8

    RowLayout {
        spacing: 12
        Layout.fillWidth: true
        Layout.minimumHeight: Theme.controlHeight
        Label {
            text: qsTr("Recent")
            font: recent.page.headingFont
            Accessible.role: Accessible.Heading
        }
        SegmentedButtons {
            objectName: recent.prefix + "RecentTab"
            visible: recent.hasProjects && recent.page.rows.length + recent.page.projectRows.length > 0
            choices: [{ text: qsTr("Files"), name: recent.prefix + "RecentFiles" },
                      { text: qsTr("Projects"), name: recent.prefix + "RecentProjects" }]
            currentIndex: recent.projects ? 1 : 0
            onActivated: index => recent.page.setRecentTab(index === 1 ? "projects" : "files")
        }
        Item { Layout.fillWidth: true }
        TextField {
            id: filterField
            objectName: recent.prefix + "Filter"
            visible: recent.rows.length > 0
            Layout.preferredWidth: 200
            placeholderText: qsTr("Filter")
            Accessible.name: recent.projects ? qsTr("Filter recent projects") : qsTr("Filter recent files")
            Keys.onDownPressed: recentList.forceActiveFocus(Qt.TabFocusReason)
            Keys.onEscapePressed: event => {
                if (text.length > 0)
                    clear()
                else
                    recentList.forceActiveFocus(Qt.TabFocusReason)
            }
        }
    }

    Rectangle {
        objectName: recent.prefix + "RecentBox"
        readonly property bool framed: recent.rows.length > 0
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumHeight: 120
        color: framed ? Theme.panel : "transparent"
        border.color: Theme.line
        border.width: framed ? 1 : 0
        radius: Theme.popupRadius

        ColumnLayout {
            objectName: recent.prefix + "NoRecent"
            visible: recent.rows.length === 0
            anchors.centerIn: parent
            width: Math.min(parent.width - 24, implicitWidth)
            spacing: 8
            Icon {
                iconRole: "recent-subtitles"
                size: 32
                color: Theme.muted
                Layout.alignment: Qt.AlignHCenter
            }
            Label {
                text: qsTr("Files and projects you open show here.")
                font: recent.page.bodyFont
                color: Theme.muted
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                Layout.fillWidth: true
            }
            RowLayout {
                spacing: 8
                Layout.alignment: Qt.AlignHCenter
                Button {
                    objectName: recent.prefix + "EmptyImportText"
                    flat: true
                    font: recent.page.bodyFont
                    text: qsTranslate("HikariSub.MainWindow", "Import text…")
                    onClicked: recent.page.commandRequested("GLOBAL_IMPORT_TEXT")
                }
                Button {
                    objectName: recent.prefix + "EmptyImportSettings"
                    flat: true
                    font: recent.page.bodyFont
                    text: qsTranslate("HikariSub.Hotkeys", "Import settings…")
                    onClicked: recent.page.commandRequested("GLOBAL_IMPORT_LEGACY_SETTINGS")
                }
            }
        }
        Label {
            objectName: recent.prefix + "NoMatch"
            visible: recent.rows.length > 0 && recent.shownRows.length === 0
            anchors.centerIn: parent
            width: Math.min(parent.width - 24, implicitWidth)
            elide: Text.ElideRight
            font: recent.page.bodyFont
            color: Theme.muted
            text: qsTr("Nothing matches “%1”.").arg(filterField.text.trim())
        }

        ListView {
            id: recentList
            objectName: recent.prefix + "RecentList"
            visible: count > 0
            anchors.fill: parent
            anchors.margins: 1
            clip: true
            focus: true
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            keyNavigationEnabled: true
            highlightMoveDuration: 0
            model: recent.shownRows
            Accessible.role: Accessible.List
            Accessible.name: recent.projects ? qsTr("Recent projects") : qsTr("Recent files")
            ScrollBar.vertical: ScrollBar { policy: recentList.contentHeight > recentList.height ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff }
            property bool keyboardFocus: false
            onActiveFocusChanged: {
                if (!activeFocus)
                    keyboardFocus = false
                else if (currentIndex < 0 && count > 0)
                    currentIndex = 0
            }
            MenuKey.onRequested: {
                if (currentItem)
                    rowMenu.show(recent.shownRows[currentIndex], currentItem, 12, currentItem.height)
            }
            Keys.onPressed: event => {
                const row = recent.shownRows[currentIndex]
                if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    recent.open(row)
                    event.accepted = true
                } else if (event.key === Qt.Key_Delete) {
                    recent.remove(row)
                    event.accepted = true
                } else if (event.key === Qt.Key_Home) {
                    currentIndex = 0
                    event.accepted = true
                } else if (event.key === Qt.Key_End) {
                    currentIndex = count - 1
                    event.accepted = true
                }
                if (event.key !== Qt.Key_Tab && event.key !== Qt.Key_Backtab)
                    keyboardFocus = true
            }
            delegate: Item {
                id: row
                required property var modelData
                required property int index
                readonly property bool current: ListView.isCurrentItem
                objectName: recent.prefix + "RecentRow" + index
                width: ListView.view.width
                implicitHeight: rowContent.implicitHeight + 12
                Accessible.role: Accessible.ListItem
                Accessible.name: modelData.name + ", " + modelData.path
                                 + (whenLabel.text.length > 0 ? ", " + qsTr("last opened %1").arg(whenLabel.text) : "")
                                 + (modelData.missing ? ", " + qsTr("missing") : "")
                Accessible.selected: current

                Rectangle {
                    anchors.fill: parent
                    color: row.current && recentList.activeFocus ? Theme.select
                         : hover.hovered ? Theme.hover : "transparent"
                }
                Rectangle {
                    anchors.bottom: parent.bottom
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.leftMargin: 12
                    anchors.rightMargin: 12
                    height: 1
                    visible: row.index < recentList.count - 1
                    color: Theme.line
                    opacity: Theme.highContrast ? 1 : 0.5
                }
                Rectangle {
                    objectName: recent.prefix + "RowFocus"
                    anchors.fill: parent
                    color: "transparent"
                    border.width: 1
                    border.color: Theme.focus
                    visible: row.current && recentList.activeFocus && recentList.keyboardFocus
                }
                HoverHandler { id: hover }
                TapHandler {
                    acceptedButtons: Qt.LeftButton
                    onTapped: {
                        recentList.currentIndex = row.index
                        recentList.forceActiveFocus(Qt.MouseFocusReason)
                    }
                    onDoubleTapped: recent.open(row.modelData)
                }
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: eventPoint => {
                        recentList.currentIndex = row.index
                        recentList.forceActiveFocus(Qt.MouseFocusReason)
                        rowMenu.show(row.modelData, row, eventPoint.position.x, eventPoint.position.y)
                    }
                }
                RowLayout {
                    id: rowContent
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.leftMargin: 12
                    anchors.rightMargin: 12
                    spacing: 10
                    Icon {
                        iconRole: recent.projects ? "project" : "file-subtitles"
                        size: 16
                        color: Theme.muted
                        accentColor: Theme.muted
                        Layout.alignment: Qt.AlignVCenter
                    }
                    ColumnLayout {
                        spacing: 1
                        Layout.fillWidth: true
                        RowLayout {
                            spacing: 8
                            Layout.fillWidth: true
                            Label {
                                text: row.modelData.name
                                font: recent.page.nameFont
                                color: row.modelData.missing ? Theme.muted : Theme.text
                                elide: Text.ElideRight
                                Layout.maximumWidth: Math.max(80, rowContent.width - 220)
                            }
                            Label {
                                objectName: recent.prefix + "Missing" + row.index
                                visible: row.modelData.missing
                                text: qsTr("Missing")
                                color: Theme.warning
                                font: recent.page.smallFont
                            }
                            Item { Layout.fillWidth: true }
                        }
                        Label {
                            text: recent.folderOf(row.modelData.path)
                            color: Theme.muted
                            font: recent.page.monoSmallFont
                            elide: Text.ElideMiddle
                            Layout.fillWidth: true
                        }
                    }
                    IconTextButton {
                        iconRole: "remove"
                        objectName: recent.prefix + "Remove" + row.index
                        visible: row.modelData.missing
                        flat: true
                        text: qsTr("Remove")
                        focusPolicy: Qt.NoFocus
                        Accessible.description: row.modelData.name
                        onClicked: recent.remove(row.modelData)
                    }
                    IconButton {
                        objectName: recent.prefix + "ShowInFolder" + row.index
                        visible: !row.modelData.missing && hover.hovered
                        iconRole: "show-in-folder"
                        text: qsTr("Show in folder")
                        flat: true
                        focusPolicy: Qt.NoFocus
                        onClicked: recent.page.app.showInFolder(row.modelData.path)
                    }
                    Label {
                        id: whenLabel
                        objectName: recent.prefix + "Opened" + row.index
                        text: recent.page.openedText(row.modelData.opened)
                        color: Theme.muted
                        font: recent.page.bodyFont
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Math.max(implicitWidth, 110)
                    }
                }
            }
        }
    }

    ShellMenu {
        id: rowMenu
        objectName: recent.prefix + "RowMenu"
        property var row: null
        function show(row, item, x, y) {
            rowMenu.row = row
            rowMenu.popup(item, x, y)
        }
        ShellMenuItem {
            objectName: recent.prefix + "MenuOpen"
            iconRole: recent.projects ? "open-project" : "open-subtitles"
            text: qsTr("Open")
            shortcutText: ShellMenus.keyText("Enter")
            enabled: rowMenu.row !== null && !rowMenu.row.missing
            onTriggered: recent.open(rowMenu.row)
        }
        ShellMenuItem {
            objectName: recent.prefix + "MenuShowInFolder"
            iconRole: "show-in-folder"
            text: qsTr("Show in folder")
            onTriggered: recent.page.app.showInFolder(rowMenu.row.path)
        }
        ShellMenuItem {
            objectName: recent.prefix + "MenuCopyPath"
            iconRole: "copy-path"
            text: qsTr("Copy path")
            onTriggered: recent.page.app.copyText(rowMenu.row.path)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: recent.prefix + "MenuRemove"
            iconRole: "remove"
            text: qsTr("Remove from list")
            shortcutText: ShellMenus.keyText("Del")
            onTriggered: recent.remove(rowMenu.row)
        }
        ShellMenuItem {
            objectName: recent.prefix + "MenuRemoveMissing"
            iconRole: "remove"
            text: recent.projects ? qsTr("Remove missing folders") : qsTr("Remove missing files")
            enabled: recent.anyMissing
            onTriggered: recent.removeMissing()
        }
    }
}
