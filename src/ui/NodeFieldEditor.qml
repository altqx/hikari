pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

ColumnLayout {
    id: editor
    required property NodeEffectsController controller
    required property var field
    property string node: ""
    property bool editable: true
    property bool onCard: false
    readonly property int controlHeight: onCard ? Theme.smallControlHeight : Theme.controlHeight
    property real labelWidth: 80
    property real trailWidth: 0
    readonly property bool showsNewSeed: editor.random && editor.name === "seed" && !editor.wired
    readonly property real naturalTrailWidth: Math.max(rangeLabel.shows ? rangeLabel.implicitWidth : 0,
                                                       showsNewSeed ? newSeed.implicitWidth : 0)
    property font labelFont: Qt.application.font
    property font valueFont: Qt.application.font
    property font monoFont: Qt.application.font
    property bool random: false
    property int graphSeed: 0
    property var openColour: null
    property string refusal: ""
    signal goTo(string node)

    readonly property string name: field.name ?? ""
    readonly property string title: label(field.label ?? name)
    readonly property string kind: field.kind ?? ""
    readonly property bool port: kind === "Port"
    readonly property bool wired: (field.from ?? "") !== ""
    readonly property bool mixed: field.mixed === true
    readonly property bool code: field.code === true
    readonly property string shownRefusal: editor.refusal !== "" ? editor.refusal : String(editor.field.problem ?? "")
    property bool lua: false
    property string listType: ""
    readonly property bool scrubbed: kind === "Number" || kind === "Integer" || kind === "Time" || kind === "Alpha"
    readonly property bool slid: kind === "Alpha" || (field.minimum === 0 && field.maximum === 1)
    readonly property bool segmented: kind === "Choice" && (field.choices ?? []).length <= 4 && !wired && !port
    readonly property real choiceRoom: onCard ? fieldRow.width
                                              : fieldRow.width - labelColumn.Layout.minimumWidth - resetSlot.implicitWidth - 2 * fieldRow.spacing
    readonly property bool segmentsFit: segmentProbe.implicitWidth <= choiceRoom
    readonly property bool segmentsFitBesideTrail: segmentProbe.implicitWidth <= choiceRoom - trailWidth - fieldRow.spacing
    readonly property string mixedText: qsTr("Mixed")
    //: Read out by screen readers for a Node panel field whose value isn't the node's default
    readonly property string changedText: editor.field.changed === true ? qsTr("Changed from the default") : ""
    readonly property string spokenState: [changedText, shownRefusal].filter(t => t !== "").join(", ")

    objectName: "nodeField_" + name
    spacing: 4
    onNameChanged: refusal = ""

    function label(text) {
        return text.charAt(0).toUpperCase() + text.slice(1).replace(/_/g, " ")
    }
    function choiceText(index, value) {
        const titles = editor.field.choiceTitles
        const t = Array.isArray(titles) && index < titles.length ? String(titles[index] ?? "") : ""
        return t !== "" ? t : editor.label(value)
    }
    function apply(value) {
        editor.refusal = editor.onCard ? editor.controller.nodeFieldRefusal(editor.node, editor.name, value)
                                       : editor.controller.fieldRefusal(editor.name, value)
        if (editor.refusal === "") {
            if (editor.onCard)
                editor.controller.setField(editor.node, editor.name, value)
            else
                editor.controller.setSelectedField(editor.name, value)
        }
        return editor.refusal === ""
    }
    function reset() {
        editor.refusal = ""
        if (editor.onCard)
            editor.controller.resetField(editor.node, editor.name)
        else
            editor.controller.resetSelectedField(editor.name)
    }
    function applyTyped(text) {
        if (text.trim() === "") {
            editor.reset()
        } else {
            editor.apply(text)
        }
    }
    function commit() {
        editor.controller.commit()
    }

    component ValueField: TextField {
        implicitHeight: editor.controlHeight
        topPadding: 0
        bottomPadding: 0
        enabled: editor.editable
        font: editor.valueFont
        placeholderText: editor.mixed ? editor.mixedText : ""
    }

    SegmentedButtons {
        id: segmentProbe
        visible: false
        choices: editor.segmented ? editor.field.choices.map((c, i) => ({ text: editor.choiceText(i, c) })) : []
    }

    RowLayout {
        id: fieldRow
        Layout.fillWidth: true
        spacing: 8

        RowLayout {
            id: labelColumn
            visible: !editor.onCard && editor.kind !== "TagList"
            Layout.minimumWidth: editor.labelWidth
            Layout.preferredWidth: editor.labelWidth
            Layout.maximumWidth: editor.labelWidth
            Layout.alignment: editor.code || editor.kind === "List" || editor.kind === "Fade7" ? Qt.AlignTop : Qt.AlignVCenter
            Layout.topMargin: editor.code || editor.kind === "List" || editor.kind === "Fade7" ? 4 : 0
            spacing: 4
            Rectangle {
                objectName: editor.objectName + "Changed"
                implicitWidth: 6
                implicitHeight: 6
                radius: 3
                color: Theme.accent
                opacity: editor.field.changed === true ? 1 : 0
                Accessible.ignored: true
            }
            Item {
                Layout.fillWidth: true
                implicitWidth: titleText.implicitWidth + portRoom
                implicitHeight: titleText.implicitHeight
                readonly property real portRoom: portText.visible ? 8 + portText.implicitWidth : 0
                Label {
                    id: titleText
                    objectName: editor.objectName + "Label"
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.min(implicitWidth, parent.width - parent.portRoom)
                    text: editor.title
                    font: editor.labelFont
                    color: Theme.muted
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    ToolTip.visible: labelHover.hovered && (editor.field.summary ?? "") !== ""
                    // Qt's ToolTip guesses rich text from the first tag, so a summary without code goes in as plain text
                    ToolTip.text: (editor.field.summary ?? "").includes("`") ? CodeSpans.richText(editor.field.summary, Theme.raised) : editor.field.summary ?? ""
                    HoverHandler {
                        id: labelHover
                    }
                }
                Label {
                    id: portText
                    objectName: editor.objectName + "Port"
                    visible: editor.field.label !== undefined
                    anchors.verticalCenter: parent.verticalCenter
                    x: titleText.width + 8
                    text: editor.name
                    font: editor.monoFont
                    color: Theme.muted
                    textFormat: Text.PlainText
                    Accessible.ignored: true
                }
            }
        }

        Loader {
            Layout.fillWidth: true
            sourceComponent: editor.wired || editor.port ? wiredChip
                             : editor.code ? codeEditor
                             : editor.kind === "TagList" ? tagListEditor
                             : editor.kind === "List" ? listEditor
                             : editor.kind === "Fade7" ? fade7Editor
                             : editor.slid ? sliderEditor
                             : editor.scrubbed ? scrubEditor
                             : editor.kind === "Bool" ? boolEditor
                             : editor.segmented && editor.segmentsFit ? segmentEditor
                             : editor.kind === "Choice" ? choiceEditor
                             : editor.kind === "Colour" ? colourEditor
                             : editor.kind === "Point" ? pointEditor
                             : editor.kind === "Font" ? fontEditor
                             : editor.kind === "Style" ? styleEditor
                             : textEditor
        }

        Item {
            visible: !editor.port && !editor.onCard && editor.kind !== "TagList" && editor.trailWidth > 0 && !(editor.segmented && editor.segmentsFit && !editor.segmentsFitBesideTrail)
            implicitWidth: editor.trailWidth
            implicitHeight: editor.controlHeight
            IconToolButton {
                id: newSeed
                objectName: "nodeNewSeed"
                anchors.verticalCenter: parent.verticalCenter
                visible: editor.showsNewSeed
                iconRole: "refresh"
                text: qsTr("New seed")
                enabled: editor.editable
                onClicked: editor.apply(Math.floor(Math.random() * 1000000))
            }
            Label {
                id: rangeLabel
                readonly property bool shows: editor.scrubbed && !editor.wired && !editor.slid && text !== ""
                objectName: editor.objectName + "Range"
                anchors.verticalCenter: parent.verticalCenter
                visible: shows && editor.refusal === ""
                text: editor.field.suffix ?? editor.field.range ?? ""
                font: editor.labelFont
                color: Theme.muted
            }
        }

        Item {
            id: resetSlot
            visible: !editor.port && !editor.onCard && editor.kind !== "TagList"
            implicitWidth: editor.controlHeight
            implicitHeight: editor.controlHeight
            IconToolButton {
                objectName: editor.objectName + "Reset"
                anchors.fill: parent
                visible: editor.field.changed === true && !editor.wired
                iconRole: "undo"
                text: qsTr("Reset to the default")
                enabled: editor.editable
                onClicked: editor.reset()
            }
        }
    }

    Label {
        objectName: editor.objectName + "Note"
        visible: (editor.field.note ?? "") !== "" && !editor.onCard
        Layout.fillWidth: true
        Layout.leftMargin: editor.labelWidth + 8
        text: editor.field.note ?? ""
        font: editor.labelFont
        color: Theme.muted
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
    }
    Label {
        objectName: editor.objectName + "Refusal"
        visible: editor.shownRefusal !== "" && !editor.onCard
        Layout.fillWidth: true
        Layout.leftMargin: editor.labelWidth + 8
        text: editor.shownRefusal
        font: editor.labelFont
        color: Theme.danger
        wrapMode: Text.Wrap
    }
    Label {
        objectName: editor.objectName + "Trust"
        visible: editor.code && !editor.controller.trusted && !editor.onCard
        Layout.fillWidth: true
        Layout.leftMargin: editor.labelWidth + 8
        text: qsTr("Nothing runs until you trust the file’s Lua: choose Preview in the notice above.")
        font: editor.labelFont
        color: Theme.muted
        wrapMode: Text.Wrap
    }
    Label {
        visible: editor.random && editor.name === "seed" && !editor.onCard
        Layout.fillWidth: true
        Layout.leftMargin: editor.labelWidth + 8
        font: editor.labelFont
        color: Theme.muted
        //: Under a Random node's seed: its numbers also depend on the graph's seed
        text: qsTr("+ graph seed %1").arg(editor.graphSeed)
    }

    Component {
        id: wiredChip
        RowLayout {
            spacing: 4
            Rectangle {
                objectName: editor.objectName + "Chip"
                visible: editor.wired
                implicitHeight: Theme.smallControlHeight
                implicitWidth: chipRow.implicitWidth + 16
                Layout.maximumWidth: parent.width - 2 * editor.controlHeight - 8
                radius: Theme.radius
                color: Theme.raised
                border.width: 1
                border.color: Theme.line
                RowLayout {
                    id: chipRow
                    anchors.fill: parent
                    anchors.leftMargin: 8
                    anchors.rightMargin: 8
                    spacing: 4
                    NodePort {
                        visible: (editor.field.type ?? "") !== ""
                        type: editor.field.type ?? "Any"
                    }
                    Label {
                        Layout.fillWidth: true
                        text: editor.field.from ?? ""
                        font: editor.monoFont
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }
                }
            }
            Label {
                visible: !editor.wired
                text: qsTr("Not wired")
                font: editor.labelFont
                color: Theme.muted
            }
            Item {
                Layout.fillWidth: true
            }
            IconToolButton {
                objectName: "nodeGoTo_" + editor.name
                visible: editor.wired
                iconRole: "go-to-selection"
                //: Selects and centres the node a wired input comes from
                text: qsTr("Go to “%1”").arg(editor.field.fromNode ?? "")
                onClicked: editor.goTo(editor.field.fromNode)
            }
            IconToolButton {
                objectName: "nodeDisconnect_" + editor.name
                visible: editor.wired
                iconRole: "node-disconnect"
                text: qsTr("Disconnect")
                enabled: editor.editable
                onClicked: editor.controller.disconnectInput(editor.node, editor.name)
            }
        }
    }

    Component {
        id: scrubEditor
        ScrubField {
            implicitHeight: editor.controlHeight
            objectName: "nodeFieldValue_" + editor.name
            enabled: editor.editable
            value: Number(editor.field.value ?? 0)
            placeholder: editor.mixed ? editor.mixedText
                         : editor.field.value === undefined || editor.field.value === null ? qsTr("Default") : ""
            unit: editor.field.unit ?? ""
            minimum: editor.field.minimum ?? undefined
            maximum: editor.field.maximum ?? undefined
            step: editor.kind === "Time" ? 10 : 1
            fineStep: editor.kind === "Number" ? 0.1 : 1
            decimals: editor.kind === "Integer" || editor.kind === "Alpha" ? 0 : 3
            refused: editor.refusal !== ""
            refusedEdgeWidth: editor.onCard ? 2 : 1
            onCancelled: editor.refusal = ""
            valueFont: editor.valueFont
            Accessible.name: editor.title
            stateText: editor.spokenState
            onEdited: value => editor.apply(value)
            onTyped: text => editor.applyTyped(text)
            onFinished: editor.commit()
        }
    }
    Component {
        id: sliderEditor
        RowLayout {
            spacing: 8
            Slider {
                objectName: "nodeFieldSlider_" + editor.name
                Layout.fillWidth: true
                implicitHeight: editor.controlHeight
                from: editor.field.minimum ?? 0
                to: editor.field.maximum ?? 1
                stepSize: editor.kind === "Alpha" ? 1 : 0.01
                value: Number(editor.field.value ?? 0)
                enabled: editor.editable
                Accessible.name: editor.title
                Accessible.description: editor.spokenState
                onMoved: editor.apply(Number(value.toFixed(editor.kind === "Alpha" ? 0 : 2)))
                onPressedChanged: if (!pressed) editor.commit()
            }
            ScrubField {
                implicitHeight: editor.controlHeight
                objectName: "nodeFieldValue_" + editor.name
                implicitWidth: 72
                enabled: editor.editable
                value: Number(editor.field.value ?? 0)
                placeholder: editor.mixed ? editor.mixedText : ""
                minimum: editor.field.minimum ?? undefined
                maximum: editor.field.maximum ?? undefined
                step: editor.kind === "Alpha" ? 1 : 0.01
                fineStep: editor.kind === "Alpha" ? 1 : 0.001
                decimals: editor.kind === "Alpha" ? 0 : 3
                refused: editor.refusal !== ""
                refusedEdgeWidth: editor.onCard ? 2 : 1
                onCancelled: editor.refusal = ""
                valueFont: editor.valueFont
                Accessible.name: editor.title
                stateText: editor.spokenState
                onEdited: value => editor.apply(value)
                onTyped: text => editor.applyTyped(text)
                onFinished: editor.commit()
            }
        }
    }
    Component {
        id: boolEditor
        CheckBox {
            objectName: "nodeFieldBool_" + editor.name
            font: editor.labelFont
            checkState: editor.mixed ? Qt.PartiallyChecked : editor.field.value === true ? Qt.Checked : Qt.Unchecked
            enabled: editor.editable
            Accessible.name: editor.title
            Accessible.description: editor.spokenState
            onToggled: editor.apply(checkState !== Qt.Unchecked)
        }
    }
    Component {
        id: segmentEditor
        SegmentedButtons {
            Binding on implicitHeight {
                when: editor.onCard
                value: editor.controlHeight
            }
            objectName: "nodeFieldChoice_" + editor.name
            enabled: editor.editable
            choices: (editor.field.choices ?? []).map((c, i) => ({ text: editor.choiceText(i, c), name: "nodeFieldChoice_" + editor.name + "_" + c }))
            currentIndex: editor.mixed ? -1 : (editor.field.choices ?? []).indexOf(String(editor.field.value))
            Accessible.name: editor.title
            Accessible.description: editor.spokenState
            onActivated: index => editor.apply(editor.field.choices[index])
        }
    }
    Component {
        id: choiceEditor
        ComboBox {
            objectName: "nodeFieldChoice_" + editor.name
            implicitHeight: editor.controlHeight
            topPadding: 0
            bottomPadding: 0
            font: editor.field.mono === true ? editor.monoFont : editor.labelFont
            model: editor.field.choiceTitles ?? editor.field.choices
            currentIndex: editor.mixed ? -1 : (editor.field.choices ?? []).indexOf(String(editor.field.value))
            displayText: editor.mixed ? editor.mixedText : currentText
            enabled: editor.editable
            Accessible.name: editor.title
            Accessible.description: editor.spokenState
            onActivated: index => editor.apply(editor.field.choices[index])
        }
    }
    Component {
        id: colourEditor
        RowLayout {
            spacing: 4
            ColourButton {
                value: editor.mixed ? "" : String(editor.field.value ?? "")
                onPicked: colour => editor.apply(colour)
            }
            ValueField {
                objectName: "nodeFieldColour_" + editor.name
                Layout.fillWidth: true
                font: editor.monoFont
                text: editor.mixed ? "" : String(editor.field.value ?? "")
                Accessible.name: editor.title
                Accessible.description: editor.spokenState
                onEditingFinished: {
                    if (text !== String(editor.field.value ?? "") && editor.apply(text))
                        editor.commit()
                }
            }
        }
    }
    component ColourButton: Button {
        id: swatch
        required property string value
        signal picked(string colour)
        implicitWidth: editor.controlHeight
        implicitHeight: editor.controlHeight
        enabled: editor.editable && editor.openColour !== null
        Accessible.name: qsTr("Choose a colour")
        background: Rectangle {
            radius: Theme.radius
            color: /^#[0-9A-Fa-f]{6}$/.test(swatch.value) ? swatch.value : "transparent"
            border.width: 1
            border.color: Theme.line
        }
        contentItem: Item {}
        onClicked: editor.openColour(swatch, swatch.value, colour => swatch.picked(colour))
    }
    Component {
        id: pointEditor
        RowLayout {
            id: point
            readonly property var value: Array.isArray(editor.field.value) ? editor.field.value : [0, 0]
            spacing: 4
            Repeater {
                model: 2
                delegate: ScrubField {
                    implicitHeight: editor.controlHeight
                    required property int index
                    objectName: "nodeFieldValue_" + editor.name + (index === 0 ? "X" : "Y")
                    Layout.fillWidth: true
                    enabled: editor.editable
                    value: Number(point.value[index] ?? 0)
                    placeholder: editor.mixed ? editor.mixedText : ""
                    //: The axis after a point's coordinate in the Node panel
                    unit: index === 0 ? qsTr("x") : qsTr("y")
                    decimals: 3
                    refused: editor.refusal !== ""
                    refusedEdgeWidth: editor.onCard ? 2 : 1
                    onCancelled: editor.refusal = ""
                    valueFont: editor.valueFont
                    Accessible.name: index === 0 ? qsTr("X position") : qsTr("Y position")
                    stateText: editor.spokenState
                    function withAxis(v) {
                        const next = point.value.slice()
                        next[index] = v
                        return next
                    }
                    onEdited: value => editor.apply(withAxis(value))
                    onTyped: text => editor.apply(withAxis(text.trim() !== "" && !isNaN(Number(text)) ? Number(text) : text))
                    onFinished: editor.commit()
                }
            }
            IconToolButton {
                objectName: "nodePick_" + editor.name
                visible: !editor.onCard
                iconRole: "tool-crosshair"
                text: qsTr("Pick on the video")
                checkable: true
                checked: editor.controller.pickingPoint === editor.name
                enabled: editor.editable
                onClicked: checked ? editor.controller.pickPoint(editor.name) : editor.controller.cancelPick()
            }
        }
    }
    Component {
        id: textEditor
        RowLayout {
            spacing: 4
            ValueField {
                objectName: "nodeFieldText_" + editor.name
                Layout.fillWidth: true
                font: editor.field.mono === true ? editor.monoFont : editor.valueFont
                text: editor.mixed || editor.field.value === undefined || editor.field.value === null ? "" : String(editor.field.value)
                placeholderText: editor.mixed ? editor.mixedText : String(editor.field.placeholder ?? "")
                Accessible.name: editor.title
                Accessible.description: editor.spokenState
                onTextEdited: editor.apply(text)
                onEditingFinished: editor.commit()
            }
        }
    }
    Component {
        id: fontEditor
        FontFamilyBox {
            objectName: "nodeFieldFont_" + editor.name
            implicitHeight: editor.controlHeight
            topPadding: 0
            bottomPadding: 0
            enabled: editor.editable
            font: editor.valueFont
            families: Qt.fontFamilies()
            text: editor.mixed ? "" : String(editor.field.value ?? "")
            placeholderText: editor.mixed ? editor.mixedText : ""
            Accessible.name: editor.title
            Accessible.description: editor.spokenState
            onPicked: family => {
                if (editor.apply(family))
                    editor.commit()
            }
            onEditingFinished: {
                if (text !== String(editor.field.value ?? "") && editor.apply(text))
                    editor.commit()
            }
        }
    }
    Component {
        id: styleEditor
        ComboBox {
            objectName: "nodeFieldStyle_" + editor.name
            implicitHeight: editor.controlHeight
            topPadding: 0
            bottomPadding: 0
            editable: true
            enabled: editor.editable
            font: editor.valueFont
            model: editor.field.choices ?? []
            editText: editor.mixed ? "" : String(editor.field.value ?? "")
            Accessible.name: editor.title
            Accessible.description: editor.spokenState
            onActivated: index => {
                if (editor.apply(editor.field.choices[index]))
                    editor.commit()
            }
            onAccepted: {
                if (editor.apply(editText))
                    editor.commit()
            }
        }
    }
    Component {
        id: fade7Editor
        ColumnLayout {
            id: fade7
            readonly property var vals: {
                const v = editor.field.value
                if (v && typeof v !== "string" && v.length === 7)
                    return [v[0], v[1], v[2], v[3], v[4], v[5], v[6]]
                return [255, 0, 255, 0, 300, 700, 1000]
            }
            spacing: 4
            RowLayout {
                Layout.fillWidth: true
                spacing: 4
                Repeater {
                    model: 3
                    delegate: ScrubField {
                        required property int index
                        objectName: "nodeFieldFade_a" + (index + 1)
                        Layout.fillWidth: true
                        implicitHeight: editor.controlHeight
                        enabled: editor.editable
                        value: Number(fade7.vals[index] ?? 0)
                        placeholder: editor.mixed ? editor.mixedText : ""
                        minimum: 0
                        maximum: 255
                        decimals: 0
                        unit: "a" + (index + 1)
                        valueFont: editor.valueFont
                        Accessible.name: qsTr("Alpha %1").arg(index + 1)
                        stateText: editor.spokenState
                        onEdited: v => {
                            const next = fade7.vals.slice()
                            next[index] = Math.round(v)
                            editor.apply(next)
                        }
                        onFinished: editor.commit()
                    }
                }
            }
            Repeater {
                model: 2
                delegate: RowLayout {
                    id: fadeTimeRow
                    required property int index
                    Layout.fillWidth: true
                    spacing: 4
                    Repeater {
                        model: 2
                        delegate: ScrubField {
                            required property int index
                            readonly property int slot: fadeTimeRow.index * 2 + index
                            objectName: "nodeFieldFade_t" + (slot + 1)
                            Layout.fillWidth: true
                            implicitHeight: editor.controlHeight
                            enabled: editor.editable
                            value: Number(fade7.vals[slot + 3] ?? 0)
                            placeholder: editor.mixed ? editor.mixedText : ""
                            step: 10
                            decimals: 0
                            unit: "t" + (slot + 1)
                            valueFont: editor.valueFont
                            Accessible.name: qsTr("Time %1").arg(slot + 1)
                            stateText: editor.spokenState
                            onEdited: v => {
                                const next = fade7.vals.slice()
                                next[slot + 3] = Math.round(v)
                                editor.apply(next)
                            }
                            onFinished: editor.commit()
                        }
                    }
                }
            }
        }
    }
    Component {
        id: tagListEditor
        NodeTagListEditor {
            controller: editor.controller
            field: editor.field
            node: editor.node
            editable: editor.editable
            controlHeight: editor.controlHeight
            labelFont: editor.labelFont
            valueFont: editor.valueFont
            monoFont: editor.monoFont
            openColour: editor.openColour
            onGoTo: target => editor.goTo(target)
            onApplied: next => editor.apply(next)
            onCommitted: editor.commit()
        }
    }
    Component {
        id: codeEditor
        TextArea {
            id: codeArea
            objectName: "nodeLuaCode"
            readonly property bool compact: editor.name === "path_expression"
            readonly property real minHeight: compact ? Math.ceil(codeMetrics.lineSpacing * 3 + topPadding + bottomPadding) : 120
            implicitHeight: compact
                            ? Math.max(minHeight, Math.min(120, Math.ceil(contentHeight + topPadding + bottomPadding)))
                            : Math.max(120, Math.ceil(contentHeight + topPadding + bottomPadding))
            topPadding: 6
            bottomPadding: 6
            font: editor.monoFont
            wrapMode: TextEdit.NoWrap
            enabled: editor.editable
            text: String(editor.field.value ?? "")
            placeholderText: String(editor.field.placeholder ?? "")
            Accessible.name: editor.name === "code" ? qsTr("Lua code") : editor.title
            Accessible.description: editor.spokenState
            onTextChanged: if (activeFocus && text !== String(editor.field.value ?? "")) editor.apply(text)
            onActiveFocusChanged: if (!activeFocus) editor.commit()
            FontMetrics {
                id: codeMetrics
                font: editor.monoFont
            }
        }
    }
    Component {
        id: listEditor
        ColumnLayout {
            id: list
            readonly property var values: Array.isArray(editor.field.value) ? editor.field.value : []
            readonly property string type: editor.listType
            spacing: 4
            function replace(index, value) {
                const next = list.values.slice()
                next[index] = value
                editor.apply(next)
            }
            Repeater {
                model: list.values.length
                delegate: RowLayout {
                    id: item
                    required property int index
                    readonly property var value: list.values[index]
                    Layout.fillWidth: true
                    spacing: 4
                    ColourButton {
                        visible: list.type === "colour"
                        value: String(item.value)
                        onPicked: colour => list.replace(item.index, colour)
                    }
                    ValueField {
                        objectName: "nodeListValue_" + editor.name + "_" + item.index
                        Layout.fillWidth: true
                        font: editor.monoFont
                        text: String(item.value)
                        Accessible.name: qsTr("Value %1").arg(item.index + 1)
                        onTextEdited: list.replace(item.index, list.type === "number" && text.trim() !== "" && !isNaN(Number(text)) ? Number(text) : text)
                        onEditingFinished: editor.commit()
                    }
                    IconToolButton {
                        iconRole: "remove"
                        text: qsTr("Remove value %1").arg(item.index + 1)
                        enabled: editor.editable
                        onClicked: {
                            const next = list.values.slice()
                            next.splice(item.index, 1)
                            editor.apply(next)
                        }
                    }
                }
            }
            IconTextButton {
                objectName: "nodeListAdd_" + editor.name
                iconRole: "add"
                text: qsTr("Add value")
                flat: true
                enabled: editor.editable
                onClicked: {
                    const next = list.values.slice()
                    next.push(list.type === "colour" ? "#FFFFFF" : list.type === "number" ? 0 : "")
                    editor.apply(next)
                }
            }
        }
    }
}
