pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import Hikari.Ui

ShellMenu {
    id: libraryMenu
    objectName: "nodeLibraryMenu"
    required property NodeEffectsController controller
    // Insert from the library: a choice is a snippet, and Manage library… isn't offered.
    property bool inserting: false
    signal snippetChosen(string tier, string name)
    signal manage()
    title: qsTr("From the library")
    iconRole: "node-library"
    readonly property var projectGraphs: controller.library.find(t => t.tier === "project")?.graphs ?? []
    readonly property var userGraphs: controller.library.find(t => t.tier === "user")?.graphs ?? []
    readonly property bool empty: projectGraphs.length === 0 && userGraphs.length === 0
                                  && controller.pluginLibrary.length === 0
    enabled: !empty

    function indexOfItem(item) {
        for (let i = 0; i < count; ++i)
            if (itemAt(i) === item)
                return i
        return count
    }
    function pick(tier, name) {
        if (inserting)
            snippetChosen(tier, name)
        else
            controller.addFromLibrary(tier, name)
    }

    MenuHeading {
        id: projectHeading
        visible: libraryMenu.controller.hasProjectLibrary && libraryMenu.projectGraphs.length > 0
        height: visible ? implicitHeight : 0
        text: qsTr("This project")
    }
    Instantiator {
        model: libraryMenu.projectGraphs
        delegate: ShellMenuItem {
            required property string modelData
            required property int index
            objectName: "nodeLibraryProject_" + index
            iconRole: "node-library"
            text: modelData
            onTriggered: libraryMenu.pick("project", modelData)
        }
        onObjectAdded: (index, object) => libraryMenu.insertItem(libraryMenu.indexOfItem(projectHeading) + 1 + index, object)
        onObjectRemoved: (index, object) => libraryMenu.removeItem(object)
    }
    MenuHeading {
        id: userHeading
        visible: libraryMenu.controller.hasProjectLibrary && libraryMenu.userGraphs.length > 0
        height: visible ? implicitHeight : 0
        text: qsTr("Yours")
    }
    Instantiator {
        model: libraryMenu.userGraphs
        delegate: ShellMenuItem {
            required property string modelData
            required property int index
            objectName: "nodeLibrary_" + index
            iconRole: "node-library"
            text: modelData
            onTriggered: libraryMenu.pick("user", modelData)
        }
        onObjectAdded: (index, object) => libraryMenu.insertItem(libraryMenu.indexOfItem(userHeading) + 1 + index, object)
        onObjectRemoved: (index, object) => libraryMenu.removeItem(object)
    }
    MenuSeparator {
        id: pluginSeparator
        visible: libraryMenu.controller.pluginLibrary.length > 0
                 && (libraryMenu.projectGraphs.length > 0 || libraryMenu.userGraphs.length > 0)
        height: visible ? implicitHeight : 0
    }
    Instantiator {
        model: libraryMenu.controller.pluginLibrary
        delegate: ShellMenu {
            id: pluginMenu
            required property var modelData
            required property int index
            objectName: "nodePluginLibrary_" + index
            title: modelData.name
            iconRole: "plugins"
            Instantiator {
                model: pluginMenu.modelData.graphs
                delegate: ShellMenuItem {
                    required property var modelData
                    required property int index
                    objectName: "nodePluginLibrary_" + pluginMenu.index + "_" + index
                    iconRole: "node-library"
                    text: modelData.title
                    onTriggered: libraryMenu.inserting ? libraryMenu.snippetChosen("plugin", modelData.file)
                                                       : libraryMenu.controller.addFromPlugin(modelData.file)
                }
                onObjectAdded: (index, object) => pluginMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => pluginMenu.removeItem(object)
            }
        }
        onObjectAdded: (index, object) => libraryMenu.insertMenu(libraryMenu.indexOfItem(manageSeparator), object)
        onObjectRemoved: (index, object) => libraryMenu.removeMenu(object)
    }
    MenuSeparator {
        id: manageSeparator
        visible: !libraryMenu.inserting && !libraryMenu.empty
        height: visible ? implicitHeight : 0
    }
    ShellMenuItem {
        objectName: "nodeLibraryManage"
        visible: !libraryMenu.inserting
        height: visible ? implicitHeight : 0
        iconRole: "node-library"
        text: qsTr("Manage library…")
        onTriggered: libraryMenu.manage()
    }
}
