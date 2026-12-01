import QtQuick
import Hikari.Ui

Item {
    id: line
    property real progress: 0
    property alias fillName: fill.objectName
    readonly property real shown: progress < 0 ? 1 : Math.max(0, Math.min(1, progress))
    readonly property real gap: Theme.highContrast && shown > 0 && shown < 1 ? 2 : 0
    implicitHeight: 2

    Rectangle {
        objectName: "runLineTrack"
        x: fill.width + line.gap
        width: Math.max(0, line.width - x)
        height: line.height
        color: Theme.line
    }
    Rectangle {
        id: fill
        width: line.width * line.shown
        height: line.height
        color: Theme.accent
    }
}
