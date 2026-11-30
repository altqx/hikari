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
            policy: scroller.interactive ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
        }
        ColumnLayout {
            id: column
            width: scroller.width - (scroller.interactive ? bar.width : 0)
            spacing: 8
        }
    }
}
