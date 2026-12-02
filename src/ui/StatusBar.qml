pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.StatusBar"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Rectangle {
    id: bar
    objectName: "statusBar"
    required property var shell
    required property var fieldsController
    property string selectionText
    property string saveText
    property string reviewText
    property var pluginRuntime: null
    readonly property var workingPlugins: pluginRuntime ? pluginRuntime.working.filter(w => w.background) : []
    onWorkingPluginsChanged: if (workingPlugins.length === 0) workingPopover.revert()
    signal reviewClicked()
    // PluginRuntime.statusItems rows shown in this window.
    property var pluginItems: []
    // PluginRuntime.statusItemTitles rows, for the menu that hides them.
    property var pluginTitles: []
    property var hiddenItems: []
    signal pluginItemClicked(var item)
    signal pluginItemHidden(string key, bool hidden)
    readonly property color warningColour: Theme.warning
    default property alias trailing: trailingItems.data

    // Qt.application.font is read once; a Label's font follows the program font live.
    readonly property font statusFont: TypeRoles.sized(fontSource.font, 11, Font.Normal)
    readonly property font valueFont: TypeRoles.sized(fontSource.font, 11, Font.Medium)
    readonly property font tabularFont: {
        const f = TypeRoles.sized(fontSource.font, 11, Font.Medium)
        f.features = { "tnum": 1 }
        return f
    }
    readonly property var fields: fieldsController.fields

    implicitHeight: Math.max(Theme.statusBarHeight, row.implicitHeight)
    color: Theme.background
    Accessible.role: Accessible.StatusBar
    Accessible.name: qsTr("Status bar")

    Label {
        id: fontSource
        visible: false
    }

    Rectangle {
        anchors { left: parent.left; right: parent.right; top: parent.top }
        height: 1
        color: Theme.line
    }

    component Field: Label {
        id: field
        property string tip
        property bool fills: false
        visible: fills || text.length > 0
        font: bar.statusFont
        color: Theme.muted
        elide: Text.ElideRight
        maximumLineCount: 1
        verticalAlignment: Text.AlignVCenter
        Layout.fillHeight: true
        Layout.fillWidth: fills
        Layout.preferredWidth: fills ? 0 : implicitWidth
        Layout.minimumWidth: fills ? 0 : implicitWidth
        Accessible.role: Accessible.StaticText
        Accessible.name: text
        Accessible.description: tip
        Accessible.ignored: text.length === 0
        HoverHandler { id: hover }
        ToolTip.visible: hover.hovered && tip.length > 0 && text.length > 0
        ToolTip.text: tip
    }

    component LabelledField: RowLayout {
        id: labelled
        property string value
        property string format
        property string tip
        property bool warning: false
        property bool tabular: false
        readonly property string text: value.length > 0 ? format.arg(value) : ""
        readonly property color color: warning ? bar.warningColour : Theme.muted
        readonly property var parts: format.split("%1")
        visible: value.length > 0
        spacing: 4
        Layout.fillHeight: true
        Accessible.role: Accessible.StaticText
        Accessible.name: text
        Accessible.description: tip
        Accessible.ignored: !visible
        Icon {
            iconRole: "notice-warning"
            size: 14
            visible: labelled.warning
            color: bar.warningColour
            Layout.alignment: Qt.AlignVCenter
        }
        Label {
            text: labelled.parts[0].trim()
            visible: text.length > 0
            font: bar.statusFont
            color: labelled.color
            Accessible.ignored: true
            Layout.alignment: Qt.AlignVCenter
        }
        Label {
            text: labelled.value
            font: labelled.tabular ? bar.tabularFont : bar.valueFont
            color: labelled.warning ? bar.warningColour : Theme.text
            Accessible.ignored: true
            Layout.alignment: Qt.AlignVCenter
        }
        Label {
            text: (labelled.parts[1] ?? "").trim()
            visible: text.length > 0
            font: bar.statusFont
            color: labelled.color
            Accessible.ignored: true
            Layout.alignment: Qt.AlignVCenter
        }
        HoverHandler { id: labelledHover }
        ToolTip.visible: labelledHover.hovered && tip.length > 0
        ToolTip.text: tip
    }

    RowLayout {
        id: row
        anchors.fill: parent
        anchors.leftMargin: 12
        anchors.rightMargin: 12
        spacing: 16

        ToolButton {
            id: pluginsWorking
            objectName: "statusPluginsWorking"
            visible: bar.workingPlugins.length > 0
            focusPolicy: Qt.NoFocus
            padding: 0
            Layout.fillHeight: true
            //: The status bar's busy icon: how many background plugins are working
            text: qsTr("%n plugin(s) working", "", bar.workingPlugins.length)
            contentItem: Row {
                spacing: 4
                Icon {
                    iconRole: "run-busy"
                    accentColor: IconTheme.accent
                    anchors.verticalCenter: parent.verticalCenter
                }
                Label {
                    text: bar.workingPlugins.length
                    font: bar.statusFont
                    anchors.verticalCenter: parent.verticalCenter
                }
            }
            Accessible.name: text
            ToolTip.visible: hovered
            ToolTip.text: text
            onClicked: workingPopover.openAt(pluginsWorking)
        }
        Field {
            objectName: "selectionStatus"
            text: bar.selectionText
            font: bar.valueFont
            color: Theme.text
        }
        Field {
            objectName: "saveStatus"
            text: bar.saveText
        }
        Field {
            objectName: "statusReview"
            text: bar.reviewText
            tip: qsTranslate("HikariSub.Review", "Show the Review panel")
            TapHandler { onTapped: bar.reviewClicked() }
        }
        Field {
            objectName: "statusText"
            text: bar.shell.statusText
            tip: truncated ? text : ""
            fills: true
        }
        LabelledField {
            objectName: "statusVideoZoom"
            //: The status bar's video zoom; %1 is the percentage
            format: qsTr("Zoom %1")
            //: A percentage in the status bar; %1 is a number
            value: bar.fields[2] ? qsTr("%1 %").arg(bar.fields[2]) : ""
            tip: bar.fieldsController.tooltips[2] ?? ""
        }
        LabelledField {
            objectName: "statusVideoResolution"
            //: The status bar's video size; %1 is the width × height
            format: qsTr("Video %1")
            value: bar.fields[5] ?? ""
            //: The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
            tip: qsTr("Video resolution, aspect ratio %1, shown at %2 %").arg(bar.fields[6] ?? "", bar.fields[1] ?? "")
        }
        LabelledField {
            objectName: "statusSubtitlesResolution"
            //: The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
            format: qsTr("Subtitles %1")
            value: bar.fields[7] ?? ""
            tip: bar.fieldsController.tooltips[7] ?? ""
            warning: bar.fieldsController.resolutionMismatch
        }
        LabelledField {
            objectName: "statusFramesPerSecond"
            //: The status bar's frame rate; %1 is a number
            format: qsTr("%1 fps")
            value: bar.fields[4] ?? ""
            tip: bar.fieldsController.tooltips[4] ?? ""
        }
        LabelledField {
            objectName: "statusVideoDuration"
            //: The status bar's video length; %1 is a time
            format: qsTr("Length %1")
            value: bar.fields[3] ?? ""
            tip: bar.fieldsController.tooltips[3] ?? ""
            tabular: true
        }
        Field {
            objectName: "statusVideoName"
            text: bar.fields[8] ?? ""
            visible: text.length > 0
            tip: truncated ? text : (bar.fieldsController.tooltips[8] ?? "")
            Layout.minimumWidth: Math.min(implicitWidth, 80)
            Layout.preferredWidth: Math.ceil(implicitWidth)
            Layout.maximumWidth: Math.ceil(implicitWidth)
            fills: true
        }
        Row {
            id: trailingItems
            objectName: "statusTrailing"
            visible: pluginItemsRepeater.count > 0 || children.length > 1
            spacing: 14
            Layout.alignment: Qt.AlignVCenter
            Repeater {
                id: pluginItemsRepeater
                model: bar.pluginItems.filter(item => bar.hiddenItems.indexOf(item.key) < 0)
                delegate: AbstractButton {
                    id: pluginItem
                    required property var modelData
                    objectName: "pluginStatus_" + modelData.key
                    readonly property bool runs: modelData.command.length > 0
                    readonly property color tone: modelData.tone === "danger" ? Theme.danger
                                                  : modelData.tone === "warning" ? bar.warningColour : bar.palette.windowText
                    enabled: runs
                    focusPolicy: runs ? Qt.TabFocus : Qt.NoFocus
                    hoverEnabled: true
                    implicitWidth: content.implicitWidth
                    implicitHeight: content.implicitHeight
                    Accessible.role: runs ? Accessible.Button : Accessible.StaticText
                    Accessible.name: modelData.title + (modelData.text.length > 0 ? ": " + modelData.text : "")
                    Accessible.description: modelData.tooltip
                    ToolTip.visible: hovered && modelData.tooltip.length > 0
                    ToolTip.text: modelData.pluginName + ": " + modelData.tooltip
                    onClicked: bar.pluginItemClicked(modelData)
                    contentItem: Row {
                        id: content
                        spacing: 4
                        Icon {
                            iconRole: pluginItem.modelData.icon
                            size: 14
                            visible: pluginItem.modelData.icon.length > 0
                            color: pluginItem.tone
                            anchors.verticalCenter: parent.verticalCenter
                        }
                        Label {
                            text: pluginItem.modelData.text
                            visible: text.length > 0
                            font: bar.statusFont
                            color: pluginItem.tone
                            textFormat: Text.PlainText
                            anchors.verticalCenter: parent.verticalCenter
                        }
                    }
                }
            }
        }
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        enabled: bar.pluginTitles.length > 0
        onTapped: eventPoint => statusBarMenu.popup(eventPoint.position.x, eventPoint.position.y)
    }

    ShellMenu {
        id: statusBarMenu
        objectName: "statusBarMenu"
        Instantiator {
            model: bar.pluginTitles
            delegate: ShellMenuItem {
                required property var modelData
                objectName: "statusItemToggle_" + modelData.key
                text: modelData.title
                help: modelData.pluginName
                checkable: true
                checked: bar.hiddenItems.indexOf(modelData.key) < 0
                onTriggered: bar.pluginItemHidden(modelData.key, !checked)
            }
            onObjectAdded: (index, object) => statusBarMenu.insertItem(index, object)
            onObjectRemoved: (index, object) => statusBarMenu.removeItem(object)
        }
    }

    Popover {
        id: workingPopover
        objectName: "pluginsWorkingPopover"
        title: qsTr("Plugins working")
        showTitle: true
        Repeater {
            model: bar.workingPlugins
            RowLayout {
                id: workingRow
                required property var modelData
                objectName: "pluginWorking_" + modelData.plugin
                spacing: 12
                Layout.fillWidth: true
                Layout.minimumWidth: 280
                ColumnLayout {
                    spacing: 2
                    Layout.fillWidth: true
                    Label {
                        text: workingRow.modelData.name
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                    Label {
                        text: workingRow.modelData.what
                        textFormat: Text.PlainText
                        color: Theme.muted
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
                DangerButton {
                    objectName: "pluginWorkingStop"
                    text: qsTr("Stop")
                    Accessible.description: workingRow.modelData.name
                    onClicked: bar.pluginRuntime.stopWorking(workingRow.modelData.plugin)
                }
            }
        }
    }
}
