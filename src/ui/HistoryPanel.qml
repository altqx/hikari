pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.MainWindow"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

FocusScope {
    id: history
    required property var editor
    property QtObject review: null
    property string documentName: ""
    property var target: null
    property var selectedFor: null
    signal escaped()
    readonly property size minimumBodySize: Qt.size(220, 160)
    readonly property bool onCurrentStep: historyList.currentIndex === editor.historyCursor

    onTargetChanged: {
        if (target !== selectedFor)
            selectCurrentStep()
        selectedFor = target
    }
    onVisibleChanged: if (visible) selectCurrentStep()

    function selectCurrentStep() {
        historyList.currentIndex = editor.historyCursor
        historyList.positionViewAtIndex(historyList.currentIndex, ListView.Contain)
    }
    function focusCurrentStep() {
        selectCurrentStep()
        historyList.forceActiveFocus()
    }
    function goToSelected() {
        if (historyList.currentIndex >= 0 && !onCurrentStep)
            editor.goToHistory(historyList.currentIndex)
    }
    // A FocusScope has no font of its own; the hidden fontSource Label gives the body font.
    function fontAt(size) {
        const base = fontSource.font
        const f = Qt.font({family: base.family})
        if (base.pointSize > 0)
            f.pointSize = base.pointSize * size / 13
        else
            f.pixelSize = Math.round(base.pixelSize * size / 13)
        return f
    }
    Label { id: fontSource; visible: false }
    Keys.onEscapePressed: history.escaped()

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12
        spacing: 8

        Label {
            objectName: "historyDocument"
            text: history.documentName
            visible: text.length > 0
            font.weight: Font.DemiBold
            elide: Text.ElideMiddle
            Layout.fillWidth: true
        }
        Label {
            objectName: "historyCount"
            text: history.editor.historySteps.length === 1 ? qsTr("1 step. Steps after the current one can be redone.")
                                                           : qsTr("%n steps. Steps after the current one can be redone.", "",
                                                                  history.editor.historySteps.length)
            color: Theme.muted
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Frame {
            padding: 1
            Layout.fillWidth: true
            Layout.fillHeight: true
            ListView {
                id: historyList
                objectName: "historyList"
                anchors.fill: parent
                clip: true
                focus: true
                model: history.editor.historySteps
                keyNavigationEnabled: true
                boundsBehavior: Flickable.StopAtBounds
                Accessible.role: Accessible.List
                Accessible.name: qsTr("History")
                ScrollBar.vertical: ScrollBar {}
                delegate: ItemDelegate {
                    id: step
                    required property int index
                    required property var modelData
                    readonly property string label: modelData.touched ? modelData.name + ", " + modelData.touched : modelData.name
                    readonly property bool current: index === history.editor.historyCursor
                    readonly property bool undone: index > history.editor.historyCursor
                    readonly property bool reviewed: history.review !== null && history.review.on
                    readonly property bool ai: reviewed && history.review.isAiStep(index)
                    readonly property int turnBefore: reviewed ? history.review.turnBefore(index) : 0
                    width: ListView.view.width
                    highlighted: ListView.isCurrentItem
                    focusPolicy: Qt.NoFocus
                    topPadding: 0
                    bottomPadding: 0
                    leftPadding: 8
                    rightPadding: 8
                    Accessible.role: Accessible.ListItem
                    Accessible.name: current ? qsTr("%1, current").arg(label) : label
                    Accessible.selected: highlighted
                    background: Rectangle {
                        color: step.current ? Theme.select : step.highlighted || step.hovered ? Theme.hover : "transparent"
                        border.width: step.highlighted && historyList.activeFocus ? 1 : 0
                        border.color: Theme.focus
                        Rectangle { visible: step.current; width: 3; height: parent.height; color: Theme.accent }
                    }
                    contentItem: ColumnLayout {
                        spacing: 0
                        RowLayout {
                            objectName: "historyCheckpoint"
                            visible: step.turnBefore > 0
                            spacing: 6
                            Layout.fillWidth: true
                            Layout.preferredHeight: 20
                            Icon {
                                iconRole: "checkpoint"
                                size: 12
                                color: Theme.muted
                                accentColor: Theme.muted
                            }
                            Label {
                                text: qsTranslate("HikariSub.Review", "Before turn %1").arg(step.turnBefore)
                                color: Theme.muted
                                font: history.fontAt(11)
                            }
                            Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Theme.line }
                        }
                        RowLayout {
                            spacing: 8
                            Layout.fillWidth: true
                            Layout.preferredHeight: 26
                            Label {
                                text: step.index + 1
                                color: step.undone ? Theme.disabled : Theme.muted
                                horizontalAlignment: Text.AlignRight
                                Layout.preferredWidth: 22
                            }
                            Icon {
                                objectName: "historyAiStep"
                                visible: step.ai
                                iconRole: "ai-assistant"
                                size: 14
                                color: step.undone ? Theme.disabled : IconTheme.normal
                                accentColor: step.undone ? Theme.disabled : IconTheme.accent
                                Accessible.name: qsTranslate("HikariSub.Review", "AI change")
                            }
                            Label {
                                text: step.modelData.name
                                color: step.undone ? Theme.disabled : Theme.text
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                            Label {
                                objectName: "historyTouched"
                                text: step.modelData.touched
                                visible: text.length > 0
                                color: step.undone ? Theme.disabled : step.current ? Theme.text : Theme.muted
                            }
                        }
                    }
                    onClicked: {
                        historyList.currentIndex = index
                        historyList.forceActiveFocus()
                    }
                    onDoubleClicked: history.editor.goToHistory(index)
                }
                Keys.onReturnPressed: history.goToSelected()
                Keys.onEnterPressed: history.goToSelected()
            }
        }
        PrimaryButton {
            objectName: "historyGo"
            text: qsTr("Go to step")
            enabled: historyList.currentIndex >= 0 && !history.onCurrentStep
            onClicked: history.goToSelected()
        }
    }
}
