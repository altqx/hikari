pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.LuaTrust"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Rectangle {
    id: bar
    property string asking
    signal trustRequested()
    signal guideRequested()

    implicitHeight: visible ? 34 : 0
    color: Theme.highContrast ? Theme.panel : Qt.tint(Theme.panel, Qt.alpha(Theme.warning, 0.16))
    border.width: Theme.highContrast ? 1 : 0
    border.color: Theme.warning
    Accessible.role: Accessible.AlertMessage
    Accessible.name: message.text

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 10
        anchors.rightMargin: 6
        spacing: 8
        Icon {
            iconRole: "notice-warning"
            size: 16
            color: Theme.warning
            accentColor: Theme.warning
        }
        Label {
            id: message
            objectName: "luaTrustText"
            Layout.fillWidth: true
            elide: Text.ElideRight
            color: Theme.text
            textFormat: Text.PlainText
            text: qsTr("This file runs Lua code with your rights.")
            ToolTip.visible: truncated && hover.hovered
            ToolTip.text: text
            HoverHandler {
                id: hover
            }
        }
        PrimaryButton {
            objectName: "luaTrustPreview"
            text: qsTr("Preview")
            onClicked: bar.trustRequested()
        }
        Button {
            id: detailsButton
            objectName: "luaTrustDetails"
            flat: true
            text: qsTr("Details")
            down: details.visible
            onClicked: details.openAt(detailsButton, bar)
        }
    }

    Popover {
        id: details
        objectName: "luaTrustDetailsPopover"
        title: qsTr("Lua trust")
        showTitle: true
        Label {
            objectName: "luaTrustAllows"
            Layout.preferredWidth: 320
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: qsTr("Trusting the file lets its Lua code run when you preview and apply. It runs with your rights, so it can read, change and delete your files.")
        }
        Label {
            objectName: "luaTrustAsking"
            visible: bar.asking !== ""
            Layout.preferredWidth: 320
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: bar.asking
        }
        LinkButton {
            objectName: "luaTrustGuide"
            iconRole: "help"
            text: qsTr("Lua trust in the guide")
            onClicked: {
                details.keep()
                bar.guideRequested()
            }
        }
    }
}
