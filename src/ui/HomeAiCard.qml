pragma Translator: "HikariSub.Home"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

HomeCard {
    id: card
    required property HomePage home

    objectName: "homeAi"
    Accessible.name: heading.text

    RowLayout {
        spacing: 8
        Layout.fillWidth: true
        Icon { iconRole: "ai-assistant"; size: 16 }
        Label {
            id: heading
            text: qsTr("AI is off")
            font: card.home.titleFont
            Layout.fillWidth: true
        }
        IconToolButton {
            objectName: "homeAiClose"
            iconRole: "tab-close"
            text: qsTranslate("HikariSub.MainWindow", "Close")
            onClicked: card.home.closeAiCard()
        }
    }
    Label {
        text: qsTr("Translation help, review and the Agent panel. Nothing is sent until you turn it on.")
        font: card.home.bodyFont
        color: Theme.muted
        wrapMode: Text.Wrap
        Layout.fillWidth: true
    }
    Button {
        objectName: "homeAiTurnOn"
        flat: true
        Layout.leftMargin: -leftPadding
        text: qsTr("Turn on…")
        onClicked: card.home.aiTurnOnRequested()
    }
}
