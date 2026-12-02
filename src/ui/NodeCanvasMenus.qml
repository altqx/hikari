pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import Hikari.Ui

Item {
    id: menus
    required property NodeGraphCanvas canvas
    readonly property NodeEffectsController controller: canvas.controller
    property var nodes: []
    property point at: Qt.point(0, 0)
    property var wire: null
    property var port: null
    property int frame: -1
    readonly property var single: nodes.length === 1 ? canvas.nodeById(nodes[0]) : null
    readonly property bool editable: canvas.editable

    function every(flag) {
        return nodes.length > 0 && nodes.every(id => canvas.nodeById(id)?.[flag] === true)
    }
    function portName(node, port) {
        //: A node's port in a heading: "pop › scale"
        return qsTr("%1 › %2").arg(node, port)
    }
    function openNode(ids, point) {
        nodes = ids
        at = point
        nodeMenu.popup(canvas.keyTarget, point.x, point.y)
    }
    function openCanvas(point) {
        at = point
        canvasMenu.popup(canvas.keyTarget, point.x, point.y)
    }
    function openWire(w, point) {
        wire = w
        at = point
        wireMenu.popup(canvas.keyTarget, point.x, point.y)
    }
    function openFrame(index, point) {
        frame = index
        at = point
        frameMenu.popup(canvas.keyTarget, point.x, point.y)
    }
    function openPort(node, entry, input, point) {
        port = { node: node, name: entry.name, type: entry.type, typeTitle: entry.typeTitle, input: input,
                 wired: entry.wired, changed: input && entry.changed, fallback: input ? entry.fallback : "",
                 hasField: input && entry.hasField === true, shown: input && entry.shown === true }
        at = point
        portMenu.popup(canvas.keyTarget, point.x, point.y)
    }

    ShellMenu {
        id: nodeMenu
        objectName: "nodeMenu"
        MenuHeading {
            objectName: "nodeMenuHeading"
            visible: menus.nodes.length > 1
            height: visible ? implicitHeight : 0
            //: The node menu's heading when it acts on several nodes: "3 nodes"
            text: qsTr("%n nodes", "", menus.nodes.length)
        }
        ShellMenuItem {
            objectName: "nodeMenuRename"
            iconRole: "edit"
            visible: menus.single !== null
            height: visible ? implicitHeight : 0
            text: qsTr("Rename…")
            command: "NODE_GRAPH_RENAME"
            enabled: menus.editable
            onTriggered: menus.canvas.startRename(menus.nodes[0])
        }
        ShellMenuItem {
            objectName: "nodeMenuDuplicate"
            iconRole: "duplicate"
            text: qsTr("Duplicate")
            command: "NODE_GRAPH_DUPLICATE"
            enabled: menus.editable
            onTriggered: menus.controller.duplicateSelection()
        }
        ShellMenuItem {
            objectName: "nodeMenuCopy"
            iconRole: "edit-copy"
            text: qsTr("Copy")
            command: "NODE_GRAPH_COPY"
            onTriggered: menus.controller.copySelection()
        }
        ShellMenuItem {
            objectName: "nodeMenuCut"
            iconRole: "edit-cut"
            text: qsTr("Cut")
            command: "NODE_GRAPH_CUT"
            enabled: menus.editable
            onTriggered: menus.controller.cutSelection()
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeMenuDisconnect"
            iconRole: "node-disconnect"
            text: qsTr("Disconnect all")
            enabled: menus.editable
            onTriggered: {
                for (const id of menus.nodes)
                    menus.controller.disconnectAll(id)
            }
        }
        ShellMenuItem {
            objectName: "nodeMenuBypass"
            text: qsTr("Bypass")
            command: "NODE_GRAPH_BYPASS"
            checkable: true
            checked: menus.every("bypass")
            enabled: menus.editable
            onTriggered: {
                menus.controller.setBypassed(menus.nodes, !menus.every("bypass"))
                checked = Qt.binding(() => menus.every("bypass"))
            }
        }
        ShellMenuItem {
            objectName: "nodeMenuCollapse"
            text: qsTr("Collapse")
            command: "NODE_GRAPH_COLLAPSE"
            checkable: true
            checked: menus.every("collapsed")
            enabled: menus.editable
            onTriggered: {
                menus.controller.setCollapsed(menus.nodes, !menus.every("collapsed"))
                checked = Qt.binding(() => menus.every("collapsed"))
            }
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeMenuGroup"
            iconRole: "layers"
            text: qsTr("Group")
            command: "NODE_GRAPH_GROUP"
            enabled: menus.editable
            onTriggered: menus.canvas.runHotkey("NODE_GRAPH_GROUP")
        }
        ShellMenuItem {
            objectName: "nodeMenuFrame"
            iconRole: "node-frame"
            text: qsTr("Put in a frame")
            command: "NODE_GRAPH_FRAME"
            enabled: menus.editable
            onTriggered: menus.canvas.putInFrame(menus.nodes)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeMenuAbout"
            iconRole: "help"
            visible: menus.single !== null && menus.single.known && !menus.single.type.startsWith("plugin:")
            height: visible ? implicitHeight : 0
            //: Opens the user guide at the node's page: About “Transform”
            text: menus.single ? qsTr("About “%1”").arg(menus.single.title) : ""
            command: "NODE_GRAPH_ABOUT"
            onTriggered: menus.controller.openNodeGuide(menus.single.type)
        }
        ShellMenuItem {
            objectName: "nodeMenuDelete"
            iconRole: "delete"
            text: qsTr("Delete")
            command: "NODE_GRAPH_DELETE"
            danger: true
            enabled: menus.editable
            onTriggered: menus.canvas.runHotkey("NODE_GRAPH_DELETE")
        }
    }

    ShellMenu {
        id: canvasMenu
        objectName: "nodeCanvasMenu"
        ShellMenuItem {
            objectName: "nodeCanvasMenuAdd"
            iconRole: "add"
            text: qsTr("Add node…")
            command: "NODE_GRAPH_ADD_NODE"
            enabled: menus.editable
            onTriggered: menus.canvas.openAdd(menus.at)
        }
        ShellMenuItem {
            objectName: "nodeCanvasMenuPaste"
            iconRole: "edit-paste"
            text: qsTr("Paste")
            command: "NODE_GRAPH_PASTE"
            enabled: menus.editable && menus.controller.canPaste
            onTriggered: menus.canvas.pasteAt(menus.at)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeCanvasMenuSelectAll"
            iconRole: "select-all"
            text: qsTr("Select all")
            command: "NODE_GRAPH_SELECT_ALL"
            onTriggered: menus.canvas.runHotkey("NODE_GRAPH_SELECT_ALL")
        }
        ShellMenuItem {
            objectName: "nodeCanvasMenuFrame"
            iconRole: "node-frame"
            text: qsTr("Add a frame")
            command: "NODE_GRAPH_FRAME"
            enabled: menus.editable
            onTriggered: menus.canvas.addFrameAt(menus.at)
        }
        ShellMenuItem {
            objectName: "nodeCanvasMenuFit"
            iconRole: "zoom-reset"
            text: qsTr("Fit the graph")
            command: "NODE_GRAPH_FIT"
            onTriggered: menus.canvas.runHotkey("NODE_GRAPH_FIT")
        }
        ShellMenuItem {
            objectName: "nodeCanvasMenuZoom"
            iconRole: "zoom-reset"
            text: qsTr("Zoom to 100 %")
            command: "NODE_GRAPH_ZOOM_100"
            onTriggered: menus.canvas.runHotkey("NODE_GRAPH_ZOOM_100")
        }
    }

    ShellMenu {
        id: wireMenu
        objectName: "nodeWireMenu"
        MenuHeading {
            objectName: "nodeWireMenuHeading"
            //: A wire's menu heading: "sweep › colour → pop › colour"
            text: menus.wire ? qsTr("%1 → %2").arg(menus.portName(menus.wire.fromNode, menus.wire.fromPort),
                                                   menus.portName(menus.wire.toNode, menus.wire.toPort)) : ""
        }
        ShellMenuItem {
            objectName: "nodeWireMenuInsert"
            iconRole: "add"
            text: qsTr("Insert a node here…")
            enabled: menus.editable
            onTriggered: menus.canvas.openInsert(menus.wire, menus.at)
        }
        ShellMenuItem {
            objectName: "nodeWireMenuReroute"
            iconRole: "node-reroute"
            text: qsTr("Add a reroute point")
            enabled: menus.editable
            onTriggered: menus.canvas.addRerouteAt(menus.wire, menus.at)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeWireMenuGoFrom"
            iconRole: "go-to-selection"
            text: menus.wire ? qsTr("Go to “%1”").arg(menus.wire.fromNode) : ""
            onTriggered: menus.canvas.goTo(menus.wire.fromNode)
        }
        ShellMenuItem {
            objectName: "nodeWireMenuGoTo"
            iconRole: "go-to-selection"
            text: menus.wire ? qsTr("Go to “%1”").arg(menus.wire.toNode) : ""
            onTriggered: menus.canvas.goTo(menus.wire.toNode)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeWireMenuDisconnect"
            iconRole: "node-disconnect"
            text: qsTr("Disconnect")
            command: "NODE_GRAPH_DELETE"
            enabled: menus.editable
            onTriggered: menus.canvas.removeWire(menus.wire)
        }
    }

    ShellMenu {
        id: portMenu
        objectName: "nodePortMenu"
        MenuHeading {
            objectName: "nodePortMenuHeading"
            //: A port's menu heading: "pop › scale · Number"
            text: menus.port ? qsTr("%1 · %2").arg(menus.portName(menus.port.node, menus.port.name), menus.port.typeTitle) : ""
        }
        ShellMenuItem {
            objectName: "nodePortMenuConnect"
            iconRole: "link"
            text: menus.port && !menus.port.input ? qsTr("Connect to…") : qsTr("Connect from…")
            enabled: menus.editable
            onTriggered: connectPopup.openFor(menus.port, menus.at)
        }
        ShellMenuItem {
            objectName: "nodePortMenuDisconnect"
            iconRole: "node-disconnect"
            visible: menus.port !== null && menus.port.wired
            height: visible ? implicitHeight : 0
            text: qsTr("Disconnect")
            enabled: menus.editable
            onTriggered: menus.port.input ? menus.controller.disconnectInput(menus.port.node, menus.port.name)
                                          : menus.controller.disconnectOutput(menus.port.node, menus.port.name)
        }
        ShellMenuItem {
            objectName: "nodePortMenuReset"
            iconRole: "restore-default"
            visible: menus.port !== null && menus.port.changed
            height: visible ? implicitHeight : 0
            //: Sets an input's field back to its default: "Reset to 100"
            text: menus.port ? (menus.port.fallback !== "" ? qsTr("Reset to %1").arg(menus.port.fallback) : qsTr("Reset to the default")) : ""
            enabled: menus.editable
            onTriggered: menus.controller.resetField(menus.port.node, menus.port.name)
        }
        ShellMenuItem {
            objectName: "nodePortMenuShow"
            visible: menus.port !== null && menus.port.hasField
            height: visible ? implicitHeight : 0
            //: A check row in an input's menu: edit the input's value on the node's card
            text: qsTr("Show on the node")
            checkable: true
            checked: menus.port !== null && menus.port.shown
            enabled: menus.editable
            onTriggered: menus.controller.setShown(menus.port.node, menus.port.name, !menus.port.shown)
        }
    }

    Popup {
        id: connectPopup
        objectName: "nodeConnectPopup"
        property var port: null
        readonly property var choices: port ? menus.controller.connectChoices(port.node, port.name, port.input) : []
        readonly property var shown: {
            const query = connectSearch.text.trim().toLowerCase()
            return choices.filter(c => query === "" || c.node.toLowerCase().indexOf(query) >= 0
                                  || c.port.toLowerCase().indexOf(query) >= 0 || c.title.toLowerCase().indexOf(query) >= 0)
        }
        parent: menus.canvas.keyTarget
        width: 280
        height: Math.min(320, connectColumn.implicitHeight + topPadding + bottomPadding)
        padding: 6
        focus: true
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

        function openFor(p, point) {
            port = p
            x = Math.max(0, Math.min(parent.width - width, point.x))
            y = Math.max(0, Math.min(parent.height - height, point.y))
            connectSearch.text = ""
            open()
            connectSearch.forceActiveFocus()
            connectList.currentIndex = shown.length > 0 ? 0 : -1
        }
        function choose(index) {
            const c = shown[index]
            if (!c)
                return
            const problem = port.input ? menus.controller.connectPorts(c.node, c.port, port.node, port.name)
                                       : menus.controller.connectPorts(port.node, port.name, c.node, c.port)
            menus.canvas.showRefusal(problem)
            close()
            menus.canvas.keyTarget.forceActiveFocus()
        }

        Column {
            id: connectColumn
            width: parent.width
            spacing: 4
            TextField {
                id: connectSearch
                objectName: "nodeConnectSearch"
                width: parent.width
                placeholderText: connectPopup.port && !connectPopup.port.input ? qsTr("Search inputs") : qsTr("Search outputs")
                Accessible.name: placeholderText
                onTextChanged: connectList.currentIndex = connectPopup.shown.length > 0 ? 0 : -1
                Keys.onDownPressed: connectList.incrementCurrentIndex()
                Keys.onUpPressed: connectList.decrementCurrentIndex()
                Keys.onReturnPressed: connectPopup.choose(connectList.currentIndex)
                Keys.onEnterPressed: connectPopup.choose(connectList.currentIndex)
            }
            Label {
                objectName: "nodeConnectNone"
                visible: connectPopup.shown.length === 0
                width: parent.width
                wrapMode: Text.Wrap
                color: Theme.muted
                text: connectPopup.port && !connectPopup.port.input ? qsTr("No input can take this output.")
                                                                    : qsTr("No output can feed this input.")
            }
            ListView {
                id: connectList
                objectName: "nodeConnectList"
                width: parent.width
                height: Math.min(contentHeight, 240)
                clip: true
                model: connectPopup.shown
                delegate: ItemDelegate {
                    id: choice
                    required property var modelData
                    required property int index
                    objectName: "nodeConnectChoice_" + index
                    width: ListView.view.width
                    highlighted: ListView.isCurrentItem
                    text: menus.portName(modelData.node, modelData.port)
                    Accessible.name: text + ", " + modelData.title
                    contentItem: Label {
                        readonly property color muted: choice.highlighted ? choice.palette.highlightedText : Theme.muted
                        textFormat: Text.StyledText
                        elide: Text.ElideRight
                        color: choice.highlighted ? choice.palette.highlightedText : choice.palette.text
                        text: Qt.escapeHtml(choice.text) + " <font color=\"" + muted + "\">" + Qt.escapeHtml(choice.modelData.title) + "</font>"
                    }
                    onClicked: connectPopup.choose(index)
                }
            }
        }
    }

    ShellMenu {
        id: frameMenu
        objectName: "nodeFrameMenu"
        ShellMenuItem {
            objectName: "nodeFrameMenuRename"
            iconRole: "edit"
            text: qsTr("Rename…")
            enabled: menus.editable
            onTriggered: menus.canvas.startFrameRename(menus.frame)
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeFrameMenuDelete"
            iconRole: "delete"
            //: Removes the frame but keeps the nodes in it
            text: qsTr("Delete the frame")
            command: "NODE_GRAPH_DELETE"
            danger: true
            enabled: menus.editable
            onTriggered: menus.canvas.removeFrame(menus.frame)
        }
    }
}
