pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Popup {
    id: popup
    objectName: "nodeAddPopup"
    required property NodeEffectsController controller
    property var at: null
    // The dragged wire, {fromNode, fromPort, type}: the new node takes it.
    property var from: null
    // One of controller.wires: the new node goes into it.
    property var into: null
    property string chip: "all"
    signal chosen(string type)
    signal snippetChosen(string tier, string name)
    width: Math.min(560, parent ? parent.width : 560)
    height: Math.min(420, parent ? parent.height : 420)
    padding: 0
    modal: false
    focus: true
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

    readonly property var typeTitles: ({
        Number: qsTr("Number"), Text: qsTr("Text"), Colour: qsTr("Colour"), Alpha: qsTr("Alpha"), Time: qsTr("Time"),
        Point: qsTr("Point"), Tags: qsTr("Tags"), Drawing: qsTr("Drawing"), Bool: qsTr("Yes or no"), Units: qsTr("Units")
    })
    readonly property bool hasPluginNodes: controller.catalogue.some(e => e.plugin !== "")
    readonly property var chips: {
        const out = [
            { id: "all", title: qsTr("All") },
            { id: "units", title: qsTr("Units"), categories: ["units"] },
            { id: "maths", title: qsTr("Maths"), categories: ["math", "values", "time", "audio"] },
            { id: "colour", title: qsTr("Colour"), categories: ["colours"] },
            { id: "tags", title: qsTr("Tags"), categories: ["tags"] },
            { id: "text", title: qsTr("Text"), categories: ["text", "drawings"] },
            { id: "snippets", title: qsTr("Snippets") }
        ]
        if (hasPluginNodes)
            out.push({ id: "plugins", title: qsTr("Plugins") })
        return out
    }
    readonly property bool fitting: from !== null || into !== null
    readonly property string query: search.text.trim().toLowerCase()

    function openAt(point, wire, text) {
        openWith(point, wire, null, text)
    }
    function openForInsert(point, wire) {
        openWith(point, null, wire, "")
    }
    function openWith(point, wire, insertInto, text) {
        at = point
        from = wire
        into = insertInto
        chip = "all"
        const host = parent
        x = point ? Math.max(0, Math.min(host.width - width, point.x)) : (host.width - width) / 2
        y = point ? Math.max(0, Math.min(host.height - height, point.y)) : Math.max(0, (host.height - height) / 3)
        search.text = text
        open()
        search.forceActiveFocus()
        search.cursorPosition = search.length
        list.currentIndex = nextChoosable(-1, 1)
    }

    readonly property var fits: {
        if (from)
            return controller.inputsTaking(from.type)
        if (!into)
            return null
        const taking = controller.inputsTaking(into.type)
        const feeding = controller.outputsFeeding(into.toNode, into.toPort)
        const out = {}
        for (const type in taking)
            if (feeding[type] !== undefined)
                out[type] = taking[type]
        return out
    }
    readonly property var nodes: {
        const insideGroup = controller.path.length > 0
        const all = controller.catalogue.filter(e => (insideGroup || !e.insideGroups) && (!fits || fits[e.type] !== undefined))
        return all.filter(e => !e.lua).concat(all.filter(e => e.lua))
    }
    readonly property var snippets: fitting ? [] : controller.snippets.map(s => ({
        kind: "snippet", tier: s.tier, name: s.name, title: s.title ?? s.name, plugin: s.plugin ?? ""
    }))
    function tierTitle(s) {
        return s.tier === "project" ? qsTr("This project") : s.tier === "user" ? qsTr("Yours") : s.plugin
    }
    function inChip(e) {
        const c = chips.find(x => x.id === chip)
        if (!c || c.id === "all")
            return true
        if (c.id === "plugins")
            return e.plugin !== ""
        return (c.categories ?? []).indexOf(e.category) >= 0
    }
    function matches(text) {
        return text.toLowerCase().indexOf(query) >= 0
    }
    readonly property var rows: {
        const out = []
        const nodeRow = e => ({ kind: "node", entry: e, title: e.title })
        const wantNodes = chip !== "snippets"
        const wantSnippets = chip === "all" || chip === "snippets"
        if (query !== "") {
            const byDescription = []
            if (wantNodes)
                for (const e of nodes) {
                    if (!inChip(e))
                        continue
                    if (matches(e.title))
                        out.push(nodeRow(e))
                    else if (matches(e.summary))
                        byDescription.push(Object.assign(nodeRow(e), { byDescription: true }))
                }
            if (wantSnippets)
                for (const s of snippets)
                    if (matches(s.title))
                        out.push(s)
            return out.concat(byDescription)
        }
        if (fitting) {
            out.push({ kind: "heading", title: fitHeading() })
            for (const e of nodes)
                out.push(nodeRow(e))
            return out
        }
        if (chip === "all") {
            const recent = controller.recent.map(r => nodes.find(e => e.type === r.type)).filter(e => !!e)
            if (recent.length > 0) {
                out.push({ kind: "heading", title: qsTr("Recently added") })
                for (const e of recent)
                    out.push(nodeRow(e))
            }
        }
        if (wantNodes) {
            let category = ""
            for (const e of nodes) {
                if (!inChip(e))
                    continue
                if (e.category !== category) {
                    category = e.category
                    out.push({ kind: "heading", title: e.categoryTitle })
                }
                out.push(nodeRow(e))
            }
        }
        if (wantSnippets) {
            let tier = null
            for (const s of snippets) {
                const title = tierTitle(s)
                if (title !== tier) {
                    tier = title
                    out.push({ kind: "heading", title: chip === "all" ? qsTr("Snippets · %1").arg(title) : title })
                }
                out.push(s)
            }
        }
        return out
    }
    readonly property int resultCount: rows.filter(r => r.kind !== "heading").length
    readonly property var current: list.currentIndex >= 0 && list.currentIndex < rows.length ? rows[list.currentIndex] : null

    function fitHeading() {
        if (from)
            //: Over the Add node list after a wire is dropped in empty space: "Nodes with a Tags input, for fade › tags"
            return qsTr("Nodes with a %1 input, for %2 › %3").arg(typeTitles[from.type] ?? from.type, from.fromNode, from.fromPort)
        //: Over the Add node list when inserting into a wire: "Nodes that fit sweep › colour → pop › colour"
        return qsTr("Nodes that fit %1 › %2 → %3 › %4").arg(into.fromNode, into.fromPort, into.toNode, into.toPort)
    }
    function trailing(row) {
        if (row.kind === "snippet")
            //: After a snippet's name in the Add node list, under a heading that already names its library
            return query === "" ? qsTr("snippet")
                                //: After a snippet's name in the Add node list: "Yours · snippet"
                                : qsTr("%1 · snippet").arg(tierTitle(row))
        if (fits)
            return "→ " + (fits[row.entry.type] ?? "")
        if (query === "")
            return ""
        //: After a plugin node's name in the Add node list: "Tags · plugin Sparkle"
        const where = row.entry.plugin !== "" ? qsTr("%1 · plugin %2").arg(row.entry.categoryTitle, row.entry.plugin)
                                              : row.entry.categoryTitle
        //: After a node found only by its description in the Add node list: "Units · in its description"
        return row.byDescription ? qsTr("%1 · in its description").arg(where) : where
    }
    function marked(text) {
        const i = query === "" ? -1 : text.toLowerCase().indexOf(query)
        if (i < 0)
            return Qt.escapeHtml(text)
        return Qt.escapeHtml(text.slice(0, i)) + "<font color=\"" + Theme.accent + "\">" + Qt.escapeHtml(text.slice(i, i + query.length))
                + "</font>" + Qt.escapeHtml(text.slice(i + query.length))
    }
    function nextChoosable(index, step) {
        for (let i = index + step; i >= 0 && i < rows.length; i += step)
            if (rows[i].kind !== "heading")
                return i
        return index >= 0 && index < rows.length ? index : -1
    }
    function nextChip(step) {
        const i = chips.findIndex(c => c.id === chip)
        chip = chips[(i + step + chips.length) % chips.length].id
    }
    function choose(index, keepOpen) {
        const row = rows[index]
        if (!row || row.kind === "heading")
            return
        const stay = keepOpen && !into
        if (!stay)
            close()
        if (row.kind === "snippet")
            snippetChosen(row.tier, row.name)
        else
            chosen(row.entry.type)
        if (!stay)
            return
        const base = at ?? Qt.point(parent.width / 2, parent.height / 2)
        at = Qt.point(base.x + 24, base.y + 24)
        from = null
        search.text = ""
        search.forceActiveFocus()
        list.currentIndex = nextChoosable(-1, 1)
    }

    background: Rectangle {
        color: Theme.panel
        border.width: 1
        border.color: Theme.line
        radius: 6
    }

    contentItem: ColumnLayout {
        spacing: 0
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: 10
            spacing: 6
            TextField {
                id: search
                objectName: "nodeAddSearch"
                Layout.fillWidth: true
                placeholderText: popup.into ? qsTr("Search nodes that fit") : qsTr("Search nodes, snippets and plugins")
                Accessible.name: placeholderText
                Keys.onTabPressed: event => {
                    if (!popup.fitting)
                        popup.nextChip(1)
                    event.accepted = true
                }
                Keys.onBacktabPressed: event => {
                    if (!popup.fitting)
                        popup.nextChip(-1)
                    event.accepted = true
                }
                Keys.onPressed: event => {
                    if (event.key === Qt.Key_Down) {
                        list.currentIndex = popup.nextChoosable(list.currentIndex, 1)
                    } else if (event.key === Qt.Key_Up) {
                        list.currentIndex = popup.nextChoosable(list.currentIndex, -1)
                    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                        popup.choose(list.currentIndex, (event.modifiers & Qt.ShiftModifier) !== 0)
                    } else {
                        return
                    }
                    event.accepted = true
                }
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 4
                Label {
                    objectName: "nodeAddLead"
                    color: Theme.muted
                    textFormat: Text.PlainText
                    text: popup.from ? qsTr("Wired from %1 › %2").arg(popup.from.fromNode, popup.from.fromPort)
                        : popup.into ? qsTr("Inserts between %1 › %2 and %3 › %4").arg(popup.into.fromNode, popup.into.fromPort,
                                                                                         popup.into.toNode, popup.into.toPort)
                        : popup.query !== "" ? qsTr("%n result(s) · Tab: next category", "", popup.resultCount)
                        : popup.at ? qsTr("Adds at the pointer") : qsTr("Adds at the centre")
                }
                Repeater {
                    model: popup.fitting ? [] : popup.chips
                    delegate: Button {
                        id: chipButton
                        required property var modelData
                        objectName: "nodeAddChip_" + modelData.id
                        flat: true
                        checkable: true
                        checked: popup.chip === modelData.id
                        focusPolicy: Qt.NoFocus
                        implicitHeight: 22
                        leftPadding: 8
                        rightPadding: 8
                        topPadding: 0
                        bottomPadding: 0
                        text: modelData.title
                        onClicked: popup.chip = modelData.id
                        background: Rectangle {
                            radius: height / 2
                            color: chipButton.checked ? Theme.select : chipButton.hovered ? Theme.raised : "transparent"
                        }
                    }
                }
                Item { Layout.fillWidth: true }
            }
        }
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: 1
            color: Theme.line
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            ListView {
                id: list
                objectName: "nodeAddList"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.margins: 6
                clip: true
                model: popup.rows
                onModelChanged: currentIndex = popup.nextChoosable(-1, 1)
                boundsBehavior: Flickable.StopAtBounds
                highlightMoveDuration: 0
                keyNavigationEnabled: false
                ScrollBar.vertical: ScrollBar {}
                Accessible.role: Accessible.List
                Accessible.name: qsTr("Nodes")
                delegate: ItemDelegate {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property bool heading: modelData.kind === "heading"
                    objectName: "nodeAddRow_" + index
                    width: ListView.view.width
                    height: heading ? 24 : 30
                    enabled: !heading
                    highlighted: ListView.isCurrentItem
                    leftPadding: heading ? 8 : 18
                    rightPadding: 8
                    Accessible.role: heading ? Accessible.StaticText : Accessible.ListItem
                    Accessible.name: modelData.title
                    Accessible.description: modelData.kind === "node" ? CodeSpans.plain(modelData.entry.summary) : ""
                    background: Rectangle {
                        radius: 4
                        color: row.highlighted ? Theme.select : row.hovered && !row.heading ? Theme.raised : "transparent"
                    }
                    contentItem: RowLayout {
                        spacing: 6
                        Label {
                            Layout.fillWidth: true
                            text: row.heading ? Qt.escapeHtml(row.modelData.title) : popup.marked(row.modelData.title)
                            textFormat: Text.StyledText
                            color: row.heading ? Theme.muted : Theme.text
                            font.pixelSize: row.heading ? 11 : Qt.application.font.pixelSize
                            elide: Text.ElideRight
                        }
                        Label {
                            visible: !row.heading && text !== ""
                            text: row.heading ? "" : popup.trailing(row.modelData)
                            textFormat: Text.PlainText
                            color: Theme.muted
                            font.pixelSize: 11
                        }
                    }
                    onClicked: popup.choose(index, false)
                }
            }
            Rectangle {
                Layout.fillHeight: true
                implicitWidth: 1
                color: Theme.line
            }
            NodeAddPreview {
                objectName: "nodeAddPreview"
                Layout.preferredWidth: 240
                Layout.fillHeight: true
                row: popup.current
                snippetNodes: popup.current?.kind === "snippet" ? popup.controller.snippetNodeCount(popup.current.tier, popup.current.name) : 0
            }
        }
        Label {
            objectName: "nodeAddNone"
            visible: popup.resultCount === 0
            Layout.fillWidth: true
            Layout.margins: 10
            wrapMode: Text.Wrap
            color: Theme.muted
            text: popup.fitting ? qsTr("No node fits this wire.") : qsTr("No node matches.")
        }
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: 1
            color: Theme.line
        }
        Flow {
            objectName: "nodeAddKeys"
            Layout.fillWidth: true
            Layout.margins: 8
            spacing: 10
            Repeater {
                model: [
                    { key: "↑↓", text: qsTr("move") },
                    { key: "Enter", text: qsTr("add") },
                    { key: "Shift+Enter", text: qsTr("add and keep open") },
                    { key: "Esc", text: qsTr("close") }
                ]
                delegate: Row {
                    id: keyRow
                    required property var modelData
                    spacing: 4
                    Keycap { text: keyRow.modelData.key }
                    Label {
                        text: keyRow.modelData.text
                        color: Theme.muted
                        font.pixelSize: 11
                        anchors.verticalCenter: parent.verticalCenter
                    }
                }
            }
        }
    }
}
