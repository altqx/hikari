pragma Translator: "HikariSub.VisualTools"
import QtQuick
import QtQuick.Layouts
import Hikari.Ui

RowLayout {
    id: readout
    objectName: "visualPointerReadout"
    required property VisualToolsController tools
    readonly property bool pointer: tools.activeFamily === 0
    visible: pointer
    spacing: 3

    function valueNamed(name) {
        for (const v of tools.values)
            if (v.name === name)
                return v
        return { name: name, label: "", text: "", editable: false, group: "", unit: "", step: 1 }
    }

    Repeater {
        model: readout.pointer ? ["x", "y"] : []
        delegate: VisualValueField {
            required property string modelData
            Layout.alignment: Qt.AlignVCenter
            tools: readout.tools
            named: readout.pointer
            name: modelData
            value: readout.valueNamed(modelData)
            accessibleName: [readout.tools.families[0]?.name ?? "", value.label].filter(s => s.length > 0).join(" ")
        }
    }
}
