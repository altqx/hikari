import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Rectangle {
    id: card
    default property alias content: column.data
    property alias spacing: column.spacing
    property real padding: 12
    property color boundary: Theme.line
    readonly property real naturalHeight: column.implicitHeight + 2 * padding
    readonly property real contentWidth: column.width
    readonly property bool scrolls: scroller.interactive

    implicitHeight: naturalHeight
    color: Theme.panel
    border.color: boundary
    radius: Theme.popupRadius
    clip: true
    Accessible.role: Accessible.Grouping

    Flickable {
        id: scroller
        anchors.fill: parent
        anchors.margins: card.padding
        contentWidth: width
        contentHeight: column.implicitHeight
        interactive: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds
        clip: interactive
        ScrollBar.vertical: ScrollBar {
            id: bar
            objectName: "homeCardScrollBar"
            parent: card
            anchors.top: scroller.top
            anchors.bottom: scroller.bottom
            anchors.left: scroller.right
            anchors.leftMargin: Math.max(0, (card.padding - width) / 2)
            policy: scroller.interactive ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
        }
        ColumnLayout {
            id: column
            width: scroller.width
            spacing: 8
        }
    }
}
