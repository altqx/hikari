import QtQuick
import QtQuick.Controls
import Hikari.Ui

Item {
    id: overlayItem
    objectName: "visualOverlay"
    required property VisualToolsController tools
    property Item focusTarget: null
    property real panelHeight: 0
    property VideoViewController view: null
    // MUST KILL: cursorOverride -1 means the tool's cursor
    property int cursorOverride: -1
    property var pickPoint: null
    signal pickCancelled()
    signal contextMenuRequested(real x, real y)
    signal fullScreenRequested()
    signal pointerMoved(real x, real y)

    property bool pointerInside: false

    function cancelPick() {
        if (overlayItem.pickPoint === null)
            return false
        overlayItem.pickCancelled()
        return true
    }
    function route(kind, x, y, button, buttons, modifiers, steps) {
        if (kind === 1) {
            if (!pointerInside)
                return
            pointerInside = false
        } else {
            pointerInside = true
        }
        if (!view)
            return tools.pointer(kind, x, y, button, buttons, modifiers, steps ?? 0)
        const request = view.pointer(kind, x, y, button, buttons, modifiers, steps ?? 0)
        if (request === VideoViewController.ContextMenuRequest)
            contextMenuRequested(x, y)
        else if (request === VideoViewController.FullScreenRequest)
            fullScreenRequested()
        else if (request === VideoViewController.MovedOverVideo)
            pointerMoved(x, y)
    }

    function openSegmentMenu(x, y) {
        if (view && view.zoomMode)
            return false
        const found = tools.segmentAt(x, y)
        if (found.index === undefined)
            return false
        segmentMenu.openFor(found, overlayItem, Qt.point(x, y))
        return true
    }
    VectorSegmentMenu {
        id: segmentMenu
        tools: overlayItem.tools
    }

    function sync() {
        const dpr = overlayItem.Window.window ? overlayItem.Window.window.devicePixelRatio : Screen.devicePixelRatio
        tools.setViewport(width, height, panelHeight, dpr)
        tools.setFrameWindow(overlayItem.Window.window)
    }
    onWidthChanged: sync()
    onHeightChanged: sync()
    onPanelHeightChanged: sync()
    Component.onCompleted: sync()
    readonly property var shownIn: Window.window
    readonly property real shownScale: Window.window ? Window.window.devicePixelRatio : 1
    onShownInChanged: sync()
    onShownScaleChanged: sync()

    // A MouseArea moved into another window loses its hover and never sends exited: this handler sends the Leave.
    HoverHandler {
        id: pointerHover
        onHoveredChanged: {
            if (!hovered && !pointerArea.pressed)
                overlayItem.route(1, point.position.x, point.position.y, Qt.NoButton, Qt.NoButton, 0)
        }
    }

    MouseArea {
        id: pointerArea
        objectName: "visualPointer"
        anchors.fill: parent
        hoverEnabled: true
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
        cursorShape: overlayItem.pickPoint !== null ? Qt.CrossCursor
                     : overlayItem.cursorOverride >= 0 ? overlayItem.cursorOverride
                     : overlayItem.view && overlayItem.view.zoomMode
                     ? [Qt.ArrowCursor, Qt.SizeHorCursor, Qt.SizeVerCursor][overlayItem.view.zoomCursor]
                     : overlayItem.tools.hideCursor ? Qt.BlankCursor
                     : overlayItem.tools.pointerShape
        onEntered: overlayItem.route(0, mouseX, mouseY, Qt.NoButton, pressedButtons, 0)
        onExited: overlayItem.route(1, mouseX, mouseY, Qt.NoButton, pressedButtons, 0)
        onPositionChanged: mouse => {
            if (!pickPress)
                overlayItem.route(2, mouse.x, mouse.y, Qt.NoButton, mouse.buttons, mouse.modifiers)
        }
        property bool segmentPress: false
        property bool pickPress: false
        property bool lastWasPick: false
        onPressed: mouse => {
            if (overlayItem.focusTarget)
                overlayItem.focusTarget.forceActiveFocus()
            pickPress = overlayItem.pickPoint !== null
            if (pickPress) {
                lastWasPick = true
                const picked = overlayItem.tools.scriptPointAt(mouse.x, mouse.y)
                if (mouse.button === Qt.LeftButton && picked.x !== undefined)
                    overlayItem.pickPoint(picked)
                else
                    overlayItem.pickCancelled()
                return
            }
            segmentPress = mouse.button === Qt.RightButton && overlayItem.openSegmentMenu(mouse.x, mouse.y)
            if (!segmentPress)
                overlayItem.route(3, mouse.x, mouse.y, mouse.button, mouse.buttons, mouse.modifiers)
        }
        onReleased: mouse => {
            if (pickPress) {
                pickPress = false
                return
            }
            lastWasPick = false
            if (mouse.button === Qt.RightButton && segmentPress)
                segmentPress = false
            else
                overlayItem.route(4, mouse.x, mouse.y, mouse.button, mouse.buttons, mouse.modifiers)
        }
        onDoubleClicked: mouse => {
            if (lastWasPick) {
                lastWasPick = false
                return
            }
            overlayItem.route(6, mouse.x, mouse.y, mouse.button, mouse.buttons, mouse.modifiers)
        }
        onWheel: wheel => {
            if (overlayItem.view && overlayItem.view.wheel(wheel.x, wheel.y, wheel.angleDelta.x / 120,
                                                           wheel.angleDelta.y / 120, wheel.modifiers)) {
                wheel.accepted = true
                return
            }
            overlayItem.route(5, wheel.x, wheel.y, Qt.NoButton, wheel.buttons, wheel.modifiers,
                              Math.round(wheel.angleDelta.y / 120))
            wheel.accepted = overlayItem.view !== null
        }
    }

    Shortcut {
        sequence: StandardKey.Cancel
        enabled: overlayItem.pickPoint !== null
        onActivated: overlayItem.cancelPick()
    }

    PinchHandler {
        target: null
        enabled: overlayItem.view !== null
        onActiveChanged: if (active) overlayItem.view.beginPinch(centroid.position.x, centroid.position.y)
        onActiveScaleChanged: if (active) overlayItem.view.pinch(activeScale, centroid.position.x, centroid.position.y)
    }

    Canvas {
        id: canvas
        objectName: "visualCanvas"
        anchors.fill: parent
        property var shapes: overlayItem.tools.overlay
        onShapesChanged: requestPaint()
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            for (const s of shapes) {
                if (s.type === "polygon") {
                    const first = s.contours.length > 0 ? s.contours[0] : []
                    if (first.length < 2)
                        continue
                    if (s.fill !== "") {
                        ctx.beginPath()
                        for (const c of s.contours) {
                            if (c.length === 0)
                                continue
                            ctx.moveTo(c[0].x, c[0].y)
                            for (let i = 1; i < c.length; ++i)
                                ctx.lineTo(c[i].x, c[i].y)
                            ctx.closePath()
                        }
                        ctx.fillStyle = s.fill
                        ctx.fill()
                    }
                    if (s.border !== "") {
                        ctx.beginPath()
                        ctx.moveTo(first[0].x, first[0].y)
                        for (let i = 1; i < first.length; ++i)
                            ctx.lineTo(first[i].x, first[i].y)
                        ctx.closePath()
                        ctx.strokeStyle = s.border
                        ctx.lineWidth = 1
                        ctx.stroke()
                    }
                } else if (s.type === "line") {
                    ctx.strokeStyle = s.color
                    ctx.lineWidth = s.width
                    ctx.beginPath()
                    ctx.moveTo(s.x1, s.y1)
                    ctx.lineTo(s.x2, s.y2)
                    ctx.stroke()
                } else if (s.type === "circle") {
                    ctx.beginPath()
                    ctx.arc(s.x, s.y, s.radius, 0, 2 * Math.PI)
                    if (s.filled) {
                        ctx.fillStyle = s.color
                        ctx.fill()
                    } else {
                        ctx.strokeStyle = s.color
                        ctx.lineWidth = 1
                        ctx.stroke()
                    }
                } else if (s.type === "text") {
                    ctx.font = "bold " + s.pixelSize + "px \"" + overlayItem.tools.labelFamily + "\""
                    ctx.textBaseline = "top"
                    if (s.outline) {
                        ctx.fillStyle = "#000000"
                        for (let dx = -1; dx <= 1; ++dx)
                            for (let dy = -1; dy <= 1; ++dy)
                                if (dx !== 0 || dy !== 0)
                                    ctx.fillText(s.text, s.x + dx, s.y + dy)
                    }
                    ctx.fillStyle = s.color
                    ctx.fillText(s.text, s.x, s.y)
                }
            }
        }
    }

    Label {
        objectName: "visualWarning"
        visible: text.length > 0
        text: overlayItem.tools.warning
        color: Theme.danger
        font.bold: true
        font.pixelSize: Math.max(1, overlayItem.tools.videoRect.width / 20)
        padding: Math.max(2, font.pixelSize / 3)
        background: Rectangle {
            color: Color.transparent(Theme.panel, 0.85)
            border.color: Theme.line
            radius: 4
        }
        horizontalAlignment: Text.AlignHCenter
        x: overlayItem.tools.videoRect.x + (overlayItem.tools.videoRect.width - width) / 2
        y: overlayItem.tools.videoRect.y + (overlayItem.tools.videoRect.height - height) / 2
    }
}
