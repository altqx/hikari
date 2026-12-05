import QtQuick
import QtQuick.Controls
import QtQuick.Templates as T
import Hikari.Ui

T.Button {
    id: button
    property int joinedEdges: 0
    property bool quiet: false
    readonly property bool filled: enabled && !quiet
    implicitWidth: Math.max(80, implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(Theme.controlHeight, implicitContentHeight + topPadding + bottomPadding)
    topPadding: 3
    bottomPadding: 3
    leftPadding: 12
    rightPadding: 12
    focusPolicy: Qt.StrongFocus
    background: Rectangle {
        color: !button.filled ? (!button.enabled ? "transparent" : button.down ? Theme.pressed : button.hovered ? Theme.hover : "transparent")
             : button.down ? Color.darker(Theme.accent, Theme.dark ? 1.25 : 1.35)
             : button.hovered ? Color.darker(Theme.accent, Theme.dark ? 1.1 : 1.15)
             : Theme.accent
        border.width: button.filled ? 0 : 1
        border.color: Theme.line
        radius: Theme.radius
        topLeftRadius: button.joinedEdges & Qt.LeftEdge ? 0 : radius
        bottomLeftRadius: topLeftRadius
        topRightRadius: button.joinedEdges & Qt.RightEdge ? 0 : radius
        bottomRightRadius: topRightRadius
        Rectangle {
            objectName: "primaryButtonJoinedPatch"
            // Drawn over the rounded edge: GL antialiasing blends that edge with what lies behind, a line down the seam.
            visible: button.joinedEdges !== 0 && button.filled
            antialiasing: false
            x: button.joinedEdges & Qt.LeftEdge ? 0 : parent.width - width
            width: Math.min(parent.radius, parent.width)
            height: parent.height
            color: parent.color
        }
        FocusRing { control: button }
        Rectangle {
            objectName: "primaryButtonDivider"
            visible: (button.joinedEdges & Qt.LeftEdge) !== 0 && button.filled
            width: 1
            height: parent.height - 10
            anchors.verticalCenter: parent.verticalCenter
            color: Theme.highContrast ? Theme.onAccent : Color.transparent(Theme.onAccent, 0.4)
        }
    }
    contentItem: Label {
        text: button.text
        font.weight: Font.DemiBold
        color: button.filled ? Theme.onAccent : button.enabled ? Theme.text : Theme.disabled
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
}
