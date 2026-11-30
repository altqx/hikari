import QtQuick
import QtQuick.Controls
import QtQuick.Templates as T
import QtQuick.Layouts
import Hikari.Ui

Rectangle {
    id: group
    property var choices: []
    property int currentIndex: 0
    property bool wrapsLabels: false
    // Every cell is as wide as the widest, so this is the width at which no label is cut.
    readonly property real uniformWidth: {
        let widest = 0
        for (let i = 0; i < cells.count; ++i) {
            const cell = cells.itemAt(i)
            if (cell)
                widest = Math.max(widest, cell.implicitWidth)
        }
        return widest * cells.count + 2
    }
    signal activated(int index)

    implicitWidth: row.implicitWidth + 2
    implicitHeight: wrapsLabels ? Math.max(Theme.controlHeight, row.implicitHeight + 2) : Theme.controlHeight
    radius: Theme.radius
    color: "transparent"
    border.width: 1
    border.color: enabled ? Theme.control : Theme.line
    Accessible.role: Accessible.Grouping

    RowLayout {
        id: row
        anchors.fill: parent
        anchors.margins: 1
        spacing: 0
        uniformCellSizes: true
        Repeater {
            id: cells
            model: group.choices
            T.AbstractButton {
                id: choice
                required property var modelData
                required property int index
                objectName: modelData.name || ""
                text: modelData.text
                enabled: modelData.enabled === undefined || modelData.enabled
                checkable: false
                checked: index === group.currentIndex
                focusPolicy: Qt.StrongFocus
                Layout.fillWidth: true
                Layout.fillHeight: true
                readonly property string iconRole: modelData.iconRole || ""
                implicitWidth: Math.ceil(Math.max(label.implicitWidth, boldText.implicitWidth)) + 20
                               + (iconRole.length > 0 ? glyph.size + content.spacing : 0)
                implicitHeight: label.implicitHeight + 6
                Accessible.role: Accessible.RadioButton
                Accessible.name: text
                Accessible.checkable: true
                Accessible.checked: checked
                ToolTip.visible: hovered && (modelData.tip || "").length > 0
                // ToolTip auto-detects rich text; word joiners after "<" keep the tip plain.
                ToolTip.text: (modelData.tip || "").replace(/</g, "<\u2060").replace(/&lt;/g, "&\u2060lt;")
                onClicked: {
                    if (index !== group.currentIndex)
                        group.activated(index)
                }
                background: Rectangle {
                    readonly property real corner: Math.max(0, group.radius - 1)
                    readonly property bool leading: choice.index === 0
                    readonly property bool trailing: choice.index === group.choices.length - 1
                    topLeftRadius: (choice.mirrored ? trailing : leading) ? corner : 0
                    bottomLeftRadius: topLeftRadius
                    topRightRadius: (choice.mirrored ? leading : trailing) ? corner : 0
                    bottomRightRadius: topRightRadius
                    color: choice.checked ? Theme.select : choice.down ? Theme.raised
                         : choice.hovered && choice.enabled ? Color.transparent(Theme.raised, 0.6)
                         : "transparent"
                    Rectangle {
                        visible: choice.index > 0
                        width: 1
                        height: parent.height
                        x: choice.mirrored ? parent.width - 1 : 0
                        color: group.enabled ? Theme.control : Theme.line
                    }
                    Rectangle {
                        visible: choice.checked
                        width: parent.width
                        height: 2
                        anchors.bottom: parent.bottom
                        color: Theme.accent
                    }
                    FocusRing { control: choice }
                }
                Label {
                    id: boldText
                    visible: false
                    textFormat: Text.PlainText
                    text: choice.text
                    font.weight: Font.DemiBold
                }
                contentItem: Item {
                    RowLayout {
                        id: content
                        anchors.centerIn: parent
                        width: Math.min(implicitWidth, parent.width)
                        spacing: 6
                        Icon {
                            id: glyph
                            visible: choice.iconRole.length > 0
                            iconRole: choice.iconRole
                            enabled: choice.enabled
                        }
                        Label {
                            id: label
                            textFormat: Text.PlainText
                            text: choice.text
                            font.weight: choice.checked ? Font.DemiBold : Font.Normal
                            color: choice.enabled ? Theme.text : Theme.disabled
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            wrapMode: group.wrapsLabels ? Text.Wrap : Text.NoWrap
                            maximumLineCount: group.wrapsLabels ? 2 : undefined
                            elide: Text.ElideRight
                            Layout.preferredWidth: Math.ceil(Math.max(implicitWidth, boldText.implicitWidth))
                            Layout.minimumWidth: 0
                            Layout.fillWidth: true
                        }
                    }
                }
            }
        }
    }
}
