pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.Conversion"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

DialogWindow {
    id: question
    objectName: "resolutionQuestion"
    dialogId: "resolutionQuestion"
    title: qsTr("Open video")
    modal: true
    defaultButton: answerButton

    property var sizes: ({})
    property string chosen: "resample"
    property int previewKey: 0
    readonly property int subsWidth: sizes.subsWidth ?? 0
    readonly property int subsHeight: sizes.subsHeight ?? 0
    readonly property int videoWidth: sizes.videoWidth ?? 0
    readonly property int videoHeight: sizes.videoHeight ?? 0
    readonly property bool sameShape: sizes.sameShape === true
    readonly property bool grows: (videoWidth / Math.max(1, subsWidth) + videoHeight / Math.max(1, subsHeight)) / 2 > 1
    readonly property var choices: {
        const list = [
            { id: "resample", name: qsTr("Resample"), badge: qsTr("Recommended"),
              text: sameShape ? qsTr("Fit the subtitles to the video. Everything keeps its size and place on the picture, and new positions use the video’s pixels.")
                              : qsTr("Fit the subtitles to the video. Signs stay on what they mark; text keeps its proportions.") },
            { id: "keep", name: qsTr("Keep as is"),
              text: sameShape ? qsTr("Change nothing. They still fit this video when it plays, but positions you add are in the old size.")
                    : sizes.shape === "wider" ? qsTr("Change nothing. The picture is wider, so the player stretches the subtitles sideways.")
                                              : qsTr("Change nothing. The picture is taller, so the player stretches the subtitles upwards.") }
        ]
        if (!sameShape)
            list.push({ id: "stretch", name: qsTr("Resample and stretch"),
                        text: qsTr("Fit them and stretch the text with the picture. For a video that is the same picture, stretched.") })
        list.push({ id: "sizeOnly", name: qsTr("Change the size only"), warning: true,
                    text: sameShape ? (grows ? qsTr("Only the file’s size changes. Text gets smaller and signs slide up and left, off what they mark.")
                                             : qsTr("Only the file’s size changes. Text gets bigger and signs slide down and right, off what they mark."))
                                    : (grows ? qsTr("Only the file’s size changes. Text gets smaller and signs slide off what they mark.")
                                             : qsTr("Only the file’s size changes. Text gets bigger and signs slide off what they mark.")) })
        return list
    }
    readonly property var chosenChoice: choices.find(c => c.id === chosen) ?? choices[0]

    signal answered(string choice, bool setLayout, bool dontAsk)

    function ask(asked) {
        sizes = asked
        chosen = "resample"
        layoutBox.checked = true
        dontAskBox.checked = false
        ++previewKey
        open()
    }
    function caseText() {
        switch (sizes.shape) {
        case "bigger": {
            const factor = Math.round((videoWidth / Math.max(1, subsWidth) + videoHeight / Math.max(1, subsHeight)) * 5) / 10
            if (factor === 2)
                return qsTr("The video is the same shape as the subtitles, twice the size.")
            if (factor > 2)
                return qsTr("The video is the same shape as the subtitles, %1 times the size.")
                           .arg(factor.toLocaleString(Qt.locale(), "f", Number.isInteger(factor) ? 0 : 1))
            return qsTr("The video is the same shape as the subtitles, %1 % bigger.").arg(sizes.percent)
        }
        case "smaller": return qsTr("The video is the same shape as the subtitles, %1 % smaller.").arg(sizes.percent)
        case "wider": return qsTr("The video is wider than the picture the subtitles were made for.")
        }
        return qsTr("The video is taller than the picture the subtitles were made for.")
    }
    function previewOf(choice, width) {
        return "image://resolutionpreview/" + choice + "?subs=" + subsWidth + "x" + subsHeight
               + "&video=" + videoWidth + "x" + videoHeight
               + "&line=" + encodeURIComponent(qsTr("A line of dialogue"))
               + "&sign=" + encodeURIComponent(qsTr("Sign"))
               + "&width=" + width + "&key=" + previewKey
    }
    function answer(choice) {
        answered(choice, layoutBox.visible && layoutBox.checked, dontAskBox.checked)
    }

    onAccepted: answer(chosen)
    onRejected: answered("keep", false, false)

    RowLayout {
        spacing: 16
        Layout.fillWidth: true
        Icon {
            iconRole: "notice-info"
            size: 32
            color: IconTheme.normal
            accentColor: IconTheme.accent
            Layout.alignment: Qt.AlignTop
        }
        ColumnLayout {
            spacing: 4
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            Label {
                objectName: "resolutionQuestionCase"
                text: question.caseText()
                font: question.fontAt(13, Font.DemiBold)
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Label {
                objectName: "resolutionQuestionSizes"
                text: qsTr("Video %1 × %2. The subtitles were laid out for %3 × %4.")
                          .arg(question.videoWidth, question.videoHeight, question.subsWidth, question.subsHeight)
                color: Theme.muted
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Label {
                text: qsTr("Choose how the subtitles fit it.")
                wrapMode: Text.Wrap
                Layout.topMargin: 8
                Layout.fillWidth: true
            }
        }
        Frame {
            objectName: "resolutionQuestionAsMade"
            padding: 6
            Layout.alignment: Qt.AlignTop
            background: Rectangle { color: Theme.field; border.color: Theme.line; radius: Theme.radius }
            ColumnLayout {
                spacing: 4
                Label {
                    text: qsTr("As made, on a %1 × %2 video").arg(question.subsWidth, question.subsHeight)
                    color: Theme.muted
                    font: question.fontAt(11)
                }
                Image {
                    source: question.visible ? question.previewOf("asMade", 160) : ""
                    cache: false
                    Layout.preferredWidth: 160
                    Layout.preferredHeight: 160 * question.subsHeight / Math.max(1, question.subsWidth)
                }
            }
        }
    }

    GridLayout {
        id: cards
        columns: 2
        columnSpacing: 12
        rowSpacing: 12
        Layout.topMargin: 16
        Layout.fillWidth: true
        Repeater {
            model: question.choices
            delegate: AbstractButton {
                id: card
                required property var modelData
                readonly property bool isChosen: question.chosen === modelData.id
                objectName: "resolutionChoice_" + modelData.id
                text: modelData.name
                activeFocusOnTab: true
                padding: 10
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                Layout.alignment: Qt.AlignTop
                Accessible.role: Accessible.RadioButton
                Accessible.name: text
                Accessible.description: modelData.text
                Accessible.checked: isChosen
                onClicked: question.chosen = modelData.id
                onDoubleClicked: question.accept()
                background: Rectangle {
                    radius: 6
                    color: card.isChosen ? Theme.select : card.hovered ? Theme.raised : Theme.field
                    border.color: card.isChosen ? Theme.accent : Theme.line
                    border.width: card.isChosen ? 2 : 1
                    FocusRing { control: card; radius: 6 }
                }
                contentItem: ColumnLayout {
                    spacing: 6
                    Image {
                        objectName: "resolutionPreview_" + card.modelData.id
                        source: question.visible ? question.previewOf(card.modelData.id, 280) : ""
                        cache: false
                        fillMode: Image.PreserveAspectFit
                        Layout.fillWidth: true
                        Layout.preferredHeight: width * question.videoHeight / Math.max(1, question.videoWidth)
                    }
                    RowLayout {
                        spacing: 6
                        RadioButton {
                            checked: card.isChosen
                            text: card.modelData.name
                            focusPolicy: Qt.NoFocus
                            font.weight: Font.DemiBold
                            onClicked: question.chosen = card.modelData.id
                            Accessible.ignored: true
                        }
                        Icon {
                            visible: card.modelData.warning === true
                            iconRole: "notice-warning"
                            size: 16
                            color: Theme.warning
                            accentColor: Theme.warning
                        }
                        Label {
                            visible: (card.modelData.badge ?? "").length > 0
                            text: card.modelData.badge ?? ""
                            color: Theme.accent
                            font: question.fontAt(11, Font.DemiBold)
                            leftPadding: 6
                            rightPadding: 6
                            background: Rectangle { color: "transparent"; radius: 3; border.color: Theme.accent }
                        }
                        Item { Layout.fillWidth: true }
                    }
                    Label {
                        text: card.modelData.text
                        color: card.isChosen ? Theme.text : Theme.muted
                        font: question.fontAt(12)
                        wrapMode: Text.Wrap
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }

    CheckBox {
        id: layoutBox
        objectName: "resolutionQuestionSetLayout"
        visible: question.sizes.missingLayout === true
        text: qsTr("Also set the layout resolution to the video’s (%1 × %2)").arg(question.videoWidth, question.videoHeight)
        Layout.topMargin: 8
        Layout.leftMargin: -leftPadding
    }

    leadingActions: CheckBox {
        id: dontAskBox
        objectName: "resolutionQuestionDontAsk"
        text: qsTr("Don’t ask again")
    }
    buttons: [
        PrimaryButton {
            id: answerButton
            objectName: "resolutionQuestionAnswer"
            text: question.chosenChoice.name
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            onClicked: question.accept()
        }
    ]
}
