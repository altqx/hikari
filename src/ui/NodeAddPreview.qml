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
    property int snippetNodes: 0
    readonly property var entry: row?.kind === "node" ? row.entry : null
    // qsTr in this binding drops pragma Translator once compiled, so the context is named.
    readonly property string snippetText: {
        if (row?.kind !== "snippet")
            return ""
        if (row.tier === "project")
            return qsTranslate("HikariSub.NodeEffects", "Saved in this project’s library. Its %n node(s) go in as one group.", "", snippetNodes)
        if (row.tier === "user")
            return qsTranslate("HikariSub.NodeEffects", "Saved in your library. Its %n node(s) go in as one group.", "", snippetNodes)
        //: %1 is the plugin's name
        return qsTranslate("HikariSub.NodeEffects", "From the plugin %1. Its %n node(s) go in as one group.", "", snippetNodes)
            .arg(row.plugin)
    }

    onRowChanged: scroller.contentY = 0

    Flickable {
        id: scroller
        objectName: "nodeAddPreviewScroller"
        visible: preview.row !== null
        anchors.fill: parent
        clip: true
        contentWidth: width
        contentHeight: column.implicitHeight + 24
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}
        ColumnLayout {
            id: column
            x: 12
            y: 12
            width: scroller.width - 24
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
                readonly property string source: preview.entry ? preview.entry.summary : preview.snippetText
                Layout.fillWidth: true
                text: CodeSpans.richText(source, Theme.raised)
                color: Theme.muted
                wrapMode: Text.Wrap
                textFormat: Text.RichText
                Accessible.name: CodeSpans.plain(source)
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
        }
    }

    component PortRow: RowLayout {
        id: port
        required property var modelData
        property bool output: false
        Layout.fillWidth: true
        Layout.leftMargin: 8
        Layout.rightMargin: 8
        Layout.preferredHeight: 24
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
