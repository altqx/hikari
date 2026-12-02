pragma ComponentBehavior: Bound
import QtQuick
import Hikari.Ui

Repeater {
    id: reroutes
    required property NodeGraphCanvas canvas
    required property Item graphViewport
    required property Item graphWorld
    required property NodeCanvasMenus canvasMenus

    model: canvas.controller.wires.filter(w => w.via.length > 0)
    delegate: Repeater {
        id: wire
        required property var modelData
        model: modelData.via.length
        delegate: Rectangle {
            id: dot
            required property int index
            readonly property point at: reroutes.canvas.viaPoint(wire.modelData, index, wire.modelData.via[index])
            readonly property bool chosen: reroutes.canvas.isSelectedReroute(wire.modelData, index)
            objectName: "nodeReroute_" + wire.modelData.toNode + "_" + wire.modelData.toPort + "_" + index
            x: at.x - width / 2
            y: at.y - height / 2
            z: 0.5
            width: chosen ? 10 : 6
            height: width
            radius: width / 2
            color: reroutes.canvas.wireColour(wire.modelData.type)
            border.width: chosen ? 2 : 0
            border.color: Theme.accent

            MouseArea {
                anchors.centerIn: parent
                width: 14
                height: 14
                cursorShape: reroutes.canvas.editable ? Qt.SizeAllCursor : Qt.ArrowCursor
                property point start
                property bool dragged: false
                function worldPoint(mouse) {
                    return mapToItem(reroutes.graphWorld, mouse.x, mouse.y)
                }
                onPressed: mouse => {
                    reroutes.graphViewport.forceActiveFocus()
                    reroutes.canvas.selectReroute(wire.modelData, dot.index)
                    start = worldPoint(mouse)
                    dragged = false
                }
                onPositionChanged: mouse => {
                    if (!reroutes.canvas.editable)
                        return
                    const p = worldPoint(mouse)
                    if (!dragged && Math.abs(p.x - start.x) + Math.abs(p.y - start.y) < 4)
                        return
                    dragged = true
                    reroutes.canvas.rerouteDrag = { toNode: wire.modelData.toNode, toPort: wire.modelData.toPort,
                                                    index: dot.index, x: Math.round(p.x), y: Math.round(p.y) }
                }
                onReleased: {
                    const d = reroutes.canvas.rerouteDrag
                    reroutes.canvas.rerouteDrag = null
                    if (d && dragged)
                        reroutes.canvas.controller.moveReroute(d.toNode, d.toPort, d.index, d.x, d.y)
                }
                onCanceled: reroutes.canvas.rerouteDrag = null
                onDoubleClicked: mouse => mouse.accepted = true
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: point => {
                        reroutes.graphViewport.forceActiveFocus()
                        reroutes.canvas.selectWire(wire.modelData)
                        reroutes.canvasMenus.openWire(wire.modelData, dot.mapToItem(reroutes.graphViewport, point.position))
                    }
                }
            }
        }
    }
}
