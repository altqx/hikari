pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Pane {
    id: root
    objectName: "nodeGraphPanel"
    required property NodeEffectsController controller
    signal manageLibrary()
    property QtObject hotkeys: null
    readonly property Item keyTarget: viewport
    padding: 0
    implicitWidth: 640
    implicitHeight: 480
    readonly property size minimumSize: Qt.size(320, 240)
    readonly property Item toolbar: headerBar

    readonly property int nodeWidth: 180
    readonly property int widestNode: 260
    readonly property int headerHeight: 26
    readonly property int rowHeight: 22
    readonly property var widths: {
        const out = {}
        for (const n of controller.nodes)
            out[n.id] = fittedWidth(n)
        return out
    }
    readonly property int gridStep: 20
    property real zoom: 1
    property real panX: 40
    property real panY: 40
    property var positions: ({})
    property int compareHeldKey: 0
    property var unfolded: ({})
    property var pending: null
    property var target: null
    property string refusal: ""
    property real fittedFor: -1
    Component.onCompleted: {
        if (controller.hasGraph && controller.nodes.length > 0) {
            fittedFor = controller.current + controller.path.length * 1e-3
            Qt.callLater(fit)
        }
    }
    property var hoveredWire: null
    property var selectedWire: null
    property var landingWire: null
    property string renaming: ""
    property var dragBy: null
    property var box: null
    property bool spaceHeld: false
    property bool minimapShown: false
    property int selectedFrame: -1
    property var selectedReroute: null
    property var frameDrag: null
    property var frameShape: null
    property var rerouteDrag: null
    property int renamingFrame: -1
    readonly property int frameMargin: 20
    readonly property int frameTitleHeight: 24
    readonly property size smallestFrame: Qt.size(80, 60)
    //: The title a new frame on the node graph gets
    readonly property string frameTitle: qsTr("Frame")

    readonly property bool editable: controller.editable && !controller.newerFormat

    function nodeById(id) {
        for (const n of controller.nodes)
            if (n.id === id)
                return n
        return null
    }
    function luaRows(n) {
        return n.lua ? 1 : 0
    }
    function foldable(n) {
        return n.folds && n.outputs.some(o => !o.wired)
    }
    function shownOutputs(n) {
        return n.folds && !unfolded[n.id] ? n.outputs.filter(o => o.wired) : n.outputs
    }
    function rowCount(n) {
        if (n.collapsed)
            return 0
        return n.fields.length + luaRows(n) + n.inputs.length + shownOutputs(n).length + (foldable(n) ? 1 : 0)
    }
    function fieldName(name) {
        return name.charAt(0).toUpperCase() + name.slice(1)
    }
    function fittedWidth(n) {
        let need = 16 + (n.problem ? 20 : 0) + titleMetrics.advanceWidth(n.title !== "" ? n.title : n.type) + 12 + idMetrics.advanceWidth(n.id)
                   + (n.bypass ? bypassedMetrics.advanceWidth(bypassedText) + 20 : 0)
        for (const f of n.fields)
            need = Math.max(need, 16 + textMetrics.advanceWidth(fieldName(f.name)) + 12 + monoMetrics.advanceWidth(f.text))
        for (const i of n.inputs)
            need = Math.max(need, 18 + textMetrics.advanceWidth(i.name)
                                  + (i.shown && !i.wired ? 16 + shownEditorWidth(i.field) : i.constant !== "" ? 12 + monoMetrics.advanceWidth(i.constant) : 0))
        for (const o of n.outputs)
            need = Math.max(need, 18 + textMetrics.advanceWidth(o.name))
        return Math.min(widestNode, Math.max(nodeWidth, Math.ceil(need / gridStep) * gridStep))
    }
    function shownEditorWidth(field) {
        return field.kind === "Point" ? 170 : 110
    }
    function widthOf(n) {
        return widths[n.id] ?? nodeWidth
    }
    function nodeHeight(n) {
        return n.collapsed ? headerHeight : headerHeight + rowCount(n) * rowHeight + 6
    }
    function position(n) {
        const at = positions[n.id] ?? Qt.point(n.x, n.y)
        const by = offsetOf(n.id)
        return Qt.point(at.x + by.x, at.y + by.y)
    }
    function offsetOf(id) {
        if (follows(id))
            return Qt.point(dragBy.dx, dragBy.dy)
        if (frameDrag && frameDrag.ids.indexOf(id) >= 0)
            return Qt.point(frameDrag.dx, frameDrag.dy)
        return Qt.point(0, 0)
    }
    function frameRect(f, index) {
        if (frameShape && frameShape.index === index)
            return Qt.rect(frameShape.x, frameShape.y, frameShape.width, frameShape.height)
        const by = frameDrag && frameDrag.index === index ? Qt.point(frameDrag.dx, frameDrag.dy) : Qt.point(0, 0)
        return Qt.rect(f.x + by.x, f.y + by.y, f.width, f.height)
    }
    function reshaped(index, base, edge, dx, dy) {
        let left = base.x, top = base.y, right = base.x + base.width, bottom = base.y + base.height
        if (edge.left)
            left = Math.min(left + dx, right - smallestFrame.width)
        if (edge.right)
            right = Math.max(right + dx, left + smallestFrame.width)
        if (edge.top)
            top = Math.min(top + dy, bottom - smallestFrame.height)
        if (edge.bottom)
            bottom = Math.max(bottom + dy, top + smallestFrame.height)
        return { index: index, x: left, y: top, width: right - left, height: bottom - top }
    }
    function selectFrame(index) {
        selectedReroute = null
        selectedWire = null
        controller.selection = []
        selectedFrame = index
    }
    function putInFrame(ids) {
        const nodes = ids.map(id => nodeById(id)).filter(n => !!n)
        if (nodes.length === 0 || !editable)
            return
        let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity
        for (const n of nodes) {
            const p = position(n)
            left = Math.min(left, p.x)
            top = Math.min(top, p.y)
            right = Math.max(right, p.x + widthOf(n))
            bottom = Math.max(bottom, p.y + nodeHeight(n))
        }
        const x = left - frameMargin, y = top - frameMargin - frameTitleHeight
        controller.addFrame(x, y, right + frameMargin - x, bottom + frameMargin - y, frameTitle)
    }
    function addFrameAt(point) {
        if (!editable)
            return
        const at = toWorld(point)
        controller.addFrame(Math.round(at.x / gridStep) * gridStep, Math.round(at.y / gridStep) * gridStep, 240, 160, frameTitle)
    }
    function removeFrame(index) {
        controller.deleteFrame(index)
        selectedFrame = -1
    }
    function startFrameRename(index) {
        selectFrame(index)
        renamingFrame = index
    }
    function finishFrameRename(text) {
        const index = renamingFrame
        renamingFrame = -1
        controller.renameFrame(index, text.trim() === "" ? frameTitle : text)
        viewport.forceActiveFocus()
    }
    function cancelFrameRename() {
        renamingFrame = -1
        viewport.forceActiveFocus()
    }
    function viaPoint(w, index, p) {
        const d = rerouteDrag
        if (d && d.toNode === w.toNode && d.toPort === w.toPort && d.index === index)
            return Qt.point(d.x, d.y)
        if (frameDrag && controller.frames[frameDrag.index]) {
            const f = controller.frames[frameDrag.index]
            if (p.x >= f.x && p.x < f.x + f.width && p.y >= f.y && p.y < f.y + f.height)
                return Qt.point(p.x + frameDrag.dx, p.y + frameDrag.dy)
        }
        const moving = id => !!dragBy && controller.selection.indexOf(id) >= 0
        return moving(w.fromNode) && moving(w.toNode) ? Qt.point(p.x + dragBy.dx, p.y + dragBy.dy) : p
    }
    function wireStops(w) {
        const ends = wireEnds(w)
        if (!ends)
            return null
        return [ends.a].concat((w.via ?? []).map((p, i) => viaPoint(w, i, p)), [ends.b])
    }
    function rerouteExists(r) {
        return controller.wires.some(w => w.toNode === r.toNode && w.toPort === r.toPort && w.via.length > r.index)
    }
    function isSelectedReroute(w, index) {
        const r = selectedReroute
        return !!r && r.toNode === w.toNode && r.toPort === w.toPort && r.index === index
    }
    function selectReroute(w, index) {
        selectedFrame = -1
        selectedWire = null
        controller.selection = []
        selectedReroute = { toNode: w.toNode, toPort: w.toPort, index: index }
    }
    function addRerouteAt(w, point) {
        const at = toWorld(point)
        const hit = wireHit(at, "", w)
        controller.addReroute(w.toNode, w.toPort, hit ? hit.segment : (w.via ?? []).length, Math.round(at.x), Math.round(at.y))
    }
    function follows(id) {
        return !!dragBy && dragBy.lead !== id && controller.selection.indexOf(id) >= 0
    }
    function touched(a, b) {
        const left = Math.min(a.x, b.x), right = Math.max(a.x, b.x), top = Math.min(a.y, b.y), bottom = Math.max(a.y, b.y)
        return controller.nodes.filter(n => {
            const p = position(n)
            return p.x <= right && p.x + widthOf(n) >= left && p.y <= bottom && p.y + nodeHeight(n) >= top
        }).map(n => n.id)
    }
    function selectBox(ids, modifiers) {
        if (modifiers & Qt.ControlModifier) {
            const chosen = controller.selection.slice()
            for (const id of ids) {
                const at = chosen.indexOf(id)
                if (at >= 0)
                    chosen.splice(at, 1)
                else
                    chosen.push(id)
            }
            controller.selection = chosen
        } else if (modifiers & Qt.ShiftModifier) {
            controller.selection = controller.selection.concat(ids.filter(id => controller.selection.indexOf(id) < 0))
        } else {
            controller.selection = ids
        }
    }
    function pastePoint() {
        return pointer.hovered ? pointer.point.position : Qt.point(viewport.width / 2, viewport.height / 2)
    }
    function pasteAt(point) {
        const world = toWorld(point)
        return controller.paste(Math.round(world.x), Math.round(world.y)).length > 0
    }
    function inputPoint(n, name) {
        const p = position(n)
        if (n.collapsed)
            return Qt.point(p.x, p.y + headerHeight / 2)
        const i = Math.max(0, n.inputs.findIndex(x => x.name === name))
        return Qt.point(p.x, p.y + headerHeight + (n.fields.length + luaRows(n) + i + 0.5) * rowHeight)
    }
    function outputPoint(n, name) {
        const p = position(n)
        if (n.collapsed)
            return Qt.point(p.x + widthOf(n), p.y + headerHeight / 2)
        const outs = shownOutputs(n)
        let i = outs.findIndex(x => x.name === name)
        if (i < 0)
            i = outs.length
        return Qt.point(p.x + widthOf(n), p.y + headerHeight + (n.fields.length + luaRows(n) + n.inputs.length + i + 0.5) * rowHeight)
    }
    function toWorld(point) {
        return Qt.point((point.x - panX) / zoom, (point.y - panY) / zoom)
    }
    function inputAt(world) {
        for (const n of controller.nodes) {
            const p = position(n)
            if (world.x < p.x - 10 || world.x > p.x + widthOf(n) || world.y < p.y || world.y > p.y + nodeHeight(n))
                continue
            const row = Math.floor((world.y - p.y - headerHeight) / rowHeight) - n.fields.length - luaRows(n)
            return { node: n.id, port: row >= 0 && row < n.inputs.length ? n.inputs[row].name : "" }
        }
        return null
    }
    function sameWire(a, b) {
        return !!a && !!b && a.toNode === b.toNode && a.toPort === b.toPort
               && a.fromNode === b.fromNode && a.fromPort === b.fromPort
    }
    function wireEnds(w) {
        const a = nodeById(w.fromNode), b = nodeById(w.toNode)
        return a && b ? { a: outputPoint(a, w.fromPort), b: inputPoint(b, w.toPort) } : null
    }
    function wirePoint(ends, t) {
        const dx = Math.max(30, Math.abs(ends.b.x - ends.a.x) / 2)
        const u = 1 - t
        const x = u * u * u * ends.a.x + 3 * u * u * t * (ends.a.x + dx) + 3 * u * t * t * (ends.b.x - dx) + t * t * t * ends.b.x
        const y = u * u * u * ends.a.y + 3 * u * u * t * ends.a.y + 3 * u * t * t * ends.b.y + t * t * t * ends.b.y
        return Qt.point(x, y)
    }
    function wireHit(world, except, only) {
        let best = null, bestDistance = only ? Infinity : 6 / zoom
        for (const w of only ? [only] : controller.wires) {
            if (except && (w.fromNode === except || w.toNode === except))
                continue
            const stops = wireStops(w)
            if (!stops)
                continue
            for (let s = 0; s + 1 < stops.length; ++s) {
                const ends = { a: stops[s], b: stops[s + 1] }
                let last = ends.a
                for (let i = 1; i <= 32; ++i) {
                    const next = wirePoint(ends, i / 32)
                    const sx = next.x - last.x, sy = next.y - last.y
                    const length = sx * sx + sy * sy
                    const t = length > 0 ? Math.max(0, Math.min(1, ((world.x - last.x) * sx + (world.y - last.y) * sy) / length)) : 0
                    const d = Math.hypot(world.x - last.x - t * sx, world.y - last.y - t * sy)
                    if (d < bestDistance) {
                        bestDistance = d
                        best = { wire: w, segment: s }
                    }
                    last = next
                }
            }
        }
        return best
    }
    function wireAt(world, except) {
        const hit = wireHit(world, except, null)
        return hit ? hit.wire : null
    }
    function wireLength(w) {
        const stops = w ? wireStops(w) : null
        if (!stops)
            return 0
        let length = 0
        for (let s = 0; s + 1 < stops.length; ++s) {
            let last = stops[s]
            for (let i = 1; i <= 16; ++i) {
                const next = wirePoint({ a: stops[s], b: stops[s + 1] }, i / 16)
                length += Math.hypot(next.x - last.x, next.y - last.y)
                last = next
            }
        }
        return length * zoom
    }
    function wireMiddle(w) {
        const stops = w ? wireStops(w) : null
        if (!stops)
            return null
        const s = Math.floor((stops.length - 1) / 2)
        const m = wirePoint({ a: stops[s], b: stops[s + 1] }, 0.5)
        return Qt.point(m.x * zoom + panX, m.y * zoom + panY)
    }
    function selectWire(w) {
        selectedWire = w
        if (w)
            controller.selection = []
        wires.requestPaint()
    }
    function removeWire(w) {
        if (!w || !editable)
            return
        controller.disconnectInput(w.toNode, w.toPort)
        if (sameWire(w, selectedWire))
            selectedWire = null
        if (sameWire(w, hoveredWire))
            hoveredWire = null
    }
    function goTo(id) {
        select(id, false)
        centreOn(id)
    }
    function openAdd(point) {
        addPopup.openAt(point, null, "")
    }
    function openInsert(w, point) {
        addPopup.openForInsert(point ?? wireMiddle(w), w)
    }
    function startRename(id) {
        if (editable && nodeById(id))
            renaming = id
    }
    function finishRename(to) {
        const from = renaming
        if (from === "" || to === from || controller.nodeNameRefusal(from, to) !== "")
            return false
        renaming = ""
        controller.renameNode(from, to)
        select(to, false)
        viewport.forceActiveFocus()
        return true
    }
    function cancelRename() {
        renaming = ""
        viewport.forceActiveFocus()
    }
    function landing(card) {
        const middle = Qt.point(card.x + card.width / 2, card.y + headerHeight / 2)
        const w = wireAt(middle, card.node.id)
        return w && controller.fitsOnWire(card.node.id, w.fromNode, w.fromPort, w.toNode, w.toPort) ? w : null
    }
    function cardPoint(id) {
        const n = nodeById(id)
        if (!n)
            return Qt.point(viewport.width / 2, viewport.height / 2)
        const p = position(n)
        return Qt.point(p.x * zoom + panX + 12, p.y * zoom + panY + headerHeight * zoom)
    }
    function openMenuFromKeys() {
        if (selectedFrame >= 0 && controller.frames[selectedFrame]) {
            const f = controller.frames[selectedFrame]
            menus.openFrame(selectedFrame, Qt.point(f.x * zoom + panX + 12, f.y * zoom + panY + frameTitleHeight * zoom))
        } else if (selectedWire) {
            menus.openWire(selectedWire, wireMiddle(selectedWire) ?? Qt.point(viewport.width / 2, viewport.height / 2))
        } else if (controller.selection.length > 0) {
            menus.openNode(controller.selection.slice(), cardPoint(controller.selection[0]))
        } else {
            menus.openCanvas(Qt.point(viewport.width / 2, viewport.height / 2))
        }
    }
    function portColour(type) {
        return Theme.ports[type] ?? Theme.muted
    }
    function wireColour(type) {
        return Theme.highContrast ? Theme.text : portColour(type)
    }
    function announcement(n) {
        const wired = n.inputs.filter(p => p.wired).length
        //: A node on the canvas for a screen reader: "Choose, palette: 1 of 1 inputs wired"
        return qsTr("%1, %2: %3 of %4 inputs wired").arg(n.title, n.id, wired, n.inputs.length)
    }

    function select(id, add) {
        if (!add) {
            controller.selection = id === "" ? [] : [id]
            return
        }
        const chosen = controller.selection.slice()
        const at = chosen.indexOf(id)
        if (at >= 0)
            chosen.splice(at, 1)
        else
            chosen.push(id)
        controller.selection = chosen
    }
    function centre(n) {
        const p = position(n)
        return Qt.point(p.x + widthOf(n) / 2, p.y + nodeHeight(n) / 2)
    }
    function centreOn(id) {
        const n = nodeById(id)
        if (!n)
            return
        const c = centre(n)
        panX = viewport.width / 2 - c.x * zoom
        panY = viewport.height / 2 - c.y * zoom
    }
    function ensureVisible(n) {
        const p = position(n)
        const left = p.x * zoom + panX, top = p.y * zoom + panY
        const right = left + widthOf(n) * zoom, bottom = top + nodeHeight(n) * zoom
        if (left < 0 || top < 0 || right > viewport.width || bottom > viewport.height)
            centreOn(n.id)
    }
    function step(dx, dy) {
        const nodes = controller.nodes
        if (nodes.length === 0)
            return
        const current = nodeById(controller.selected)
        if (!current) {
            select(nodes[0].id, false)
            ensureVisible(nodes[0])
            return
        }
        const from = centre(current)
        let best = null, bestScore = Infinity
        for (const n of nodes) {
            if (n.id === current.id)
                continue
            const c = centre(n)
            const along = (c.x - from.x) * dx + (c.y - from.y) * dy
            if (along <= 0)
                continue
            const score = along + 2 * Math.abs((c.x - from.x) * dy - (c.y - from.y) * dx)
            if (score < bestScore) {
                bestScore = score
                best = n
            }
        }
        if (best) {
            select(best.id, false)
            ensureVisible(best)
        }
    }
    function nudge(dx, dy) {
        if (controller.selection.length > 0 && editable)
            controller.moveNodes(controller.selection, dx * gridStep, dy * gridStep)
    }
    function zoomAt(point, to) {
        const z = Math.min(2, Math.max(0.25, to))
        const world = toWorld(point)
        zoom = z
        panX = point.x - world.x * z
        panY = point.y - world.y * z
    }
    function fit() {
        fitNodes(controller.nodes)
    }
    function frameSelection() {
        const chosen = controller.nodes.filter(n => controller.selection.indexOf(n.id) >= 0)
        fitNodes(chosen.length > 0 ? chosen : controller.nodes)
    }
    function withKey(label, command) {
        const key = MenuKeys.text(command, MenuKeys.windowOf(command)).replace(/(Ctrl|Shift|Alt|Meta|Win|Cmd)-/g, "$1+")
        return key ? label + " (" + key + ")" : label
    }
    function zoomBy(factor) {
        zoomAt(Qt.point(viewport.width / 2, viewport.height / 2), zoom * factor)
    }
    // MUST KILL: actionFor's first argument is a magic int hotkey window (5 Node graph)
    function action(event) {
        return hotkeys ? hotkeys.actionFor(5, event.key, event.modifiers) : ""
    }
    function describedNode() {
        const n = controller.selection.length === 1 ? nodeById(controller.selected) : null
        return n && n.known && !n.type.startsWith("plugin:") ? n : null
    }
    function everyChosen(flag) {
        return controller.selection.length > 0 && controller.selection.every(id => nodeById(id)?.[flag] === true)
    }
    function toggleBypass() {
        controller.setBypassed(controller.selection, !everyChosen("bypass"))
    }
    function toggleCollapse() {
        controller.setCollapsed(controller.selection, !everyChosen("collapsed"))
    }
    function claims(symbol) {
        switch (symbol) {
        case "": return false
        case "NODE_GRAPH_BYPASS":
        case "NODE_GRAPH_COLLAPSE": return editable && controller.selection.length > 0
        case "NODE_GRAPH_ABOUT": return describedNode() !== null
        case "NODE_GRAPH_RENAME": return editable && controller.selection.length === 1
        case "NODE_GRAPH_COPY": return controller.selection.length > 0
        case "NODE_GRAPH_CUT":
        case "NODE_GRAPH_DUPLICATE": return editable && controller.selection.length > 0
        case "NODE_GRAPH_PASTE": return editable && controller.canPaste
        case "NODE_GRAPH_FRAME": return editable
        case "NODE_GRAPH_COMPARE_SOURCE": return controller.videoPreview
        default: return true
        }
    }
    function runHotkey(symbol) {
        if (!controller.hasGraph)
            return false
        const edits = ["NODE_GRAPH_ADD_NODE", "NODE_GRAPH_DELETE", "NODE_GRAPH_GROUP", "NODE_GRAPH_RENAME", "NODE_GRAPH_CUT",
                       "NODE_GRAPH_BYPASS", "NODE_GRAPH_COLLAPSE", "NODE_GRAPH_FRAME",
                       "NODE_GRAPH_PASTE", "NODE_GRAPH_DUPLICATE", "NODE_GRAPH_MOVE_LEFT",
                       "NODE_GRAPH_MOVE_RIGHT", "NODE_GRAPH_MOVE_UP", "NODE_GRAPH_MOVE_DOWN"]
        if (edits.indexOf(symbol) >= 0 && !editable)
            return false
        switch (symbol) {
        case "NODE_GRAPH_ADD_NODE": addPopup.openAt(null, null, ""); break
        case "NODE_GRAPH_SELECT_ALL": controller.selection = controller.nodes.map(n => n.id); break
        case "NODE_GRAPH_DELETE":
            if (selectedReroute) {
                controller.deleteReroute(selectedReroute.toNode, selectedReroute.toPort, selectedReroute.index)
                selectedReroute = null
            } else if (selectedFrame >= 0) {
                removeFrame(selectedFrame)
            } else if (selectedWire) {
                removeWire(selectedWire)
            } else {
                controller.removeSelected()
            }
            break
        case "NODE_GRAPH_RENAME":
            if (controller.selection.length !== 1)
                return false
            startRename(controller.selection[0])
            break
        case "NODE_GRAPH_COPY": return controller.copySelection()
        case "NODE_GRAPH_CUT": return controller.cutSelection()
        case "NODE_GRAPH_PASTE": return pasteAt(pastePoint())
        case "NODE_GRAPH_DUPLICATE": return controller.duplicateSelection().length > 0
        case "NODE_GRAPH_ABOUT": {
            const n = describedNode()
            if (!n)
                return false
            controller.openNodeGuide(n.type)
            break
        }
        case "NODE_GRAPH_GROUP": controller.groupSelection(); break
        case "NODE_GRAPH_FRAME":
            if (controller.selection.length > 0)
                putInFrame(controller.selection)
            else
                addFrameAt(pastePoint())
            break
        case "NODE_GRAPH_BYPASS":
            if (controller.selection.length === 0)
                return false
            toggleBypass()
            break
        case "NODE_GRAPH_COLLAPSE":
            if (controller.selection.length === 0)
                return false
            toggleCollapse()
            break
        case "NODE_GRAPH_ENTER_GROUP": {
            const n = nodeById(controller.selected)
            if (!n || !n.group)
                return false
            controller.enterGroup(n.id)
            break
        }
        case "NODE_GRAPH_LEAVE_GROUP": controller.leaveGroup(); break
        case "NODE_GRAPH_FIT": fit(); break
        case "NODE_GRAPH_FRAME_SELECTION": frameSelection(); break
        case "NODE_GRAPH_ZOOM_100": zoomAt(Qt.point(viewport.width / 2, viewport.height / 2), 1); break
        case "NODE_GRAPH_ZOOM_IN": zoomBy(1.25); break
        case "NODE_GRAPH_ZOOM_OUT": zoomBy(1 / 1.25); break
        case "NODE_GRAPH_SELECT_LEFT": step(-1, 0); break
        case "NODE_GRAPH_SELECT_RIGHT": step(1, 0); break
        case "NODE_GRAPH_SELECT_UP": step(0, -1); break
        case "NODE_GRAPH_SELECT_DOWN": step(0, 1); break
        case "NODE_GRAPH_MOVE_LEFT": nudge(-1, 0); break
        case "NODE_GRAPH_MOVE_RIGHT": nudge(1, 0); break
        case "NODE_GRAPH_MOVE_UP": nudge(0, -1); break
        case "NODE_GRAPH_MOVE_DOWN": nudge(0, 1); break
        case "NODE_GRAPH_COMPARE_SOURCE":
            if (!controller.videoPreview)
                return false
            controller.comparingSource = !controller.comparingSource
            break
        default: return false
        }
        return true
    }
    function fitNodes(nodes) {
        if (nodes.length === 0 || viewport.width <= 0) {
            zoom = 1
            panX = 40
            panY = 40
            return
        }
        let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity
        for (const n of nodes) {
            const p = position(n)
            left = Math.min(left, p.x)
            top = Math.min(top, p.y)
            right = Math.max(right, p.x + widthOf(n))
            bottom = Math.max(bottom, p.y + nodeHeight(n))
        }
        const z = Math.min(1, Math.max(0.25, Math.min((viewport.width - 60) / (right - left),
                                                      (viewport.height - 60) / (bottom - top))))
        zoom = z
        panX = (viewport.width - (right - left) * z) / 2 - left * z
        panY = (viewport.height - (bottom - top) * z) / 2 - top * z
    }

    function startWire(node, port, type, at) {
        pending = { fromNode: node, fromPort: port, type: type, x: 0, y: 0, detachNode: "", detachPort: "" }
        dragWire(at)
    }
    function pickUpWire(node, port, at) {
        const w = controller.wires.find(x => x.toNode === node && x.toPort === port)
        if (!w)
            return false
        pending = { fromNode: w.fromNode, fromPort: w.fromPort, type: w.type, x: 0, y: 0, detachNode: node, detachPort: port }
        dragWire(at)
        return true
    }
    function dragWire(at) {
        if (!pending)
            return
        const world = toWorld(at)
        const hit = inputAt(world)
        target = hit && hit.port !== ""
                 ? { node: hit.node, port: hit.port,
                     problem: hit.node === pending.detachNode && hit.port === pending.detachPort ? ""
                              : controller.wireProblem(pending.fromNode, pending.fromPort, hit.node, hit.port) }
                 : null
        pending = Object.assign({}, pending, { x: world.x, y: world.y, at: at })
    }
    function dropWire(at) {
        const p = pending
        if (!p)
            return
        const hit = inputAt(toWorld(at))
        pending = null
        target = null
        if (hit && hit.port !== "") {
            if (hit.node === p.detachNode && hit.port === p.detachPort)
                return
            const problem = controller.wireProblem(p.fromNode, p.fromPort, hit.node, hit.port)
            if (problem !== "") {
                showRefusal(problem)
                return
            }
            if (p.detachNode !== "")
                controller.disconnectInput(p.detachNode, p.detachPort)
            showRefusal(controller.connectPorts(p.fromNode, p.fromPort, hit.node, hit.port))
        } else if (!hit) {
            if (p.detachNode !== "")
                controller.disconnectInput(p.detachNode, p.detachPort)
            else
                addPopup.openAt(at, p, "")
        }
    }
    function showRefusal(text) {
        refusal = text
        if (text !== "")
            refusalTimer.restart()
    }
    function addSnippetAt(tier, name) {
        const world = toWorld(addPopup.at ?? Qt.point(viewport.width / 2, viewport.height / 2))
        const id = controller.addSnippet(tier, name, Math.round(world.x), Math.round(world.y))
        viewport.forceActiveFocus()
        return id
    }
    function addAt(type) {
        const at = addPopup.at ?? Qt.point(viewport.width / 2, viewport.height / 2)
        const world = toWorld(at)
        const into = addPopup.into
        if (into) {
            const inserted = controller.insertNodeOnWire(type, Math.round(world.x - nodeWidth / 2), Math.round(world.y - headerHeight),
                                                         into.fromNode, into.fromPort, into.toNode, into.toPort)
            if (inserted === "")
                showRefusal(qsTr("That node doesn’t fit into this wire."))
            selectedWire = null
            viewport.forceActiveFocus()
            return inserted
        }
        const from = addPopup.from
        const id = controller.addNode(type, Math.round(world.x), Math.round(world.y - (from ? headerHeight + rowHeight / 2 : 0)),
                                      from ? from.fromNode : "", from ? from.fromPort : "")
        viewport.forceActiveFocus()
        return id
    }

    Timer {
        id: refusalTimer
        interval: 3000
        onTriggered: root.refusal = ""
    }

    Connections {
        target: root.controller
        function onGraphChanged() {
            root.positions = ({})
            if (root.selectedFrame >= root.controller.frames.length)
                root.selectedFrame = -1
            if (root.selectedReroute && !root.rerouteExists(root.selectedReroute))
                root.selectedReroute = null
            root.hoveredWire = null
            wires.requestPaint()
            if (root.fittedFor !== root.controller.current + root.controller.path.length * 1e-3) {
                root.fittedFor = root.controller.current + root.controller.path.length * 1e-3
                Qt.callLater(root.fit)
            }
        }
        function onSelectionChanged() {
            if (root.controller.selection.length > 0) {
                root.selectedWire = null
                root.selectedFrame = -1
                root.selectedReroute = null
            }
            wires.requestPaint()
        }
    }
    onZoomChanged: { grid.requestPaint(); wires.requestPaint() }
    onPanXChanged: { grid.requestPaint(); wires.requestPaint() }
    onPanYChanged: { grid.requestPaint(); wires.requestPaint() }
    onPendingChanged: wires.requestPaint()
    onHoveredWireChanged: wires.requestPaint()
    onSelectedWireChanged: wires.requestPaint()
    onLandingWireChanged: wires.requestPaint()
    onDragByChanged: wires.requestPaint()
    onFrameDragChanged: wires.requestPaint()
    onRerouteDragChanged: wires.requestPaint()
    Connections {
        target: Theme
        function onChanged() { grid.requestPaint(); wires.requestPaint() }
    }

    Label {
        id: fontSource
        visible: false
    }
    FontMetrics {
        id: textMetrics
        font: fontSource.font
    }
    readonly property string bypassedText: qsTr("Bypassed")
    FontMetrics {
        id: bypassedMetrics
        font: TypeRoles.sized(fontSource.font, 10, Font.Normal)
    }
    FontMetrics {
        id: titleMetrics
        font: TypeRoles.sized(fontSource.font, TypeRoles.bodySize, Font.DemiBold)
    }
    FontMetrics {
        id: monoMetrics
        font: {
            const f = TypeRoles.sized(fontSource.font, TypeRoles.bodySize, Font.Normal)
            f.family = "monospace"
            return f
        }
    }
    FontMetrics {
        id: idMetrics
        font: {
            const f = TypeRoles.sized(fontSource.font, 11, Font.Normal)
            f.family = "monospace"
            return f
        }
    }

    RowLayout {
        id: headerBar
        objectName: "nodeGraphHeader"
        visible: parent !== root.contentItem
        spacing: 2
        Repeater {
            model: root.controller.path.length > 0 ? [""].concat(root.controller.path) : []
            delegate: RowLayout {
                id: crumb
                required property string modelData
                required property int index
                spacing: 2
                Label {
                    visible: crumb.index > 0
                    text: "›"
                    color: Theme.muted
                }
                ToolButton {
                    objectName: "nodeGraphCrumb_" + crumb.index
                    text: crumb.index === 0 ? root.controller.name : crumb.modelData
                    enabled: crumb.index < root.controller.path.length
                    onClicked: {
                        while (root.controller.path.length > crumb.index)
                            root.controller.leaveGroup()
                    }
                }
            }
        }
        IconToolButton {
            objectName: "nodeGraphAdd"
            iconRole: "add"
            text: qsTr("Add node")
            display: AbstractButton.TextBesideIcon
            enabled: root.controller.hasGraph && root.editable
            onClicked: addPopup.openAt(null, null, "")
        }
        Label {
            objectName: "nodeGraphCount"
            visible: root.controller.hasGraph
            Layout.leftMargin: 6
            color: Theme.muted
            //: The graph's size in the Graph header: "12 nodes · 13 wires"
            text: (root.controller.nodes.length === 1 ? qsTr("1 node") : qsTr("%n nodes", "", root.controller.nodes.length))
                  + " · " + (root.controller.wires.length === 1 ? qsTr("1 wire") : qsTr("%n wires", "", root.controller.wires.length))
        }
        IconToolButton {
            objectName: "nodeGraphZoomOut"
            visible: root.controller.hasGraph
            Layout.leftMargin: 6
            iconRole: "zoom-out"
            text: qsTr("Zoom out")
            tip: root.withKey(text, "NODE_GRAPH_ZOOM_OUT")
            enabled: root.zoom > 0.25
            focusPolicy: Qt.NoFocus
            onClicked: root.zoomBy(1 / 1.25)
        }
        ToolButton {
            objectName: "nodeGraphZoom"
            visible: root.controller.hasGraph
            //: The canvas zoom: "100 %"
            text: qsTr("%1 %").arg(Math.round(root.zoom * 100))
            focusPolicy: Qt.NoFocus
            Accessible.name: qsTr("Reset to 100 %")
            ToolTip.visible: hovered
            ToolTip.text: root.withKey(Accessible.name, "NODE_GRAPH_ZOOM_100")
            onClicked: root.zoomAt(Qt.point(viewport.width / 2, viewport.height / 2), 1)
        }
        IconToolButton {
            objectName: "nodeGraphZoomIn"
            visible: root.controller.hasGraph
            iconRole: "zoom-in"
            text: qsTr("Zoom in")
            tip: root.withKey(text, "NODE_GRAPH_ZOOM_IN")
            enabled: root.zoom < 2
            focusPolicy: Qt.NoFocus
            onClicked: root.zoomBy(1.25)
        }
        IconToolButton {
            objectName: "nodeGraphFit"
            iconRole: "zoom-reset"
            text: qsTr("Fit the graph in view")
            tip: root.withKey(text, "NODE_GRAPH_FIT")
            enabled: root.controller.hasGraph
            onClicked: root.fit()
        }
    }

    LuaTrustBar {
        id: trustBar
        objectName: "nodeTrustBar"
        visible: root.controller.hasGraph && root.controller.hasLua && !root.controller.trusted
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: implicitHeight
        asking: root.controller.luaNodes.length === 1
                //: Details of the Lua trust bar: the id of the graph's Lua node, e.g. "In this graph, Lua code runs in the node “sweep”."
                ? qsTr("In this graph, Lua code runs in the node “%1”.").arg(root.controller.luaNodes[0])
                //: Details of the Lua trust bar: the ids of the graph's Lua nodes, joined by ”, “ as in "the nodes “sweep”, “glow”."
                : qsTr("In this graph, Lua code runs in the nodes “%1”.").arg(root.controller.luaNodes.join("”, “"))
        onTrustRequested: root.controller.trustDocument()
        onGuideRequested: root.controller.openTrustGuide()
    }

    ColumnLayout {
        id: applyingBar
        objectName: "nodeApplying"
        readonly property var progress: root.controller.applying
        visible: progress.done !== undefined
        height: visible ? implicitHeight : 0
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: trustBar.bottom
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 12
            Layout.rightMargin: 8
            Layout.preferredHeight: Theme.headerHeight
            spacing: 8
            Label {
                objectName: "nodeApplyingText"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                font.features: { "tnum": 1 }
                color: Theme.muted
                elide: Text.ElideRight
                text: {
                    const p = applyingBar.progress
                    if (!p.total)
                        return qsTr("Applying node effect…")
                    return root.controller.typesetting
                        //: While Apply runs: %1 the Lines done so far, %n all the Lines it runs on
                        ? qsTr("Applying node effect · %1 of %n line(s)", "", p.total).arg(p.done)
                        //: While Apply runs: %1 the karaoke Lines done so far, %n all the karaoke Lines it runs on
                        : qsTr("Applying node effect · %1 of %n karaoke line(s)", "", p.total).arg(p.done)
                }
            }
            Button {
                objectName: "nodeApplyingStop"
                text: qsTr("Stop")
                flat: true
                onClicked: root.controller.stopApplying()
            }
        }
        RunLine {
            objectName: "nodeApplyingTrack"
            fillName: "nodeApplyingLine"
            Layout.fillWidth: true
            progress: applyingBar.progress.total ? applyingBar.progress.done / applyingBar.progress.total : 0
        }
    }

    Item {
        id: viewport
        objectName: "nodeCanvas"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: applyingBar.bottom
        anchors.bottom: parent.bottom
        clip: true
        visible: root.controller.hasGraph
        focus: true
        activeFocusOnTab: true
        Accessible.role: Accessible.Pane
        Accessible.name: qsTr("Graph")
        MenuKey.onRequested: root.openMenuFromKeys()
        onWidthChanged: if (root.fittedFor >= 0 && width > 0 && root.zoom === 1 && root.panX === 40) root.fit()

        Rectangle {
            anchors.fill: parent
            color: Theme.background
        }
        Canvas {
            id: grid
            anchors.fill: parent
            onPaint: {
                const ctx = getContext("2d")
                ctx.reset()
                const step = root.gridStep * root.zoom
                if (step < 6)
                    return
                ctx.fillStyle = Theme.highContrast ? Theme.line : Qt.alpha(Theme.muted, 0.35)
                const size = Math.max(1, Math.round(root.zoom))
                for (let x = ((root.panX % step) + step) % step; x < width; x += step)
                    for (let y = ((root.panY % step) + step) % step; y < height; y += step)
                        ctx.fillRect(Math.round(x), Math.round(y), size, size)
            }
        }
        HoverHandler {
            id: pointer
        }
        MouseArea {
            id: background
            anchors.fill: parent
            acceptedButtons: Qt.LeftButton | Qt.MiddleButton
            hoverEnabled: true
            cursorShape: panning ? Qt.ClosedHandCursor : root.spaceHeld ? Qt.OpenHandCursor : Qt.ArrowCursor
            property point last
            property point start
            property bool panning: false
            property bool moved: false
            onPressed: mouse => {
                viewport.forceActiveFocus()
                last = Qt.point(mouse.x, mouse.y)
                start = last
                moved = false
                panning = mouse.button === Qt.MiddleButton || root.spaceHeld
            }
            onPositionChanged: mouse => {
                if (!pressed) {
                    root.hoveredWire = root.wireAt(root.toWorld(Qt.point(mouse.x, mouse.y)), "")
                    return
                }
                const at = Qt.point(mouse.x, mouse.y)
                moved = moved || Math.abs(at.x - start.x) + Math.abs(at.y - start.y) > 4
                if (panning) {
                    root.panX += at.x - last.x
                    root.panY += at.y - last.y
                } else if (moved) {
                    root.box = { from: start, to: at }
                }
                last = at
            }
            onReleased: mouse => {
                const b = root.box
                root.box = null
                panning = false
                if (b)
                    root.selectBox(root.touched(root.toWorld(b.from), root.toWorld(b.to)), mouse.modifiers)
            }
            onCanceled: {
                root.box = null
                panning = false
            }
            onClicked: mouse => {
                if (moved || mouse.button !== Qt.LeftButton)
                    return
                const w = root.wireAt(root.toWorld(Qt.point(mouse.x, mouse.y)), "")
                if (w) {
                    root.selectWire(w)
                } else if (!(mouse.modifiers & (Qt.ControlModifier | Qt.ShiftModifier))) {
                    root.selectWire(null)
                    root.select("", false)
                    root.selectedFrame = -1
                    root.selectedReroute = null
                }
            }
            TapHandler {
                acceptedButtons: Qt.RightButton
                onTapped: point => {
                    viewport.forceActiveFocus()
                    const w = root.wireAt(root.toWorld(point.position), "")
                    if (w) {
                        root.selectWire(w)
                        menus.openWire(w, point.position)
                    } else {
                        menus.openCanvas(point.position)
                    }
                }
            }
            onDoubleClicked: mouse => {
                if (!root.editable)
                    return
                const at = root.toWorld(Qt.point(mouse.x, mouse.y))
                const hit = root.wireHit(at, "", null)
                if (hit)
                    root.controller.addReroute(hit.wire.toNode, hit.wire.toPort, hit.segment, Math.round(at.x), Math.round(at.y))
                else
                    addPopup.openAt(Qt.point(mouse.x, mouse.y), null, "")
            }
            onWheel: wheel => root.zoomAt(Qt.point(wheel.x, wheel.y), root.zoom * Math.pow(1.0015, wheel.angleDelta.y))
        }
        Rectangle {
            objectName: "nodeSelectionBox"
            visible: !!root.box
            x: root.box ? Math.min(root.box.from.x, root.box.to.x) : 0
            y: root.box ? Math.min(root.box.from.y, root.box.to.y) : 0
            width: root.box ? Math.abs(root.box.to.x - root.box.from.x) : 0
            height: root.box ? Math.abs(root.box.to.y - root.box.from.y) : 0
            z: 3
            color: Qt.alpha(Theme.accent, 0.12)
            border.width: 1
            border.color: Theme.accent
        }
        Canvas {
            id: wires
            anchors.fill: parent
            function draw(ctx, a, b, colour, width) {
                const dx = Math.max(30, Math.abs(b.x - a.x) / 2)
                ctx.beginPath()
                ctx.moveTo(a.x, a.y)
                ctx.bezierCurveTo(a.x + dx, a.y, b.x - dx, b.y, b.x, b.y)
                ctx.strokeStyle = colour
                ctx.lineWidth = width
                ctx.stroke()
            }
            onPaint: {
                const ctx = getContext("2d")
                ctx.reset()
                ctx.setTransform(root.zoom, 0, 0, root.zoom, root.panX, root.panY)
                const nodes = {}
                for (const n of root.controller.nodes)
                    nodes[n.id] = n
                const chosen = root.controller.selection
                const p = root.pending
                for (const w of root.controller.wires) {
                    const a = nodes[w.fromNode], b = nodes[w.toNode]
                    if (!a || !b || (p && p.detachNode === w.toNode && p.detachPort === w.toPort))
                        continue
                    const thick = chosen.indexOf(w.fromNode) >= 0 || chosen.indexOf(w.toNode) >= 0
                    const marked = root.sameWire(w, root.selectedWire) || root.sameWire(w, root.landingWire)
                    const width = thick || marked || root.sameWire(w, root.hoveredWire) ? 2.4 : 1.6
                    const stops = root.wireStops(w)
                    for (let s = 0; s + 1 < stops.length; ++s)
                        draw(ctx, stops[s], stops[s + 1], marked || thick ? Theme.accent : root.wireColour(w.type), width)
                }
                if (p && nodes[p.fromNode]) {
                    const refused = root.target && root.target.problem !== ""
                    draw(ctx, root.outputPoint(nodes[p.fromNode], p.fromPort), Qt.point(p.x, p.y),
                         refused ? Theme.danger : root.wireColour(p.type), 2)
                }
            }
        }

        Item {
            id: world
            x: root.panX
            y: root.panY
            scale: root.zoom
            transformOrigin: Item.TopLeft

            NodeCanvasFrames {
                canvas: root
                graphViewport: viewport
                graphWorld: world
                canvasMenus: menus
            }
            NodeCanvasReroutes {
                canvas: root
                graphViewport: viewport
                graphWorld: world
                canvasMenus: menus
            }

            Repeater {
                model: root.controller.nodes
                delegate: Item {
                    id: card
                    required property var modelData
                    readonly property var node: modelData
                    readonly property bool chosen: root.controller.selection.indexOf(node.id) >= 0
                    objectName: "node_" + node.id
                    x: node.x
                    y: node.y
                    transform: Translate {
                        x: root.offsetOf(card.node.id).x
                        y: root.offsetOf(card.node.id).y
                    }
                    width: root.widthOf(node)
                    height: root.nodeHeight(node)
                    z: chosen ? 1 : 0
                    readonly property real faded: node.bypass ? 0.5 : 1
                    onXChanged: moved()
                    onYChanged: moved()
                    function moved() {
                        const back = x === node.x && y === node.y
                        if (back && root.positions[node.id] === undefined)
                            return
                        const next = Object.assign({}, root.positions)
                        if (back)
                            delete next[node.id]
                        else
                            next[node.id] = Qt.point(x, y)
                        root.positions = next
                        wires.requestPaint()
                    }
                    Accessible.role: Accessible.Button
                    Accessible.name: root.announcement(node)
                    Accessible.selected: chosen
                    Accessible.description: node.problem ? qsTr("Has a problem") : ""

                    Rectangle {
                        anchors.fill: parent
                        radius: 6
                        color: Theme.panel
                        opacity: card.faded
                    }
                    Rectangle {
                        objectName: "nodeEdge_" + card.node.id
                        anchors.fill: parent
                        radius: 6
                        color: "transparent"
                        border.width: card.chosen || card.node.problem ? 2 : 1
                        border.color: !card.node.known || (card.node.bypass && !card.chosen && !card.node.problem) ? "transparent"
                                      : card.node.problem ? (card.node.problemSeverity === "error" ? Theme.danger
                                                             : card.node.problemSeverity === "info" ? Theme.accent : Theme.warning)
                                      : card.chosen ? Theme.accent : Theme.line
                    }
                    Canvas {
                        objectName: "nodeBypassEdge_" + card.node.id
                        readonly property color edge: Theme.muted
                        visible: card.node.bypass && card.node.known && !card.chosen && !card.node.problem
                        anchors.fill: parent
                        onEdgeChanged: requestPaint()
                        onWidthChanged: requestPaint()
                        onHeightChanged: requestPaint()
                        onPaint: {
                            const ctx = getContext("2d")
                            ctx.reset()
                            ctx.setLineDash([4, 3])
                            ctx.lineWidth = 1
                            ctx.strokeStyle = edge
                            ctx.beginPath()
                            ctx.roundedRect(0.5, 0.5, width - 1, height - 1, 6, 6)
                            ctx.stroke()
                        }
                    }
                    Canvas {
                        objectName: "nodeUnknown_" + card.node.id
                        visible: !card.node.known
                        anchors.fill: parent
                        onPaint: {
                            const ctx = getContext("2d")
                            ctx.reset()
                            ctx.setLineDash([4, 3])
                            ctx.lineWidth = 2
                            ctx.strokeStyle = Theme.danger
                            ctx.strokeRect(1, 1, width - 2, height - 2)
                        }
                    }
                    MouseArea {
                        anchors.fill: parent
                        drag.target: root.editable ? card : null
                        drag.threshold: 4
                        property bool dragged: false
                        property bool narrow: false
                        onPressed: mouse => {
                            viewport.forceActiveFocus()
                            dragged = false
                            const adding = mouse.modifiers & (Qt.ControlModifier | Qt.ShiftModifier)
                            narrow = card.chosen && !adding && root.controller.selection.length > 1
                            if (!card.chosen || adding)
                                root.select(card.node.id, adding)
                        }
                        onPositionChanged: {
                            dragged = drag.active
                            const many = root.controller.selection.length > 1
                            root.dragBy = dragged && card.chosen && many
                                          ? { lead: card.node.id, dx: card.x - card.node.x, dy: card.y - card.node.y } : null
                            root.landingWire = dragged && card.chosen && !many ? root.landing(card) : null
                        }
                        onReleased: {
                            const onto = root.landingWire
                            root.landingWire = null
                            root.dragBy = null
                            if (!dragged) {
                                if (narrow)
                                    root.select(card.node.id, false)
                                return
                            }
                            const moving = card.chosen ? root.controller.selection : [card.node.id]
                            root.controller.moveNodes(moving, Math.round(card.x) - card.node.x, Math.round(card.y) - card.node.y)
                            if (onto)
                                root.controller.putNodeOnWire(card.node.id, onto.fromNode, onto.fromPort, onto.toNode, onto.toPort)
                        }
                        onDoubleClicked: if (card.node.group) root.controller.enterGroup(card.node.id)
                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: point => {
                                viewport.forceActiveFocus()
                                if (!card.chosen)
                                    root.select(card.node.id, false)
                                menus.openNode(root.controller.selection.slice(), card.mapToItem(viewport, point.position))
                            }
                        }
                    }
                    Item {
                        objectName: "nodeTitleRow_" + card.node.id
                        x: 8
                        width: parent.width - 16
                        height: root.headerHeight
                        Icon {
                            id: problemMark
                            objectName: "nodeProblemMark_" + card.node.id
                            readonly property bool isError: card.node.problemSeverity === "error"
                            readonly property bool isInfo: card.node.problemSeverity === "info"
                            visible: card.node.problem
                            anchors.verticalCenter: parent.verticalCenter
                            iconRole: isError ? "notice-error" : isInfo ? "notice-info" : "notice-warning"
                            size: 14
                            color: isError ? Theme.danger : isInfo ? Theme.accent : Theme.warning
                            accentColor: color
                        }
                        Label {
                            objectName: "nodeTitle_" + card.node.id
                            opacity: card.faded
                            x: problemMark.visible ? problemMark.width + 6 : 0
                            width: (bypassChip.visible ? bypassChip.x : idLabel.x) - x - 8
                            anchors.verticalCenter: parent.verticalCenter
                            text: card.node.title !== "" ? card.node.title : card.node.type
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }
                        Rectangle {
                            id: bypassChip
                            objectName: "nodeBypassed_" + card.node.id
                            visible: card.node.bypass
                            x: idLabel.x - width - 6
                            anchors.verticalCenter: parent.verticalCenter
                            width: bypassLabel.implicitWidth + 10
                            height: bypassLabel.implicitHeight + 2
                            radius: 3
                            color: Theme.raised
                            border.width: 1
                            border.color: Theme.line
                            Label {
                                id: bypassLabel
                                anchors.centerIn: parent
                                text: root.bypassedText
                                font: bypassedMetrics.font
                                color: Theme.muted
                                textFormat: Text.PlainText
                            }
                        }
                        Label {
                            id: idLabel
                            objectName: "nodeId_" + card.node.id
                            visible: root.renaming !== card.node.id
                            opacity: card.faded
                            x: parent.width - width
                            width: Math.min(implicitWidth, parent.width / 2)
                            anchors.verticalCenter: parent.verticalCenter
                            text: card.node.id
                            font: idMetrics.font
                            color: Theme.muted
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }
                    }
                    Loader {
                        active: root.renaming === card.node.id
                        x: 4
                        y: 2
                        z: 2
                        width: parent.width - 8
                        sourceComponent: Column {
                            TextField {
                                id: renameField
                                objectName: "nodeRenameField"
                                width: parent.width
                                font.pixelSize: 11
                                text: card.node.id
                                selectByMouse: true
                                readonly property string problem: text === card.node.id ? "" : root.controller.nodeNameRefusal(card.node.id, text)
                                Accessible.name: qsTr("Node name")
                                Accessible.description: problem
                                background: Rectangle {
                                    color: Theme.field
                                    radius: 2
                                    border.width: renameField.problem !== "" || renameField.activeFocus ? 2 : 1
                                    border.color: renameField.problem !== "" ? Theme.danger
                                                : renameField.activeFocus ? Theme.focus : Theme.line
                                }
                                Component.onCompleted: {
                                    forceActiveFocus()
                                    selectAll()
                                }
                                onAccepted: root.finishRename(text)
                                onActiveFocusChanged: if (!activeFocus && root.renaming === card.node.id) root.cancelRename()
                                Keys.onEscapePressed: root.cancelRename()
                                Keys.onShortcutOverride: event => event.accepted = event.key === Qt.Key_Escape
                            }
                            Item {
                                visible: renameField.problem !== ""
                                width: parent.width
                                height: visible ? Math.max(renameProblemIcon.height, renameProblem.implicitHeight) + 12 : 0
                                PopoverBackground {
                                    anchors.fill: parent
                                }
                                Icon {
                                    id: renameProblemIcon
                                    x: 6
                                    y: 6
                                    iconRole: "notice-warning"
                                    size: 14
                                    color: Theme.danger
                                    accentColor: Theme.danger
                                }
                                Label {
                                    id: renameProblem
                                    objectName: "nodeRenameProblem"
                                    x: renameProblemIcon.x + renameProblemIcon.width + 6
                                    y: 6
                                    width: parent.width - x - 6
                                    wrapMode: Text.Wrap
                                    font.pixelSize: 11
                                    color: Theme.text
                                    textFormat: Text.PlainText
                                    text: renameField.problem
                                }
                            }
                        }
                    }
                    NodePort {
                        objectName: "nodeCollapsedInput_" + card.node.id
                        visible: card.node.collapsed && card.node.inputs.length > 0
                        opacity: card.faded
                        x: -width / 2
                        y: (root.headerHeight - height) / 2
                        type: card.node.inputs.length > 0 ? card.node.inputs[0].type : "Any"
                    }
                    NodePort {
                        objectName: "nodeCollapsedOutput_" + card.node.id
                        visible: card.node.collapsed && card.node.outputs.length > 0
                        opacity: card.faded
                        x: parent.width - width / 2
                        y: (root.headerHeight - height) / 2
                        type: card.node.outputs.length > 0 ? card.node.outputs[0].type : "Any"
                    }
                    Column {
                        objectName: "nodeRows_" + card.node.id
                        visible: !card.node.collapsed
                        opacity: card.faded
                        y: root.headerHeight
                        width: parent.width
                        Repeater {
                            model: card.node.fields
                            delegate: Item {
                                id: fieldRow
                                required property var modelData
                                width: card.width
                                height: root.rowHeight
                                Label {
                                    id: fieldName
                                    x: 8
                                    width: Math.min(implicitWidth, parent.width - 16)
                                    anchors.verticalCenter: parent.verticalCenter
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                    text: root.fieldName(fieldRow.modelData.name)
                                }
                                Label {
                                    x: fieldName.x + fieldName.width + 12
                                    width: parent.width - x - 8
                                    anchors.verticalCenter: parent.verticalCenter
                                    horizontalAlignment: Text.AlignRight
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                    font: monoMetrics.font
                                    color: Theme.muted
                                    text: fieldRow.modelData.text
                                }
                            }
                        }
                        Label {
                            visible: card.node.lua
                            x: 8
                            width: card.width - 16
                            height: visible ? root.rowHeight : 0
                            verticalAlignment: Text.AlignVCenter
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            font.family: "monospace"
                            color: root.controller.trusted ? Theme.muted : Theme.warning
                            text: root.controller.trusted ? card.node.code.split("\n")[0] : qsTr("Not trusted")
                        }
                        Repeater {
                            model: card.node.inputs
                            delegate: Item {
                                id: inputRow
                                required property var modelData
                                readonly property bool editsHere: modelData.shown === true && !modelData.wired
                                readonly property bool refused: root.pending !== null
                                    && !(root.pending.detachNode === card.node.id && root.pending.detachPort === modelData.name)
                                    && root.controller.wireProblem(root.pending.fromNode, root.pending.fromPort, card.node.id, modelData.name) !== ""
                                objectName: "nodeInput_" + card.node.id + "_" + modelData.name
                                width: card.width
                                height: root.rowHeight
                                opacity: refused ? 0.35 : 1
                                NodePort {
                                    x: -width / 2
                                    anchors.verticalCenter: parent.verticalCenter
                                    type: inputRow.modelData.type
                                    hollow: !inputRow.modelData.wired && inputRow.modelData.constant !== ""
                                }
                                Label {
                                    id: inputName
                                    x: 10
                                    width: Math.min(implicitWidth, parent.width - 18)
                                    anchors.verticalCenter: parent.verticalCenter
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                    text: inputRow.modelData.name
                                }
                                Label {
                                    objectName: "nodeConstant_" + card.node.id + "_" + inputRow.modelData.name
                                    visible: inputRow.modelData.constant !== "" && !inputRow.editsHere
                                    x: inputName.x + inputName.width + 12
                                    width: parent.width - x - 8
                                    anchors.verticalCenter: parent.verticalCenter
                                    horizontalAlignment: Text.AlignRight
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                    font: monoMetrics.font
                                    color: Theme.muted
                                    text: inputRow.modelData.constant
                                }
                                Loader {
                                    id: shownEditor
                                    objectName: "nodeShown_" + card.node.id + "_" + inputRow.modelData.name
                                    active: inputRow.editsHere
                                    x: inputName.x + inputName.width + 8
                                    width: parent.width - x - 8
                                    anchors.verticalCenter: parent.verticalCenter
                                    sourceComponent: NodeFieldEditor {
                                        controller: root.controller
                                        field: inputRow.modelData.field
                                        node: card.node.id
                                        onCard: true
                                        editable: root.editable
                                        monoFont: monoMetrics.font
                                        readonly property bool tipShown: ToolTip.text !== "" && (shownHover.hovered || shownEditor.activeFocus)
                                        ToolTip.visible: tipShown
                                        ToolTip.text: refusal
                                        HoverHandler {
                                            id: shownHover
                                        }
                                    }
                                }
                                TapHandler {
                                    acceptedButtons: Qt.RightButton
                                    gesturePolicy: TapHandler.WithinBounds
                                    onTapped: point => menus.openPort(card.node.id, inputRow.modelData, true, inputRow.mapToItem(viewport, point.position))
                                }
                                MouseArea {
                                    x: -8
                                    width: 18
                                    height: parent.height
                                    enabled: root.editable && inputRow.modelData.wired
                                    cursorShape: enabled ? Qt.CrossCursor : Qt.ArrowCursor
                                    preventStealing: true
                                    onPressed: mouse => {
                                        if (!root.pickUpWire(card.node.id, inputRow.modelData.name, mapToItem(viewport, mouse.x, mouse.y)))
                                            mouse.accepted = false
                                    }
                                    onPositionChanged: mouse => root.dragWire(mapToItem(viewport, mouse.x, mouse.y))
                                    onReleased: mouse => root.dropWire(mapToItem(viewport, mouse.x, mouse.y))
                                }
                            }
                        }
                        Repeater {
                            model: root.shownOutputs(card.node)
                            delegate: Item {
                                id: outputRow
                                required property var modelData
                                objectName: "nodeOutput_" + card.node.id + "_" + modelData.name
                                width: card.width
                                height: root.rowHeight
                                Label {
                                    x: 8
                                    width: parent.width - 18
                                    anchors.verticalCenter: parent.verticalCenter
                                    horizontalAlignment: Text.AlignRight
                                    elide: Text.ElideLeft
                                    textFormat: Text.PlainText
                                    text: outputRow.modelData.name
                                }
                                NodePort {
                                    x: parent.width - width / 2
                                    anchors.verticalCenter: parent.verticalCenter
                                    type: outputRow.modelData.type
                                }
                                TapHandler {
                                    acceptedButtons: Qt.RightButton
                                    gesturePolicy: TapHandler.WithinBounds
                                    onTapped: point => menus.openPort(card.node.id, outputRow.modelData, false, outputRow.mapToItem(viewport, point.position))
                                }
                                MouseArea {
                                    x: parent.width - 10
                                    width: 18
                                    height: parent.height
                                    enabled: root.editable
                                    cursorShape: Qt.CrossCursor
                                    preventStealing: true
                                    onPressed: mouse => root.startWire(card.node.id, outputRow.modelData.name, outputRow.modelData.type,
                                                                       mapToItem(viewport, mouse.x, mouse.y))
                                    onPositionChanged: mouse => root.dragWire(mapToItem(viewport, mouse.x, mouse.y))
                                    onReleased: mouse => root.dropWire(mapToItem(viewport, mouse.x, mouse.y))
                                }
                            }
                        }
                        Label {
                            id: foldRow
                            readonly property int hidden: card.node.outputs.length - root.shownOutputs(card.node).length
                            objectName: "nodeFold_" + card.node.id
                            visible: root.foldable(card.node)
                            x: 8
                            width: card.width - 16
                            height: visible ? root.rowHeight : 0
                            horizontalAlignment: Text.AlignRight
                            verticalAlignment: Text.AlignVCenter
                            color: Theme.accent
                            text: hidden > 0 ? (hidden === 1 ? qsTr("1 more output") : qsTr("%n more outputs", "", hidden))
                                             : qsTr("Fewer outputs")
                            Accessible.role: Accessible.Button
                            Accessible.name: text
                            MouseArea {
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    const next = Object.assign({}, root.unfolded)
                                    next[card.node.id] = !next[card.node.id]
                                    root.unfolded = next
                                    wires.requestPaint()
                                }
                            }
                        }
                    }
                }
            }
        }

        Rectangle {
            objectName: "nodeWireRefusal"
            readonly property string message: root.target && root.target.problem !== "" ? root.target.problem : root.refusal
            readonly property point at: root.pending && root.pending.at ? root.pending.at : Qt.point(viewport.width / 2, viewport.height - 40)
            visible: message !== ""
            x: Math.min(viewport.width - width - 8, Math.max(8, at.x + 14))
            y: Math.min(viewport.height - height - 8, Math.max(8, at.y + 14))
            width: Math.min(320, refusalText.implicitWidth + 16)
            height: refusalText.implicitHeight + 10
            radius: 3
            color: Theme.panel
            border.width: 1
            border.color: Theme.danger
            Label {
                id: refusalText
                objectName: "nodeWireRefusalText"
                x: 8
                y: 5
                width: parent.width - 16
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: parent.message
            }
        }

        RoundButton {
            id: insertButton
            objectName: "nodeWireInsert"
            readonly property var wire: root.hoveredWire ?? root.selectedWire
            readonly property point middle: wire ? root.wireMiddle(wire) ?? Qt.point(0, 0) : Qt.point(0, 0)
            visible: wire !== null && root.editable && root.pending === null && root.landingWire === null
                     && root.wireLength(wire) >= 64
            x: middle.x - width / 2
            y: middle.y - height / 2
            width: 22
            height: 22
            padding: 3
            focusPolicy: Qt.NoFocus
            icon.source: IconTheme.image("add", IconTheme.normal, IconTheme.accent, false)
            icon.color: "transparent"
            Accessible.name: qsTr("Insert a node here")
            ToolTip.visible: hovered
            ToolTip.text: Accessible.name
            onHoveredChanged: if (hovered) root.hoveredWire = wire
            onClicked: root.openInsert(wire, Qt.point(middle.x, middle.y + height))
        }

        onActiveFocusChanged: if (!activeFocus) {
            root.spaceHeld = false
            if (root.compareHeldKey !== 0) {
                root.compareHeldKey = 0
                root.controller.cancelCompareHold()
            }
        }
        Keys.onShortcutOverride: event => event.accepted = (event.key === Qt.Key_Escape && (root.pending !== null || root.selectedWire !== null))
                                                          || (event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier)
                                                          || root.claims(root.action(event))
        Keys.onReleased: event => {
            if (event.key === Qt.Key_Space && !event.isAutoRepeat) {
                root.spaceHeld = false
                event.accepted = true
            } else if (root.compareHeldKey !== 0 && (event.key === root.compareHeldKey || root.action(event) === "NODE_GRAPH_COMPARE_SOURCE")) {
                if (!event.isAutoRepeat)
                    root.compareHeldKey = 0
                root.controller.compareKeyReleased(event.isAutoRepeat)
                event.accepted = true
            }
        }
        Keys.onPressed: event => {
            const symbol = root.action(event)
            if (event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier) {
                root.spaceHeld = true
                event.accepted = true
            } else if (symbol === "NODE_GRAPH_COMPARE_SOURCE") {
                if (root.controller.videoPreview) {
                    if (!event.isAutoRepeat)
                        root.compareHeldKey = event.key
                    root.controller.compareKeyPressed(event.isAutoRepeat)
                    event.accepted = true
                }
            } else if (symbol !== "") {
                if (root.runHotkey(symbol))
                    event.accepted = true
            } else if (event.key === Qt.Key_Escape && root.pending) {
                root.pending = null
                root.target = null
                event.accepted = true
            } else if (event.key === Qt.Key_Escape && root.selectedWire) {
                root.selectWire(null)
                event.accepted = true
            } else if (!(event.modifiers & (Qt.ControlModifier | Qt.AltModifier)) && root.editable && event.text.length === 1
                       && /\S/.test(event.text)) {
                addPopup.openAt(null, null, event.text)
                event.accepted = true
            }
        }
    }

    Rectangle {
        objectName: "nodeCanvasDim"
        parent: viewport
        anchors.fill: parent
        z: 3.5
        visible: trustBar.visible
        color: Qt.alpha(Theme.background, 0.5)
    }

    NodeMinimap {
        objectName: "nodeMinimap"
        canvas: root
        parent: viewport
        visible: root.minimapShown && root.controller.hasGraph
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 12
        z: 4
    }

    NodeCanvasMenus {
        id: menus
        objectName: "nodeCanvasMenus"
        canvas: root
    }

    NodeAddPopup {
        id: addPopup
        controller: root.controller
        parent: viewport
        onChosen: type => root.addAt(type)
        onSnippetChosen: (tier, name) => root.addSnippetAt(tier, name)
    }

    ColumnLayout {
        objectName: "nodeGraphEmpty"
        visible: !root.controller.hasGraph && root.controller.available
        anchors.centerIn: parent
        width: Math.min(parent.width - 48, 420)
        spacing: 10
        Icon {
            Layout.alignment: Qt.AlignHCenter
            iconRole: "node-editor"
            size: 32
        }
        Label {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            font.bold: true
            wrapMode: Text.Wrap
            text: root.controller.unreadable !== "" ? qsTr("This graph can’t be read") : qsTr("This file has no node effects yet")
        }
        Label {
            objectName: "nodeGraphEmptyText"
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: Theme.muted
            textFormat: Text.PlainText
            text: root.controller.unreadable !== "" ? root.controller.unreadable
                  : qsTr("A graph turns karaoke lines into new lines. It is saved in the file as a Comment line, and the lines it writes are marked fx with its name.")
        }
        RowLayout {
            visible: root.controller.unreadable === ""
            Layout.alignment: Qt.AlignHCenter
            spacing: 8
            PrimaryButton {
                objectName: "nodeGraphNew"
                text: qsTr("New graph")
                icon.source: IconTheme.image("add", Theme.onAccent, Theme.onAccent, false)
                icon.color: "transparent"
                enabled: root.editable
                onClicked: root.controller.newGraph()
            }
            Button {
                id: presetButton
                objectName: "nodeGraphFromPreset"
                text: qsTr("From a preset")
                enabled: root.editable
                down: presetMenu.visible
                onClicked: presetMenu.popup(presetButton, 0, presetButton.height)
                Accessible.role: Accessible.ButtonMenu
            }
            Button {
                id: libraryButton
                objectName: "nodeGraphFromLibrary"
                text: qsTr("From the library")
                icon.source: IconTheme.image("node-library", enabled ? IconTheme.normal : IconTheme.disabled,
                                             enabled ? IconTheme.accent : IconTheme.disabled, false)
                icon.color: "transparent"
                enabled: root.editable && !libraryMenu.empty
                down: libraryMenu.visible
                onClicked: libraryMenu.popup(libraryButton, 0, libraryButton.height)
                Accessible.role: Accessible.ButtonMenu
            }
        }
    }

    NodePresetMenu {
        id: presetMenu
        controller: root.controller
    }
    NodeLibraryMenu {
        id: libraryMenu
        controller: root.controller
        onManage: root.manageLibrary()
    }
}
