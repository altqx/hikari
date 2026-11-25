pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Item {
    id: preview
    // A row of the Add popup: {kind: "node", entry} or {kind: "snippet", title}; null shows nothing.
    property var row: null
    property string tierTitle: ""
    readonly property var entry: row?.kind === "node" ? row.entry : null

    ColumnLayout {
        visible: preview.row !== null
        anchors.fill: parent
        anchors.margins: 12
        spacing: 8
        Label {
            objectName: "nodeAddPreviewTitle"
            Layout.fillWidth: true
            text: preview.row?.title ?? ""
            font.bold: true
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
        Label {
            objectName: "nodeAddPreviewSummary"
            Layout.fillWidth: true
            text: preview.entry ? preview.entry.summary
                                //: The Add popup's preview of a snippet: "A graph from Yours. Its nodes go in as one group."
                                : preview.row ? qsTr("A graph from %1. Its nodes go in as one group.").arg(preview.tierTitle) : ""
            color: Theme.muted
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
        }
        Rectangle {
            objectName: "nodeAddPreviewCard"
            visible: preview.entry !== null
            Layout.fillWidth: true
            implicitHeight: card.implicitHeight + 1
            radius: 6
            color: Theme.raised
            border.width: 1
            border.color: Theme.line
            ColumnLayout {
                id: card
                anchors.left: parent.left
                anchors.right: parent.right
                spacing: 0
                Label {
                    Layout.fillWidth: true
                    Layout.margins: 8
                    text: preview.entry?.title ?? ""
                    font.bold: true
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 1
                    color: Theme.line
                }
                Repeater {
                    model: preview.entry?.inputs ?? []
                    delegate: PortRow { output: false }
                }
                Repeater {
                    model: preview.entry?.outputs ?? []
                    delegate: PortRow { output: true }
                }
                Item { implicitHeight: 4 }
            }
        }
        Item { Layout.fillHeight: true }
    }

    component PortRow: RowLayout {
        id: port
        required property var modelData
        property bool output: false
        Layout.fillWidth: true
        Layout.leftMargin: 8
        Layout.rightMargin: 8
        implicitHeight: 22
        spacing: 6
        layoutDirection: output ? Qt.RightToLeft : Qt.LeftToRight
        Rectangle {
            implicitWidth: 8
            implicitHeight: 8
            radius: 4
            color: Theme.ports[port.modelData.type] ?? Theme.muted
        }
        Label {
            Layout.fillWidth: true
            horizontalAlignment: port.output ? Text.AlignRight : Text.AlignLeft
            text: port.modelData.name
            color: Theme.muted
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
    }
}
