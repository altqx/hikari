pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.SelectLines"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

DialogWindow {
    id: dialog
    objectName: "selectLinesDialog"
    required property var app
    settings: app.settings
    property ToastStack notices: null
    dialogId: "selectLines"
    title: qsTr("Select lines")
    defaultButton: runButton
    initialFocus: findText
    property var recent: []
    Component.onCompleted: IconTheme.setWindowIcon(dialog, "select-lines")

    readonly property var fieldNames: [qsTr("Text"), qsTr("Style"), qsTr("Actor"), qsTr("Effect"), qsTr("Start time"),
                                       qsTr("End time"), qsTr("Overlapping lines")]
    readonly property bool byOverlap: fields.currentIndex === fieldNames.length - 1
    function openDialog() {
        const s = app.openSelectLines()
        withChoice.currentIndex = s.with ? 0 : 1
        matchCase.checked = s.matchCase
        match.currentIndex = s.match
        fields.currentIndex = s.field
        dialogues.checked = s.dialogues
        comments.checked = s.comments
        modes.currentIndex = s.mode
        actions.currentIndex = s.action
        recent = s.recent
        findText.editText = recent.length > 0 ? recent[0] : ""
        open()
        findText.forceActiveFocus()
    }
    function searchSettings() {
        return {find: findText.editText, with: withChoice.currentIndex === 0, matchCase: matchCase.checked,
                match: match.currentIndex, field: fields.currentIndex, dialogues: dialogues.checked,
                comments: comments.checked, mode: modes.currentIndex, action: actions.currentIndex}
    }
    function run(allTabs) {
        const text = findText.editText
        const message = app.selectLines(searchSettings(), allTabs)
        recent = app.selectLinesSettings().recent
        findText.editText = text
        if (notices && message.length > 0)
            notices.post("info", qsTr("Select lines"), message)
    }
    onVisibleChanged: if (!visible) app.saveSelectLinesSettings(searchSettings())

    component RowLabel: Label {
        Layout.preferredWidth: 72
        Layout.alignment: Qt.AlignVCenter
    }

    GridLayout {
        columns: 2
        columnSpacing: 8
        rowSpacing: 10
        Layout.fillWidth: true

        RowLabel { text: qsTr("Find") }
        RowLayout {
            spacing: 8
            SegmentedButtons {
                id: withChoice
                objectName: "selectWithChoice"
                choices: [{ text: qsTr("With"), name: "selectWith" }, { text: qsTr("Without"), name: "selectWithout" }]
                Accessible.name: qsTr("Lines with or without the text")
                onActivated: index => currentIndex = index
            }
            ComboBox {
                id: findText
                objectName: "selectFindText"
                editable: true
                enabled: !dialog.byOverlap
                model: dialog.recent
                Layout.fillWidth: true
                Layout.minimumWidth: 214
                Accessible.name: qsTr("Search text")
                // An editable ComboBox takes Enter before the window's default button sees it.
                Keys.onReturnPressed: dialog.run(false)
                Keys.onEnterPressed: dialog.run(false)
            }
            IconToolButton {
                id: selectChooseStylesButton
                objectName: "selectChooseStyles"
                iconRole: "styles"
                text: qsTr("Choose styles")
                onClicked: {
                    stylesChooser.before = { text: findText.editText, field: fields.currentIndex, match: match.currentIndex }
                    stylesChooser.openFor(selectChooseStylesButton, dialog.app.styleNames(), [], { counts: dialog.app.styleLineCounts() })
                }
            }
        }

        Item { implicitWidth: 1 }
        RowLayout {
            spacing: 18
            SegmentedButtons {
                id: match
                objectName: "selectMatch"
                enabled: !dialog.byOverlap
                choices: [{ text: qsTr("Contains"), name: "selectMatch0" }, { text: qsTr("Exact match"), name: "selectMatch1" },
                          { text: qsTr("Regular expressions"), name: "selectMatch2" }]
                Accessible.name: qsTr("Match")
                onActivated: index => currentIndex = index
            }
            CheckBox { id: matchCase; objectName: "selectMatchCase"; text: qsTr("Match case"); enabled: !dialog.byOverlap }
        }

        RowLabel { text: qsTr("In") }
        ComboBox {
            id: fields
            objectName: "selectField"
            readonly property int overlapping: dialog.fieldNames.length - 1
            readonly property int iconSpace: chosenIcon.size + 6
            readonly property bool showsIcon: currentIndex === overlapping
            model: dialog.fieldNames
            Accessible.name: qsTr("In field")
            Layout.preferredWidth: 214
            leftPadding: (mirrored ? 26 : 8) + (showsIcon && !mirrored ? iconSpace : 0)
            rightPadding: (mirrored ? 8 : 26) + (showsIcon && mirrored ? iconSpace : 0)
            Icon {
                id: chosenIcon
                visible: fields.showsIcon
                iconRole: "select-overlapping"
                enabled: fields.enabled
                x: fields.mirrored ? fields.width - 8 - width : 8
                anchors.verticalCenter: parent.verticalCenter
            }
            delegate: ItemDelegate {
                id: field
                required property int index
                required property string modelData
                width: ListView.view ? ListView.view.width : implicitWidth
                implicitHeight: 24
                highlighted: fields.highlightedIndex === index
                background: Rectangle {
                    visible: field.highlighted || field.down
                    color: Theme.select
                }
                contentItem: RowLayout {
                    spacing: 6
                    Icon {
                        visible: field.index === fields.overlapping
                        iconRole: "select-overlapping"
                    }
                    Label {
                        text: field.modelData
                        font.weight: fields.currentIndex === field.index ? Font.DemiBold : Font.Normal
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
            }
        }

        RowLabel { text: qsTr("Lines") }
        RowLayout {
            spacing: 18
            CheckBox { id: dialogues; objectName: "selectDialogues"; text: qsTr("Dialogue") }
            CheckBox { id: comments; objectName: "selectComments"; text: qsTr("Comments") }
        }

        RowLabel { text: qsTr("Selection") }
        SegmentedButtons {
            id: modes
            objectName: "selectMode"
            choices: [{ text: qsTr("Select"), name: "selectMode0" }, { text: qsTr("Add to selection"), name: "selectMode1" },
                      { text: qsTr("Deselect"), name: "selectMode2" },
                      { text: qsTr("Intersect with selection"), name: "selectMode3" }]
            Accessible.name: qsTr("Selection")
            Layout.fillWidth: true
            onActivated: index => currentIndex = index
        }

        RowLabel { text: qsTr("Then") }
        ComboBox {
            id: actions
            objectName: "selectAction"
            model: [qsTr("Do nothing"), qsTr("Copy"), qsTr("Cut"), qsTr("Move to beginning"), qsTr("Move to end"),
                    qsTr("Set as comment"), qsTr("Delete")]
            Accessible.name: qsTr("Action")
            Layout.preferredWidth: 214
        }
    }

    leadingActions: [
        Button {
            objectName: "selectRunAllTabs"
            text: qsTr("Select in all tabs")
            onClicked: dialog.run(true)
        }
    ]
    buttons: [
        PrimaryButton {
            id: runButton
            objectName: "selectRun"
            text: qsTr("Select")
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            onClicked: dialog.run(false)
        },
        Button {
            objectName: "selectClose"
            text: qsTr("Close")
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            onClicked: dialog.close()
        }
    ]

    ChooseStyles {
        id: stylesChooser
        objectName: "selectStylesChooser"
        property var before: null
        onChanged: (names, reverted) => {
            if (reverted && before) {
                findText.editText = before.text
                fields.currentIndex = before.field
                match.currentIndex = before.match
            } else {
                findText.editText = dialog.app.selectStylesPattern(names)
                fields.currentIndex = 1
                match.currentIndex = 2
            }
        }
    }
}
