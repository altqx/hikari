pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import Hikari.Ui

Rectangle {
    id: minimap
    required property NodeGraphCanvas canvas
    readonly property color nodeColor: Theme.highContrast ? Theme.text : Qt.alpha(Theme.muted, 0.45)
    readonly property Item view: canvas.keyTarget
    readonly property rect seen: Qt.rect(-canvas.panX / canvas.zoom, -canvas.panY / canvas.zoom,
                                         view.width / canvas.zoom, view.height / canvas.zoom)
    readonly property rect whole: {
        let left = seen.x, top = seen.y, right = seen.x + seen.width, bottom = seen.y + seen.height
        for (const n of canvas.controller.nodes) {
            const p = canvas.position(n)
            left = Math.min(left, p.x)
            top = Math.min(top, p.y)
            right = Math.max(right, p.x + canvas.widthOf(n))
            bottom = Math.max(bottom, p.y + canvas.nodeHeight(n))
        }
        return Qt.rect(left, top, right - left, bottom - top)
    }
    readonly property real factor: Math.min((width - 8) / Math.max(1, whole.width), (height - 8) / Math.max(1, whole.height))
    readonly property point offset: Qt.point((width - whole.width * factor) / 2 - whole.x * factor,
                                             (height - whole.height * factor) / 2 - whole.y * factor)

    function panTo(x, y) {
        const wx = (x - offset.x) / factor, wy = (y - offset.y) / factor
        canvas.panX = view.width / 2 - wx * canvas.zoom
        canvas.panY = view.height / 2 - wy * canvas.zoom
    }

    width: 180
    height: 120
    color: Qt.alpha(Theme.panel, 0.9)
    border.width: 1
    border.color: Theme.line
    Accessible.role: Accessible.Graphic
    Accessible.name: qsTr("Minimap")

    onWholeChanged: map.requestPaint()
    onSeenChanged: map.requestPaint()
    Connections {
        target: minimap.canvas.controller
        function onSelectionChanged() { map.requestPaint() }
    }
    Connections {
        target: Theme
        function onChanged() { map.requestPaint() }
    }

    Canvas {
        id: map
        anchors.fill: parent
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            const s = minimap.factor, o = minimap.offset
            const chosen = minimap.canvas.controller.selection
            for (const n of minimap.canvas.controller.nodes) {
                const p = minimap.canvas.position(n)
                ctx.fillStyle = chosen.indexOf(n.id) >= 0 ? Theme.accent : minimap.nodeColor
                ctx.fillRect(o.x + p.x * s, o.y + p.y * s, Math.max(2, minimap.canvas.widthOf(n) * s),
                             Math.max(2, minimap.canvas.nodeHeight(n) * s))
            }
            const v = minimap.seen
            ctx.strokeStyle = Theme.accent
            ctx.lineWidth = 1
            ctx.strokeRect(Math.round(o.x + v.x * s) + 0.5, Math.round(o.y + v.y * s) + 0.5,
                           Math.round(v.width * s) - 1, Math.round(v.height * s) - 1)
        }
    }
    MouseArea {
        anchors.fill: parent
        preventStealing: true
        cursorShape: Qt.PointingHandCursor
        onPressed: mouse => minimap.panTo(mouse.x, mouse.y)
        onPositionChanged: mouse => {
            if (pressed)
                minimap.panTo(mouse.x, mouse.y)
        }
    }
}
