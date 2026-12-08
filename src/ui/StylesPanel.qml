pragma Translator: "HikariSub.Styles"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Item {
    id: panel
    required property var styles
    required property var editor
    required property var app
    required property Loader managerLoader
    readonly property var manager: managerLoader.item
    function loadManager() {
        managerLoader.active = true
        return managerLoader.item
    }
    required property var catalogs
    required property int shellWindow
    property int activeNumber: 0
    readonly property Item toolbar: tools
    property bool live: false

    // A file may hold two Styles of one name, so a row also carries its place.
    property var rows: []
    property bool available: false
    readonly property var shownRows: {
        const text = filterField.text.trim().toLocaleLowerCase()
        return text.length === 0 ? rows : rows.filter(r => r.name.toLocaleLowerCase().includes(text))
    }
    property string chosen: ""
    property int chosenAt: -1
    readonly property var chosenRow: shownRows.find(r => r.row === chosenAt) ?? null
    onChosenChanged: {
        if (rows[chosenAt]?.name !== chosen)
            chosenAt = rows.findIndex(r => r.name === chosen)
    }
    readonly property bool canApply: chosenRow !== null && chosen.length > 0 && editor.editable && editor.assFields
    readonly property bool canChange: !(manager?.editing ?? false)
    readonly property bool canChangeChosen: chosenRow !== null && canChange

    // ListView resets currentIndex when its model is replaced; that move is not a choice.
    property bool reloading: false
    function reload(retargeted) {
        if (!live)
            return
        const next = styles.panelRows(shellWindow).map((r, i) => Object.assign({row: i}, r))
        let name = chosen
        let at = chosenAt
        if (!retargeted && !next.some(r => r.name === name) && at >= 0 && at < next.length
                && next.length === rows.length) {
            name = next[at].name
        } else if (!next.some(r => r.name === name)) {
            name = next.some(r => r.name === editor.style) ? editor.style : (next.length > 0 ? next[0].name : "")
            at = -1
        }
        if (next[at]?.name !== name)
            at = next.findIndex(r => r.name === name)
        reloading = true
        available = styles.availableIn(shellWindow)
        rows = next
        chosenAt = at
        chosen = name
        reloading = false
        list.currentIndex = shownRows.findIndex(r => r.row === chosenAt)
    }
    onLiveChanged: reload(true)
    Connections {
        target: panel.styles
        function onDocumentChanged(retargeted) { panel.reload(retargeted) }
        function onChanged() { panel.reload(false) }
    }
    onShownRowsChanged: list.currentIndex = shownRows.findIndex(r => r.row === chosenAt)

    readonly property StyleFontCheck fonts: StyleFontCheck {
        catalogs: panel.catalogs
        families: panel.live ? panel.rows.map(r => r.font) : []
    }
    readonly property StyleStepper stepper: StyleStepper {
        app: panel.app
        editor: panel.editor
    }
    function apply(name) {
        if (stepper.canApply(name))
            editor.chooseStyle(name)
    }
    function applyFromList(name) {
        if (!stepper.on)
            apply(name)
        else if (stepper.apply(name))
            filterField.clear()
    }
    function remove(row) {
        if (row >= 0 && row < rows.length)
            styles.removeStyles(false, [row])
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 4
        Item {
            Layout.fillWidth: true
            implicitHeight: Math.max(filterField.implicitHeight, stepToggle.implicitHeight)
            TextField {
                id: filterField
                objectName: "stylesFilter"
                anchors { left: parent.left; right: stepToggle.visible ? stepToggle.left : parent.right
                          rightMargin: stepToggle.visible ? 2 : 0; verticalCenter: parent.verticalCenter }
                placeholderText: qsTr("Filter")
                Accessible.name: qsTr("Filter styles")
                Keys.onDownPressed: list.forceActiveFocus(Qt.TabFocusReason)
                Keys.onEscapePressed: event => {
                    if (text.length === 0) {
                        event.accepted = false
                        return
                    }
                    clear()
                }
            }
            IconToolButton {
                id: stepToggle
                objectName: "stylesStep"
                visible: parent.width >= 160
                anchors { right: parent.right; verticalCenter: parent.verticalCenter }
                iconRole: "style-apply"
                text: qsTr("Step through lines")
                tip: qsTr("Step through lines: Enter applies the style and goes to the next line, Shift+Enter goes back")
                checkable: true
                checked: panel.stepper.on
                focusPolicy: Qt.TabFocus
                onToggled: panel.stepper.on = checked
            }
        }
        Label {
            objectName: "stylesEmpty"
            visible: panel.shownRows.length === 0
            Layout.margins: 6
            color: Theme.muted
            wrapMode: Text.Wrap
            Layout.fillWidth: true
            text: !panel.available ? qsTr("No styles: the file has no ASS styles")
                : panel.rows.length === 0 ? qsTr("No styles") : qsTr("No matching styles")
        }
        ListView {
            id: list
            objectName: "stylesList"
            visible: count > 0
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            keyNavigationEnabled: true
            highlightMoveDuration: 0
            model: panel.shownRows
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Styles")
            ScrollBar.vertical: ScrollBar { policy: list.contentHeight > list.height ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff }
            property bool keyboardFocus: false
            onActiveFocusChanged: {
                if (!activeFocus)
                    keyboardFocus = false
                else if (currentIndex < 0 && count > 0)
                    currentIndex = 0
            }
            onCurrentIndexChanged: {
                if (!panel.reloading && currentIndex >= 0 && currentIndex < panel.shownRows.length) {
                    panel.chosenAt = panel.shownRows[currentIndex].row
                    panel.chosen = panel.shownRows[currentIndex].name
                }
            }
            MenuKey.onRequested: {
                const row = panel.shownRows[currentIndex]
                if (row && currentItem)
                    rowMenu.show(row, currentItem, 12, currentItem.height)
            }
            Keys.onPressed: event => {
                const row = panel.shownRows[currentIndex]
                if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                        && panel.stepper.on && (event.modifiers & Qt.ShiftModifier)) {
                    panel.stepper.back()
                    event.accepted = true
                } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    if (row)
                        panel.applyFromList(row.name)
                    event.accepted = true
                } else if (event.key === Qt.Key_Delete) {
                    if (row)
                        if (panel.canChange)
                            panel.remove(row.row)
                    event.accepted = true
                } else if (event.key === Qt.Key_Home) {
                    currentIndex = 0
                    event.accepted = true
                } else if (event.key === Qt.Key_End) {
                    currentIndex = count - 1
                    event.accepted = true
                } else if (event.text.length > 0 && event.text.trim().length > 0
                           && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))) {
                    filterField.text += event.text
                    filterField.forceActiveFocus(Qt.ShortcutFocusReason)
                    event.accepted = true
                }
                if (event.key !== Qt.Key_Tab && event.key !== Qt.Key_Backtab)
                    keyboardFocus = true
            }
            delegate: StyleRow {
                id: row
                required property var modelData
                required property int index
                namePrefix: "styles"
                nameIndex: index
                objectName: "stylesRow" + index
                width: ListView.view.width
                name: modelData.name
                family: modelData.font
                size: modelData.size
                bold: modelData.bold
                italic: modelData.italic
                primary: modelData.primary
                outline: modelData.outline
                sampleText: panel.catalogs.samplePlain(panel.catalogs.previewText, true)
                counted: true
                lines: modelData.lines
                chosen: ListView.isCurrentItem
                marked: modelData.name === panel.editor.style
                focused: chosen && list.activeFocus && list.keyboardFocus
                fontMissing: panel.fonts.missing(modelData.font)
                shownIn: panel.fonts.shownIn(modelData.font)
                TapHandler {
                    acceptedButtons: Qt.LeftButton
                    onTapped: {
                        list.currentIndex = row.index
                        list.forceActiveFocus(Qt.MouseFocusReason)
                    }
                    onDoubleTapped: panel.applyFromList(row.modelData.name)
                }
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: eventPoint => {
                        list.currentIndex = row.index
                        list.forceActiveFocus(Qt.MouseFocusReason)
                        rowMenu.show(row.modelData, row, eventPoint.position.x, eventPoint.position.y)
                    }
                }
            }
        }
        Label {
            objectName: "stylesStepFoot"
            visible: panel.stepper.on && text.length > 0
            Layout.fillWidth: true
            Layout.margins: 6
            wrapMode: Text.Wrap
            color: Theme.muted
            text: panel.stepper.foot(panel.chosenRow?.name ?? "", panel.activeNumber)
        }
    }

    Item {
        id: tools
        objectName: "stylesTools"
        visible: parent !== null && parent.objectName === "dockToolbarSlot"
        implicitWidth: buttons.implicitWidth
        implicitHeight: buttons.implicitHeight
        readonly property real leastWidth: more.implicitWidth
        readonly property bool folded: visible && width + 0.5 < buttons.implicitWidth
        RowLayout {
            id: buttons
            objectName: "stylesButtons"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            visible: !tools.folded
            spacing: 2
            IconToolButton {
                objectName: "stylesApply"
                iconRole: "style-apply"
                text: qsTr("Apply to the selected lines")
                tip: qsTr("Apply to the selected lines: sets their style (Enter, or double-click a style)")
                focusPolicy: Qt.NoFocus
                enabled: panel.canApply
                onClicked: panel.apply(panel.chosen)
            }
            ToolSeparator { Layout.preferredHeight: 18 }
            IconToolButton {
                objectName: "stylesNew"
                iconRole: "add"
                text: qsTr("New style")
                focusPolicy: Qt.NoFocus
                enabled: panel.available && panel.canChange
                onClicked: panel.loadManager().newDocumentStyle()
            }
            IconToolButton {
                objectName: "stylesEdit"
                iconRole: "edit"
                text: qsTr("Edit style")
                focusPolicy: Qt.NoFocus
                enabled: panel.canChangeChosen
                onClicked: panel.loadManager().editStyleAt(panel.chosenAt)
            }
            IconToolButton {
                objectName: "stylesDuplicate"
                iconRole: "duplicate"
                text: qsTr("Duplicate")
                focusPolicy: Qt.NoFocus
                enabled: panel.canChangeChosen
                onClicked: panel.loadManager().duplicateDocumentStyle(panel.chosenAt)
            }
            IconToolButton {
                objectName: "stylesDelete"
                iconRole: "delete"
                text: qsTr("Delete")
                focusPolicy: Qt.NoFocus
                enabled: panel.canChangeChosen
                onClicked: panel.remove(panel.chosenAt)
            }
            ToolSeparator { Layout.preferredHeight: 18 }
            IconToolButton {
                objectName: "stylesManager"
                iconRole: "styles"
                text: qsTr("Style manager")
                focusPolicy: Qt.NoFocus
                onClicked: panel.loadManager().showAt(panel.chosenRow ? panel.chosenAt : -1)
            }
        }
        IconToolButton {
            id: more
            objectName: "stylesMore"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            visible: tools.folded
            iconRole: "menu-more"
            text: qsTr("More options")
            focusPolicy: Qt.NoFocus
            onClicked: moreMenu.popup(more, 0, more.height)
        }
    }
    ShellMenu {
        id: moreMenu
        objectName: "stylesMoreMenu"
        ShellMenuItem {
            objectName: "stylesMoreApply"
            iconRole: "style-apply"
            text: qsTr("Apply to the selected lines")
            enabled: panel.canApply
            onTriggered: panel.apply(panel.chosen)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "stylesMoreNew"
            iconRole: "add"
            text: qsTr("New style…")
            enabled: panel.available && panel.canChange
            onTriggered: panel.loadManager().newDocumentStyle()
        }
        ShellMenuItem {
            objectName: "stylesMoreEdit"
            iconRole: "edit"
            text: qsTr("Edit style…")
            enabled: panel.canChangeChosen
            onTriggered: panel.loadManager().editStyleAt(panel.chosenAt)
        }
        ShellMenuItem {
            objectName: "stylesMoreDuplicate"
            iconRole: "duplicate"
            text: qsTr("Duplicate")
            enabled: panel.canChangeChosen
            onTriggered: panel.loadManager().duplicateDocumentStyle(panel.chosenAt)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "stylesMoreManager"
            iconRole: "styles"
            text: qsTr("Style manager")
            onTriggered: panel.loadManager().showAt(panel.chosenRow ? panel.chosenAt : -1)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "stylesMoreDelete"
            iconRole: "delete"
            text: qsTr("Delete")
            enabled: panel.canChangeChosen
            onTriggered: panel.remove(panel.chosenAt)
        }
    }

    ShellMenu {
        id: rowMenu
        objectName: "stylesRowMenu"
        property string name: ""
        property int row: -1
        function show(entry, item, x, y) {
            rowMenu.name = entry.name
            rowMenu.row = entry.row
            rowMenu.popup(item, x, y)
        }
        ShellMenuItem {
            objectName: "stylesMenuApply"
            iconRole: "style-apply"
            text: qsTr("Apply to the selected lines")
            shortcutText: ShellMenus.keyText("Enter")
            enabled: rowMenu.name.length > 0 && panel.editor.editable && panel.editor.assFields
            onTriggered: panel.apply(rowMenu.name)
        }
        ShellMenuItem {
            objectName: "stylesMenuSelectLines"
            iconRole: "select-lines"
            text: qsTr("Select lines with this style")
            onTriggered: panel.app.selectLinesWithStyle(rowMenu.name)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "stylesMenuNew"
            iconRole: "add"
            text: qsTr("New style…")
            enabled: panel.available && panel.canChange
            onTriggered: panel.loadManager().newDocumentStyle()
        }
        ShellMenuItem {
            objectName: "stylesMenuEdit"
            enabled: panel.canChange
            iconRole: "edit"
            text: qsTr("Edit style…")
            onTriggered: panel.loadManager().editStyleAt(rowMenu.row)
        }
        ShellMenuItem {
            objectName: "stylesMenuDuplicate"
            enabled: panel.canChange
            iconRole: "duplicate"
            text: qsTr("Duplicate")
            onTriggered: panel.loadManager().duplicateDocumentStyle(rowMenu.row)
        }
        ShellMenuItem {
            objectName: "stylesMenuCopyToCatalog"
            enabled: panel.canChange
            iconRole: "copy-to-storage"
            text: qsTr("Copy to the catalogue…")
            onTriggered: panel.loadManager().copyStyleToCatalog(rowMenu.row)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "stylesMenuManager"
            iconRole: "styles"
            text: qsTr("Style manager")
            onTriggered: panel.loadManager().showAt(rowMenu.row)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "stylesMenuDelete"
            enabled: panel.canChange
            iconRole: "delete"
            text: qsTr("Delete")
            shortcutText: ShellMenus.keyText("Del")
            onTriggered: panel.remove(rowMenu.row)
        }
    }
}
