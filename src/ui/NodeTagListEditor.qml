pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

ColumnLayout {
    id: tagList
    required property NodeEffectsController controller
    required property var field
    property string node: ""
    property bool editable: true
    property int controlHeight: Theme.controlHeight
    property font labelFont: Qt.application.font
    property font valueFont: Qt.application.font
    property font monoFont: Qt.application.font
    property var openColour: null
    signal goTo(string node)
    signal applied(var nextRows)
    signal committed()

    function toArray(v) {
        if (!v || typeof v === "string" || v.length === undefined)
            return []
        const out = []
        for (let i = 0; i < v.length; ++i)
            out.push(v[i])
        return out
    }

    readonly property var rawValues: toArray(field.value)
    readonly property var rows: toArray(field.rows)
    readonly property var choices: toArray(field.choices)
    readonly property var styles: toArray(field.styles)

    objectName: "nodeTagList"
    spacing: 6

    function copyRows() {
        const out = []
        for (let i = 0; i < rawValues.length; ++i) {
            const r = rawValues[i]
            const v = r.value
            const copied = v && typeof v !== "string" && v.length !== undefined ? toArray(v) : v
            out.push({ tag: r.tag, value: copied, input: r.input === true })
        }
        return out
    }
    function duplicateInput(index) {
        const row = rows[index]
        if (!row)
            return false
        for (let i = 0; i < rows.length; ++i)
            if (i !== index && rows[i].input === true && rows[i].tag === row.tag)
                return true
        return false
    }
    function setTag(index, tag) {
        const next = copyRows()
        if (index < 0 || index >= next.length)
            return
        const meta = controller.tagFieldMeta(tag)
        const clash = next.some((r, i) => i !== index && r.input === true && r.tag === tag)
        next[index] = { tag: tag, value: meta.value ?? 0, input: next[index].input && !clash }
        applied(next)
        committed()
    }
    function setValue(index, value) {
        const next = copyRows()
        if (index < 0 || index >= next.length)
            return
        next[index].value = value
        applied(next)
    }
    function toggleInput(index) {
        const next = copyRows()
        if (index < 0 || index >= next.length)
            return
        const want = !next[index].input
        if (want && next.some((r, i) => i !== index && r.input === true && r.tag === next[index].tag))
            return
        next[index].input = want
        applied(next)
        committed()
    }
    function removeRow(index) {
        const next = copyRows()
        if (index < 0 || index >= next.length)
            return
        next.splice(index, 1)
        applied(next)
        committed()
    }
    function addRow() {
        const next = copyRows()
        const meta = controller.tagFieldMeta("frz")
        next.push({ tag: "frz", value: meta.value ?? 0, input: false })
        applied(next)
        committed()
    }

    Repeater {
        model: tagList.rows.length
        delegate: ColumnLayout {
            id: rowItem
            required property int index
            readonly property var row: tagList.rows[index] ?? ({})
            readonly property string tag: String(row.tag ?? "an")
            readonly property string kind: String(row.kind ?? "Number")
            readonly property bool isInput: row.input === true
            readonly property bool isWired: (row.from ?? "") !== ""
            readonly property bool multiLine: !isWired && (kind === "Point" || kind === "Clip" || kind === "Fade7")

            objectName: "nodeTagRow_" + index
            Layout.fillWidth: true
            spacing: 4

            RowLayout {
                Layout.fillWidth: true
                spacing: 4

                ComboBox {
                    objectName: "nodeTagRowChoice_" + rowItem.index
                    implicitWidth: 74
                    implicitHeight: tagList.controlHeight
                    topPadding: 0
                    bottomPadding: 0
                    font: tagList.monoFont
                    model: tagList.choices
                    currentIndex: tagList.choices.indexOf(rowItem.tag)
                    enabled: tagList.editable
                    Accessible.name: qsTr("Tag %1").arg(rowItem.index + 1)
                    onActivated: i => tagList.setTag(rowItem.index, tagList.choices[i])
                }

                Loader {
                    Layout.fillWidth: true
                    sourceComponent: rowItem.isWired ? rowWiredChip
                                     : rowItem.multiLine ? rowSpacer
                                     : rowItem.kind === "Colour" ? rowColour
                                     : rowItem.kind === "Font" ? rowFont
                                     : rowItem.kind === "Style" ? rowStyle
                                     : rowItem.kind === "Text" ? rowText
                                     : rowScrub
                }

                IconToolButton {
                    objectName: "nodeTagRowInput_" + rowItem.index
                    iconRole: "link"
                    checkable: true
                    checked: rowItem.isInput
                    enabled: tagList.editable && (rowItem.isInput || !tagList.duplicateInput(rowItem.index))
                    text: qsTr("Show as input")
                    Accessible.checkable: true
                    Accessible.checked: checked
                    Rectangle {
                        anchors.fill: parent
                        radius: Theme.radius
                        color: "transparent"
                        border.width: 2
                        border.color: Theme.accent
                        visible: parent.checked
                    }
                    onClicked: tagList.toggleInput(rowItem.index)
                }

                IconToolButton {
                    objectName: "nodeTagRowRemove_" + rowItem.index
                    iconRole: "remove"
                    enabled: tagList.editable
                    text: qsTr("Remove tag %1").arg(rowItem.index + 1)
                    onClicked: tagList.removeRow(rowItem.index)
                }
            }

            Loader {
                visible: rowItem.multiLine
                active: rowItem.multiLine
                Layout.fillWidth: true
                sourceComponent: rowItem.kind === "Point" ? rowPoint
                                 : rowItem.kind === "Clip" ? rowClip
                                 : rowFade7
            }

            Component {
                id: rowSpacer
                Item {
                    implicitHeight: tagList.controlHeight
                }
            }

            Component {
                id: rowWiredChip
                RowLayout {
                    id: wiredRow
                    spacing: 4
                    Rectangle {
                        objectName: "nodeTagRowChip_" + rowItem.index
                        implicitHeight: Theme.smallControlHeight
                        implicitWidth: chipInner.implicitWidth + 12
                        Layout.maximumWidth: wiredRow.width - 2 * tagList.controlHeight - 8
                        radius: Theme.radius
                        color: Theme.raised
                        border.width: 1
                        border.color: Theme.line
                        RowLayout {
                            id: chipInner
                            anchors.fill: parent
                            anchors.leftMargin: 6
                            anchors.rightMargin: 6
                            spacing: 4
                            NodePort {
                                type: String(rowItem.row.portType ?? "Any")
                            }
                            Label {
                                Layout.fillWidth: true
                                text: String(rowItem.row.from ?? "")
                                font: tagList.monoFont
                                elide: Text.ElideRight
                                textFormat: Text.PlainText
                            }
                        }
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                    IconToolButton {
                        iconRole: "go-to-selection"
                        text: qsTr("Go to “%1”").arg(rowItem.row.fromNode ?? "")
                        onClicked: tagList.goTo(String(rowItem.row.fromNode ?? ""))
                    }
                    IconToolButton {
                        iconRole: "node-disconnect"
                        text: qsTr("Disconnect")
                        enabled: tagList.editable
                        onClicked: tagList.controller.disconnectInput(tagList.node, rowItem.tag)
                    }
                }
            }

            Component {
                id: rowScrub
                ScrubField {
                    objectName: "nodeTagRowValue_" + rowItem.index
                    implicitHeight: tagList.controlHeight
                    enabled: tagList.editable
                    value: Number(rowItem.row.value ?? 0)
                    unit: String(rowItem.row.unit ?? "")
                    minimum: rowItem.row.minimum ?? undefined
                    maximum: rowItem.row.maximum ?? undefined
                    step: 1
                    fineStep: rowItem.kind === "Number" ? 0.1 : 1
                    decimals: rowItem.kind === "Integer" || rowItem.kind === "Alpha" ? 0 : 3
                    valueFont: tagList.valueFont
                    Accessible.name: rowItem.tag
                    onEdited: v => tagList.setValue(rowItem.index, v)
                    onTyped: t => {
                        const n = Number(t.trim())
                        if (t.trim() !== "" && !isNaN(n))
                            tagList.setValue(rowItem.index, rowItem.kind === "Integer" || rowItem.kind === "Alpha" ? Math.round(n) : n)
                    }
                    onFinished: tagList.committed()
                }
            }

            Component {
                id: rowColour
                RowLayout {
                    spacing: 4
                    Button {
                        id: swatchBtn
                        implicitWidth: tagList.controlHeight
                        implicitHeight: tagList.controlHeight
                        enabled: tagList.editable && tagList.openColour !== null
                        Accessible.name: qsTr("Choose a colour")
                        background: Rectangle {
                            radius: Theme.radius
                            color: /^#[0-9A-Fa-f]{6}$/.test(String(rowItem.row.value ?? "")) ? String(rowItem.row.value) : "transparent"
                            border.width: 1
                            border.color: Theme.line
                        }
                        contentItem: Item {}
                        onClicked: tagList.openColour(swatchBtn, String(rowItem.row.value ?? "#FFFFFF"), c => {
                            tagList.setValue(rowItem.index, c)
                            tagList.committed()
                        })
                    }
                    TextField {
                        objectName: "nodeTagRowValue_" + rowItem.index
                        Layout.fillWidth: true
                        implicitHeight: tagList.controlHeight
                        topPadding: 0
                        bottomPadding: 0
                        enabled: tagList.editable
                        font: tagList.monoFont
                        text: String(rowItem.row.value ?? "#FFFFFF")
                        Accessible.name: rowItem.tag
                        onEditingFinished: {
                            if (/^#[0-9A-Fa-f]{6}$/.test(text) && text !== String(rowItem.row.value ?? "")) {
                                tagList.setValue(rowItem.index, text)
                                tagList.committed()
                            }
                        }
                    }
                }
            }

            Component {
                id: rowFont
                FontFamilyBox {
                    objectName: "nodeTagRowValue_" + rowItem.index
                    implicitHeight: tagList.controlHeight
                    topPadding: 0
                    bottomPadding: 0
                    enabled: tagList.editable
                    font: tagList.valueFont
                    families: Qt.fontFamilies()
                    text: String(rowItem.row.value ?? "")
                    Accessible.name: rowItem.tag
                    onPicked: family => {
                        tagList.setValue(rowItem.index, family)
                        tagList.committed()
                    }
                    onEditingFinished: {
                        if (text !== String(rowItem.row.value ?? "")) {
                            tagList.setValue(rowItem.index, text)
                            tagList.committed()
                        }
                    }
                }
            }

            Component {
                id: rowStyle
                ComboBox {
                    objectName: "nodeTagRowValue_" + rowItem.index
                    implicitHeight: tagList.controlHeight
                    topPadding: 0
                    bottomPadding: 0
                    editable: true
                    enabled: tagList.editable
                    font: tagList.valueFont
                    model: tagList.styles
                    editText: String(rowItem.row.value ?? "")
                    Accessible.name: rowItem.tag
                    onActivated: i => {
                        tagList.setValue(rowItem.index, tagList.styles[i])
                        tagList.committed()
                    }
                    onAccepted: {
                        tagList.setValue(rowItem.index, editText)
                        tagList.committed()
                    }
                }
            }

            Component {
                id: rowText
                TextField {
                    objectName: "nodeTagRowValue_" + rowItem.index
                    implicitHeight: tagList.controlHeight
                    topPadding: 0
                    bottomPadding: 0
                    enabled: tagList.editable
                    font: tagList.monoFont
                    text: String(rowItem.row.value ?? "")
                    Accessible.name: rowItem.tag
                    onTextEdited: tagList.setValue(rowItem.index, text)
                    onEditingFinished: tagList.committed()
                }
            }

            Component {
                id: rowPoint
                RowLayout {
                    id: ptRow
                    readonly property var pt: {
                        const a = tagList.toArray(rowItem.row.value)
                        return a.length === 2 ? a : [0, 0]
                    }
                    spacing: 4
                    Repeater {
                        model: 2
                        delegate: ScrubField {
                            required property int index
                            objectName: "nodeTagRowValue_" + rowItem.index + (index === 0 ? "X" : "Y")
                            Layout.fillWidth: true
                            implicitHeight: tagList.controlHeight
                            enabled: tagList.editable
                            value: Number(ptRow.pt[index] ?? 0)
                            unit: index === 0 ? qsTr("x") : qsTr("y")
                            decimals: 3
                            valueFont: tagList.valueFont
                            Accessible.name: index === 0 ? qsTr("X position") : qsTr("Y position")
                            onEdited: v => {
                                const next = ptRow.pt.slice()
                                next[index] = v
                                tagList.setValue(rowItem.index, next)
                            }
                            onTyped: t => {
                                const n = Number(t.trim())
                                if (t.trim() !== "" && !isNaN(n)) {
                                    const next = ptRow.pt.slice()
                                    next[index] = n
                                    tagList.setValue(rowItem.index, next)
                                }
                            }
                            onFinished: tagList.committed()
                        }
                    }
                }
            }

            Component {
                id: rowClip
                ColumnLayout {
                    id: clipCol
                    readonly property bool isDrawing: typeof rowItem.row.value === "string"
                    readonly property var rect: {
                        const a = tagList.toArray(rowItem.row.value)
                        return a.length === 4 ? a : [0, 0, 0, 0]
                    }
                    spacing: 4
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        Repeater {
                            model: 2
                            delegate: ScrubField {
                                required property int index
                                Layout.fillWidth: true
                                implicitHeight: tagList.controlHeight
                                enabled: tagList.editable
                                value: Number(clipCol.rect[index] ?? 0)
                                unit: index === 0 ? "x1" : "y1"
                                decimals: 3
                                valueFont: tagList.valueFont
                                Accessible.name: index === 0 ? qsTr("Left") : qsTr("Top")
                                onEdited: v => {
                                    const next = clipCol.rect.slice()
                                    next[index] = v
                                    tagList.setValue(rowItem.index, next)
                                }
                                onFinished: tagList.committed()
                            }
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        Repeater {
                            model: 2
                            delegate: ScrubField {
                                required property int index
                                Layout.fillWidth: true
                                implicitHeight: tagList.controlHeight
                                enabled: tagList.editable
                                value: Number(clipCol.rect[index + 2] ?? 0)
                                unit: index === 0 ? "x2" : "y2"
                                decimals: 3
                                valueFont: tagList.valueFont
                                Accessible.name: index === 0 ? qsTr("Right") : qsTr("Bottom")
                                onEdited: v => {
                                    const next = clipCol.rect.slice()
                                    next[index + 2] = v
                                    tagList.setValue(rowItem.index, next)
                                }
                                onFinished: tagList.committed()
                            }
                        }
                    }
                    TextField {
                        objectName: "nodeTagRowDrawing_" + rowItem.index
                        Layout.fillWidth: true
                        implicitHeight: tagList.controlHeight
                        topPadding: 0
                        bottomPadding: 0
                        enabled: tagList.editable
                        font: tagList.monoFont
                        text: clipCol.isDrawing ? String(rowItem.row.value) : ""
                        placeholderText: qsTr("Drawing commands")
                        Accessible.name: qsTr("Drawing commands")
                        onTextEdited: tagList.setValue(rowItem.index, text.length > 0 ? text : clipCol.rect.slice())
                        onEditingFinished: tagList.committed()
                    }
                }
            }

            Component {
                id: rowFade7
                ColumnLayout {
                    id: fadeCol
                    readonly property var vals: {
                        const a = tagList.toArray(rowItem.row.value)
                        return a.length === 7 ? a : [255, 0, 255, 0, 300, 700, 1000]
                    }
                    spacing: 4
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        Repeater {
                            model: 3
                            delegate: ScrubField {
                                required property int index
                                Layout.fillWidth: true
                                implicitHeight: tagList.controlHeight
                                enabled: tagList.editable
                                value: Number(fadeCol.vals[index] ?? 0)
                                minimum: 0
                                maximum: 255
                                decimals: 0
                                unit: "a" + (index + 1)
                                valueFont: tagList.valueFont
                                Accessible.name: qsTr("Alpha %1").arg(index + 1)
                                onEdited: v => {
                                    const next = fadeCol.vals.slice()
                                    next[index] = Math.round(v)
                                    tagList.setValue(rowItem.index, next)
                                }
                                onFinished: tagList.committed()
                            }
                        }
                    }
                    Repeater {
                        model: 2
                        delegate: RowLayout {
                            id: timeRow
                            required property int index
                            Layout.fillWidth: true
                            spacing: 4
                            Repeater {
                                model: 2
                                delegate: ScrubField {
                                    required property int index
                                    readonly property int slot: timeRow.index * 2 + index
                                    Layout.fillWidth: true
                                    implicitHeight: tagList.controlHeight
                                    enabled: tagList.editable
                                    value: Number(fadeCol.vals[slot + 3] ?? 0)
                                    step: 10
                                    decimals: 0
                                    unit: "t" + (slot + 1)
                                    valueFont: tagList.valueFont
                                    Accessible.name: qsTr("Time %1").arg(slot + 1)
                                    onEdited: v => {
                                        const next = fadeCol.vals.slice()
                                        next[slot + 3] = Math.round(v)
                                        tagList.setValue(rowItem.index, next)
                                    }
                                    onFinished: tagList.committed()
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    IconTextButton {
        objectName: "nodeTagListAdd"
        iconRole: "add"
        text: qsTr("Add a tag")
        flat: true
        enabled: tagList.editable
        onClicked: tagList.addRow()
    }
}
