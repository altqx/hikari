pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import Hikari.Ui

Repeater {
    id: frames
    required property NodeGraphCanvas canvas
    required property Item graphViewport
    required property Item graphWorld
    required property NodeCanvasMenus canvasMenus

    model: canvas.controller.frames
    delegate: Item {
        id: frame
        required property var modelData
        required property int index
        readonly property rect area: frames.canvas.frameRect(modelData, index)
        readonly property bool chosen: frames.canvas.selectedFrame === index
        objectName: "nodeFrame_" + index
        x: area.x
        y: area.y
        width: area.width
        height: area.height
        z: -1

        function worldPoint(item, x, y) {
            return item.mapToItem(frames.graphWorld, x, y)
        }

        Rectangle {
            anchors.fill: parent
            radius: 6
            color: Theme.hover
            border.width: frame.chosen ? 2 : 1
            border.color: frame.chosen ? Theme.accent : Theme.control
        }
        Label {
            objectName: "nodeFrameTitle_" + frame.index
            visible: frames.canvas.renamingFrame !== frame.index
            x: 8
            y: (frames.canvas.frameTitleHeight - height) / 2
            width: parent.width - 16
            text: frame.modelData.title
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
        MouseArea {
            objectName: "nodeFrameGrip_" + frame.index
            width: parent.width
            height: frames.canvas.frameTitleHeight
            cursorShape: frames.canvas.editable ? Qt.SizeAllCursor : Qt.ArrowCursor
            property point start
            property bool dragged: false
            onPressed: mouse => {
                frames.graphViewport.forceActiveFocus()
                frames.canvas.selectFrame(frame.index)
                start = frame.worldPoint(this, mouse.x, mouse.y)
                dragged = false
            }
            onPositionChanged: mouse => {
                if (!frames.canvas.editable)
                    return
                const p = frame.worldPoint(this, mouse.x, mouse.y)
                const dx = Math.round(p.x - start.x), dy = Math.round(p.y - start.y)
                if (!dragged && Math.abs(dx) + Math.abs(dy) < 4)
                    return
                dragged = true
                frames.canvas.frameDrag = { index: frame.index, dx: dx, dy: dy,
                                            ids: frames.canvas.frameDrag?.ids ?? frames.canvas.controller.nodesInFrame(frame.index) }
            }
            onReleased: {
                const d = frames.canvas.frameDrag
                frames.canvas.frameDrag = null
                if (d && dragged)
                    frames.canvas.controller.moveFrame(d.index, d.dx, d.dy)
            }
            onCanceled: frames.canvas.frameDrag = null
            onDoubleClicked: if (frames.canvas.editable) frames.canvas.startFrameRename(frame.index)
            TapHandler {
                acceptedButtons: Qt.RightButton
                onTapped: point => {
                    frames.graphViewport.forceActiveFocus()
                    frames.canvas.selectFrame(frame.index)
                    frames.canvasMenus.openFrame(frame.index, frame.mapToItem(frames.graphViewport, point.position))
                }
            }
        }
        Repeater {
            model: [{ name: "left", left: true }, { name: "right", right: true }, { name: "top", top: true },
                    { name: "bottom", bottom: true }, { name: "corner", right: true, bottom: true }]
            delegate: MouseArea {
                id: edge
                required property var modelData
                readonly property bool corner: !!modelData.right && !!modelData.bottom
                objectName: "nodeFrameEdge_" + frame.index + "_" + modelData.name
                enabled: frames.canvas.editable
                x: corner || modelData.right ? frame.width - (corner ? 8 : 4) : -4
                y: corner || modelData.bottom ? frame.height - (corner ? 8 : 4) : -4
                width: corner ? 12 : modelData.top || modelData.bottom ? frame.width + 8 : 8
                height: corner ? 12 : modelData.left || modelData.right ? frame.height + 8 : 8
                cursorShape: corner ? Qt.SizeFDiagCursor : modelData.left || modelData.right ? Qt.SizeHorCursor : Qt.SizeVerCursor
                property point start
                property rect base
                onPressed: mouse => {
                    frames.graphViewport.forceActiveFocus()
                    frames.canvas.selectFrame(frame.index)
                    start = frame.worldPoint(this, mouse.x, mouse.y)
                    base = frame.area
                }
                onPositionChanged: mouse => {
                    const p = frame.worldPoint(this, mouse.x, mouse.y)
                    frames.canvas.frameShape = frames.canvas.reshaped(frame.index, base, edge.modelData,
                                                                      Math.round(p.x - start.x), Math.round(p.y - start.y))
                }
                onReleased: {
                    const s = frames.canvas.frameShape
                    frames.canvas.frameShape = null
                    if (s)
                        frames.canvas.controller.reshapeFrame(s.index, s.x, s.y, s.width, s.height)
                }
                onCanceled: frames.canvas.frameShape = null
            }
        }
        Loader {
            active: frames.canvas.renamingFrame === frame.index
            x: 4
            y: 2
            z: 2
            width: Math.max(120, parent.width - 8)
            sourceComponent: TextField {
                objectName: "nodeFrameRenameField"
                font.pixelSize: 12
                text: frame.modelData.title
                selectByMouse: true
                Accessible.name: qsTr("Frame title")
                Component.onCompleted: {
                    forceActiveFocus()
                    selectAll()
                }
                onAccepted: frames.canvas.finishFrameRename(text)
                onActiveFocusChanged: if (!activeFocus && frames.canvas.renamingFrame === frame.index) frames.canvas.cancelFrameRename()
                Keys.onEscapePressed: frames.canvas.cancelFrameRename()
                Keys.onShortcutOverride: event => event.accepted = event.key === Qt.Key_Escape
            }
        }
    }
}
