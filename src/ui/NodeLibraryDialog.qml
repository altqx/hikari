pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

DialogWindow {
    id: dialog
    objectName: "nodeLibraryDialog"
    required property NodeEffectsController controller
    title: qsTr("Manage library")
    dialogId: "nodeLibrary"
    modal: true
    initialFocus: list
    defaultButton: closeButton
    readonly property var rows: {
        const out = []
        for (const tier of controller.library)
            for (const name of tier.graphs)
                out.push({ tier: tier.tier, name: name })
        return out
    }
    readonly property var current: list.currentIndex >= 0 && list.currentIndex < rows.length ? rows[list.currentIndex] : null
    property bool renaming: false
    property string newName: ""
    property string refusal: ""
    readonly property string problem: renaming && current ? controller.libraryNameProblem(current.tier, current.name, newName.trim())
                                                          : refusal

    function show() {
        renaming = false
        refusal = ""
        list.currentIndex = rows.length > 0 ? 0 : -1
        open()
        list.forceActiveFocus()
    }
    function select(tier, name) {
        list.currentIndex = rows.findIndex(r => r.tier === tier && r.name === name)
    }
    function startRename() {
        if (!current)
            return
        newName = current.name
        refusal = ""
        renaming = true
    }
    function endRename() {
        renaming = false
        list.forceActiveFocus()
    }
    function rename() {
        if (!current || problem.length > 0)
            return
        const row = current
        const name = newName.trim()
        endRename()
        if (name !== row.name && controller.renameInLibrary(row.tier, row.name, name))
            select(row.tier, name)
    }
    function askDelete() {
        if (!current)
            return
        const row = current
        messages.ask({
            title: qsTr("Delete from the library"),
            text: qsTr("Delete “%1” from the library?").arg(row.name),
            detail: qsTr("Files that use it keep their own copy."),
            severity: "warning",
            choices: [
                { id: "delete", text: qsTr("Delete"), role: "destructive" },
                { id: "cancel", text: qsTr("Cancel"), role: "reject", isDefault: true }
            ]
        }, answer => {
            if (answer !== "delete")
                return
            const at = dialog.rows.findIndex(r => r.tier === row.tier && r.name === row.name)
            dialog.controller.removeFromLibrary(row.tier, row.name)
            list.currentIndex = Math.min(at, dialog.rows.length - 1)
        })
    }
    function move() {
        if (!current)
            return
        const row = current
        const to = row.tier === "project" ? "user" : "project"
        refusal = ""
        if (controller.moveInLibrary(row.tier, row.name))
            select(to, row.name)
        else
            refusal = to === "project" ? qsTr("This project already has “%1”. Rename one of them, then move it.").arg(row.name)
                                       : qsTr("Yours already has “%1”. Rename one of them, then move it.").arg(row.name)
    }
    onCurrentChanged: {
        renaming = false
        refusal = ""
    }

    MessageHost {
        id: messages
        objectName: "nodeLibraryMessages"
        settings: dialog.settings
    }

    Frame {
        padding: 1
        Layout.preferredWidth: 360
        Layout.preferredHeight: 240
        background: Rectangle { color: Theme.field; border.color: Theme.line }
        ListView {
            id: list
            objectName: "nodeLibraryList"
            anchors.fill: parent
            clip: true
            model: dialog.rows
            keyNavigationEnabled: !dialog.renaming
            activeFocusOnTab: true
            highlightMoveDuration: 0
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Saved graphs")
            Keys.onShortcutOverride: event => event.accepted = event.modifiers === Qt.NoModifier
                                                               && (event.key === Qt.Key_Delete || event.key === Qt.Key_F2)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Delete) {
                    dialog.askDelete()
                    event.accepted = true
                } else if (event.key === Qt.Key_F2) {
                    dialog.startRename()
                    event.accepted = true
                }
            }
            delegate: Column {
                id: slot
                required property var modelData
                required property int index
                width: ListView.view.width
                MenuHeading {
                    readonly property var before: slot.index > 0 ? dialog.rows[slot.index - 1] : null
                    visible: dialog.controller.hasProjectLibrary && (!before || before.tier !== slot.modelData.tier)
                    text: slot.modelData.tier === "project" ? qsTr("This project") : qsTr("Yours")
                }
                ItemDelegate {
                    id: row
                    readonly property var modelData: slot.modelData
                    readonly property int index: slot.index
                    readonly property bool editing: highlighted && dialog.renaming
                    objectName: "nodeLibraryRow_" + slot.index
                    width: slot.width
                    height: 32
                    highlighted: slot.ListView.isCurrentItem
                    focusPolicy: Qt.NoFocus
                    onClicked: list.currentIndex = index
                    onDoubleClicked: dialog.startRename()
                    Accessible.role: Accessible.ListItem
                    Accessible.name: modelData.name
                    Accessible.selected: highlighted
                    background: Rectangle {
                        color: row.highlighted ? Theme.select : "transparent"
                        Rectangle { visible: row.highlighted; width: 3; height: parent.height; color: Theme.accent }
                    }
                    contentItem: RowLayout {
                        spacing: 4
                        Label {
                            visible: !row.editing
                            Layout.fillWidth: true
                            text: row.modelData.name
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }
                        TextField {
                            id: nameField
                            objectName: row.editing ? "nodeLibraryName" : ""
                            visible: row.editing
                            text: dialog.newName
                            Layout.fillWidth: true
                            Accessible.name: qsTr("Name")
                            Accessible.description: dialog.problem
                            onVisibleChanged: if (visible) { forceActiveFocus(); selectAll() }
                            onTextEdited: dialog.newName = text
                            Keys.onReturnPressed: event => { event.accepted = true; dialog.rename() }
                            Keys.onEnterPressed: event => { event.accepted = true; dialog.rename() }
                            Keys.onEscapePressed: event => { event.accepted = true; dialog.endRename() }
                        }
                        Button {
                            objectName: row.highlighted ? "nodeLibraryMove" : ""
                            visible: row.highlighted && !row.editing && dialog.controller.hasProjectLibrary
                            flat: true
                            focusPolicy: Qt.NoFocus
                            text: row.modelData.tier === "project" ? qsTr("Move to yours") : qsTr("Move to project")
                            onClicked: dialog.move()
                        }
                        IconToolButton {
                            objectName: row.highlighted ? "nodeLibraryRename" : ""
                            visible: row.highlighted && !row.editing
                            iconRole: "edit"
                            text: qsTr("Rename…")
                            tip: qsTr("Rename") + " (" + ShellMenus.keyText("F2") + ")"
                            focusPolicy: Qt.NoFocus
                            onClicked: dialog.startRename()
                        }
                        IconToolButton {
                            objectName: row.highlighted ? "nodeLibraryDelete" : ""
                            visible: row.highlighted && !row.editing
                            iconRole: "delete"
                            text: qsTr("Delete")
                            focusPolicy: Qt.NoFocus
                            onClicked: dialog.askDelete()
                        }
                    }
                }
            }
        }
    }
    RowLayout {
        visible: dialog.problem.length > 0
        Layout.maximumWidth: 360
        spacing: 8
        Label {
            objectName: "nodeLibraryProblem"
            text: dialog.problem
            color: Theme.danger
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Accessible.role: Accessible.AlertMessage
        }
        Button {
            objectName: "nodeLibraryRefusalRename"
            visible: dialog.refusal.length > 0 && !dialog.renaming
            text: qsTr("Rename")
            onClicked: dialog.startRename()
        }
    }
    buttons: [
        PrimaryButton {
            id: closeButton
            objectName: "nodeLibraryClose"
            text: qsTr("Close")
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            onClicked: dialog.close()
        }
    ]
}
