pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.Workspace"
import QtQuick
import QtQuick.Controls
import Hikari.Ui

ShellMenu {
    id: layoutMenu
    required property var layouts
    property string prefix: "layout"
    property Action lockAction
    property string lockReason
    readonly property var presets: ["Editing", "Timing", "Translation", "Typesetting", "Karaoke"]
    signal presetChosen(string name)
    signal savedLayoutChosen(string name)
    signal saveRequested()
    signal resetRequested()
    signal manageRequested()
    function placeLayoutRow(row) {
        let at = 0
        while (at < count && itemAt(at) !== actionsSeparator)
            ++at
        while (at > 0 && itemAt(at - 1).layoutOrder > row.layoutOrder)
            --at
        insertItem(at, row)
    }

    readonly property var presetTexts: [QT_TRANSLATE_NOOP("HikariSub.Workspace", "Editing"),
        QT_TRANSLATE_NOOP("HikariSub.Workspace", "Timing"), QT_TRANSLATE_NOOP("HikariSub.Workspace", "Translation"),
        QT_TRANSLATE_NOOP("HikariSub.Workspace", "Typesetting"), QT_TRANSLATE_NOOP("HikariSub.Workspace", "Karaoke")]
    Instantiator {
        model: layoutMenu.presets
        delegate: MenuRadioItem {
            id: presetItem
            required property string modelData
            required property int index
            readonly property int layoutOrder: index
            objectName: layoutMenu.prefix + "Preset" + modelData
            text: qsTranslate("HikariSub.Workspace", modelData)
            checked: layoutMenu.layouts.layout.length === 0 && layoutMenu.layouts.preset === modelData
            enabled: !layoutMenu.layouts.locked
            onTriggered: {
                checked = Qt.binding(() => layoutMenu.layouts.layout.length === 0 && layoutMenu.layouts.preset === modelData)
                layoutMenu.presetChosen(modelData)
            }
        }
        onObjectAdded: (index, object) => layoutMenu.placeLayoutRow(object)
        onObjectRemoved: (index, object) => layoutMenu.removeItem(object)
    }
    Instantiator {
        model: layoutMenu.layouts.savedLayouts
        delegate: MenuRadioItem {
            required property var modelData
            required property int index
            readonly property int layoutOrder: layoutMenu.presets.length + index
            readonly property bool fromPlugin: modelData.tier === "plugin"
            objectName: layoutMenu.prefix + "Saved" + index
            text: modelData.name
            iconRole: fromPlugin ? "plugins"
                    : layoutMenu.layouts.hasProject ? (modelData.tier === "project" ? "project" : "mine") : ""
            reason: modelData.hidden ? qsTr("Hidden by the project’s copy") : ""
            enabled: modelData.usable && !modelData.hidden && !layoutMenu.layouts.locked
            checked: !modelData.hidden && layoutMenu.layouts.layout === modelData.name
            onTriggered: {
                checked = Qt.binding(() => !modelData.hidden && layoutMenu.layouts.layout === modelData.name)
                layoutMenu.savedLayoutChosen(modelData.name)
            }
        }
        onObjectAdded: (index, object) => layoutMenu.placeLayoutRow(object)
        onObjectRemoved: (index, object) => layoutMenu.removeItem(object)
    }
    MenuSeparator {
        id: actionsSeparator
        objectName: layoutMenu.prefix + "ActionsSeparator"
    }
    ShellMenuItem {
        objectName: layoutMenu.prefix + "SaveAs"
        iconRole: "layout-save"
        text: qsTr("Save layout as…")
        onTriggered: layoutMenu.saveRequested()
    }
    ShellMenuItem {
        objectName: layoutMenu.prefix + "Reset"
        iconRole: "layout-reset"
        text: qsTr("Reset this layout")
        enabled: !layoutMenu.layouts.locked
        onTriggered: layoutMenu.resetRequested()
    }
    ShellMenuItem {
        objectName: layoutMenu.prefix + "RestoreBackup"
        iconRole: "layout-restore"
        text: qsTr("Restore the previous layout")
        enabled: layoutMenu.layouts.hasBackup && !layoutMenu.layouts.locked
        reason: layoutMenu.layouts.hasBackup && layoutMenu.layouts.locked ? qsTr("Layout is locked") : ""
        onTriggered: layoutMenu.layouts.restoreBackup()
    }
    ShellMenuItem {
        objectName: layoutMenu.prefix + "Manage"
        iconRole: "layout-manage"
        text: qsTr("Manage layouts")
        enabled: layoutMenu.layouts.savedLayouts.length > 0
        onTriggered: layoutMenu.manageRequested()
    }
    MenuSeparator {
        visible: layoutMenu.lockAction !== null
        height: visible ? implicitHeight : 0
    }
    ShellMenuItem {
        objectName: layoutMenu.prefix + "Lock"
        command: "GLOBAL_TOGGLE_LOCK_LAYOUT"
        iconRole: "layout-lock"
        action: layoutMenu.lockAction
        visible: layoutMenu.lockAction !== null
        height: visible ? implicitHeight : 0
        keepsMenuOpen: false
        reason: layoutMenu.lockReason
    }
}
