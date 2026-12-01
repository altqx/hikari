pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

Rectangle {
    id: root
    objectName: "nodeModeBar"
    required property NodeEffectsController controller
    property AppQuickInput quickInput: null
    required property MessageHost messages
    property VideoController video: null
    signal leave()
    signal sourcesRequested()
    signal manageLibrary()
    signal problemChosen(string node)
    implicitHeight: column.implicitHeight
    color: Theme.panel
    readonly property bool editable: controller.editable && !controller.newerFormat

    function exportAs(karaOK) {
        const blockers = root.controller.exportAsTemplate(karaOK)
        if (blockers.length > 0)
            exportPopup.openWith(blockers)
    }
    function renameGraph() {
        const name = root.controller.name
        root.quickInput.askFor({
            title: qsTr("Rename"),
            prompt: qsTr("Graph name"),
            value: name,
            from: root,
            check: text => text === name ? "" : root.controller.graphNameProblem(text)
        }, text => {
            if (text !== null && text !== name)
                root.controller.renameGraph(text)
        })
    }
    function saveToLibrary(tier) {
        const name = root.controller.name
        if (!root.controller.libraryHolds(tier, name)) {
            root.controller.saveToLibrary(tier)
            return
        }
        root.messages.ask({
            title: qsTr("Save to the library"),
            text: tier === "project" ? qsTr("Replace “%1” in this project’s library?").arg(name)
                                     : qsTr("Replace “%1” in your library?").arg(name),
            severity: "warning",
            from: root,
            choices: [
                { id: "replace", text: qsTr("Replace"), role: "destructive" },
                { id: "cancel", text: qsTr("Cancel"), role: "reject", isDefault: true }
            ]
        }, answer => {
            if (answer === "replace")
                root.controller.saveToLibrary(tier)
        })
    }
    function milliseconds(ms) {
        return qsTr("%1 ms").arg(ms < 10 ? ms.toFixed(1) : Math.round(ms))
    }
    function karaokeLines(n) {
        if (root.controller.typesetting)
            return n === 1 ? qsTr("1 selected line") : qsTr("%n selected lines", "", n)
        return n === 1 ? qsTr("1 karaoke line") : qsTr("%n karaoke lines", "", n)
    }

    ColumnLayout {
        id: column
        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 8
            Layout.rightMargin: 8
            Layout.topMargin: 4
            Layout.bottomMargin: 4
            spacing: 6

            Icon {
                iconRole: "node-editor"
            }
            Label {
                text: qsTr("Node effects")
                font.bold: true
            }
            ComboBox {
                id: graphBox
                objectName: "nodeGraphBox"
                Layout.preferredWidth: 180
                visible: root.controller.graphs.length > 0
                model: root.controller.graphs.map(g => g.name)
                currentIndex: root.controller.graphs.findIndex(g => g.line === root.controller.current)
                displayText: root.controller.name
                onActivated: index => root.controller.current = root.controller.graphs[index].line
                Accessible.name: qsTr("Graph")
            }
            Label {
                visible: root.controller.graphs.length === 0
                text: qsTr("No graph")
                color: Theme.muted
            }
            IconToolButton {
                id: graphMenuButton
                objectName: "nodeGraphMenuButton"
                iconRole: "panel-menu"
                text: qsTr("More options")
                enabled: root.controller.available
                down: graphMenu.visible
                onClicked: graphMenu.popup(graphMenuButton, 0, graphMenuButton.height)
                Accessible.role: Accessible.ButtonMenu
            }

            Rectangle {
                visible: root.controller.hasGraph
                implicitWidth: 1
                implicitHeight: 20
                color: Theme.line
            }
            Label {
                visible: root.controller.hasGraph && !root.controller.typesetting
                text: qsTr("Style")
            }
            ComboBox {
                id: styleBox
                objectName: "nodeStyleBox"
                visible: root.controller.hasGraph && !root.controller.typesetting
                Layout.preferredWidth: 130
                enabled: root.editable
                readonly property string allStyles: qsTr("All styles")
                model: [allStyles].concat(root.controller.styles)
                currentIndex: root.controller.allStyles ? 0 : root.controller.styles.indexOf(root.controller.style) + 1
                displayText: root.controller.allStyles ? allStyles : root.controller.style
                onActivated: index => {
                    if (index === 0) {
                        root.controller.setAllStyles(true)
                    } else {
                        root.controller.setAllStyles(false)
                        root.controller.setStyle(root.controller.styles[index - 1])
                    }
                }
                Accessible.name: qsTr("Style")
            }
            Label {
                visible: root.controller.hasGraph
                text: qsTr("Seed")
            }
            TextField {
                id: seedField
                objectName: "nodeSeed"
                visible: root.controller.hasGraph
                Layout.preferredWidth: 80
                enabled: root.editable
                text: root.controller.seed
                validator: IntValidator { bottom: 0 }
                Accessible.name: qsTr("Seed")
                onEditingFinished: {
                    if (text !== String(root.controller.seed))
                        root.controller.setSeed(Number(text))
                    root.controller.commit()
                }
            }
            IconToolButton {
                objectName: "nodeNewGraphSeed"
                visible: root.controller.hasGraph
                iconRole: "refresh"
                text: qsTr("New seed")
                enabled: root.editable
                onClicked: {
                    root.controller.newSeed()
                    root.controller.commit()
                }
            }
            Button {
                objectName: "nodeSources"
                visible: root.controller.hasGraph
                flat: true
                //: Opens Source lines; %n is how many Lines the graph runs on
                text: qsTr("Sources: %n chosen line(s)", "", root.controller.chosenCount)
                onClicked: root.sourcesRequested()
            }

            Item {
                Layout.fillWidth: true
            }

            Button {
                id: problemsButton
                objectName: "nodeProblems"
                visible: root.controller.hasGraph
                flat: true
                enabled: root.controller.problems.length > 0
                icon.source: root.controller.problems.length > 0 ? IconTheme.image("problem", Theme.danger, Theme.danger, false) : ""
                icon.color: "transparent"
                text: root.controller.problems.length === 0 ? qsTr("No problems")
                      : root.controller.problems.length === 1 ? qsTr("1 problem")
                      : qsTr("%n problems", "", root.controller.problems.length)
                down: problemsPopup.visible
                onClicked: problemsPopup.open()
                Accessible.role: Accessible.ButtonDropDown
            }
            Label {
                objectName: "nodeLastApply"
                visible: text !== ""
                color: root.controller.lastApply.failed ? Theme.danger : Theme.muted
                elide: Text.ElideRight
                Layout.maximumWidth: 320
                text: {
                    const a = root.controller.lastApply
                    if (a.failed)
                        return qsTr("Apply stopped with a problem; nothing changed.")
                    if (a.lines === undefined)
                        return ""
                    //: After Apply: %n the Lines written, %1 the karaoke Lines they came from, %2 the run's time
                    return qsTr("Applied: %n lines from %1 in %2", "", a.lines).arg(root.karaokeLines(a.sources), root.milliseconds(a.ms))
                }
            }
            RowLayout {
                spacing: 0
                PrimaryButton {
                    objectName: "nodeApply"
                    joinedEdges: Qt.RightEdge
                    text: qsTr("Apply")
                    enabled: root.controller.canApply
                    onClicked: root.controller.apply(false)
                    Accessible.description: qsTr("Apply to the chosen lines")
                }
                PrimaryButton {
                    id: applyArrow
                    objectName: "nodeApplyArrow"
                    joinedEdges: Qt.LeftEdge
                    implicitWidth: 24
                    leftPadding: 4
                    rightPadding: 4
                    text: "⌄"
                    enabled: root.controller.hasGraph && root.editable
                    onClicked: applyMenu.popup(applyArrow, applyArrow.width - applyMenu.width, applyArrow.height)
                    Accessible.name: qsTr("Apply options")
                    Accessible.role: Accessible.ButtonMenu
                }
            }
            IconToolButton {
                objectName: "nodeLeave"
                iconRole: "exit"
                text: qsTr("Leave node effects")
                display: AbstractButton.TextBesideIcon
                onClicked: root.leave()
            }
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: 1
            color: Theme.line
        }

        RowLayout {
            objectName: "nodeTrustNotice"
            visible: root.controller.hasGraph && root.controller.hasLua && !root.controller.trusted
            Layout.fillWidth: true
            Layout.margins: 8
            spacing: 8
            Icon {
                iconRole: "notice-warning"
                color: Theme.warning
                accentColor: Theme.warning
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: qsTr("This file’s node effects run Lua code with your rights. Preview them if you trust the file.")
            }
            Button {
                objectName: "nodeTrustButton"
                text: qsTr("Preview")
                icon.source: IconTheme.image("play-line", IconTheme.normal, IconTheme.accent, false)
                icon.color: "transparent"
                onClicked: root.controller.trustDocument()
            }
        }
        RowLayout {
            objectName: "nodeNewerNotice"
            visible: root.controller.newerFormat
            Layout.fillWidth: true
            Layout.margins: 8
            spacing: 8
            Icon {
                iconRole: "notice-info"
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: qsTr("This graph was saved by a newer HikariSub, so it opens read-only. Update HikariSub to edit it.")
            }
        }
    }

    ShellMenu {
        id: graphMenu
        objectName: "nodeGraphMenu"
        ShellMenuItem {
            objectName: "nodeMenuNew"
            iconRole: "add"
            text: qsTr("New graph")
            enabled: root.controller.editable
            onTriggered: root.controller.newGraph()
        }
        NodePresetMenu {
            objectName: "nodeGraphPresetMenu"
            controller: root.controller
            enabled: root.controller.editable
        }
        NodeLibraryMenu {
            id: libraryMenu
            controller: root.controller
            enabled: root.controller.editable && !libraryMenu.empty
            onManage: root.manageLibrary()
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeMenuRename"
            iconRole: "edit"
            text: qsTr("Rename…")
            enabled: root.controller.current !== 0 && root.editable
            onTriggered: root.renameGraph()
        }
        ShellMenuItem {
            objectName: "nodeMenuDuplicate"
            iconRole: "duplicate"
            text: qsTr("Duplicate")
            enabled: root.controller.hasGraph && root.controller.editable
            onTriggered: root.controller.duplicateGraph()
        }
        ShellMenuItem {
            objectName: "nodeMenuSave"
            visible: !root.controller.hasProjectLibrary
            height: visible ? implicitHeight : 0
            iconRole: "save-as"
            text: qsTr("Save to the library")
            help: qsTr("Keeps a copy of this graph in your user folder, to add to other files.")
            enabled: root.controller.hasGraph
            onTriggered: root.saveToLibrary("user")
        }
        ShellMenu {
            objectName: "nodeMenuSaveTier"
            iconRole: "save-as"
            title: qsTr("Save to the library")
            enabled: root.controller.hasGraph && root.controller.hasProjectLibrary
            ShellMenuItem {
                objectName: "nodeMenuSaveProject"
                iconRole: "save-as"
                text: qsTr("This project")
                help: qsTr("Keeps a copy in the project’s .hikari folder, for everyone who opens the project.")
                onTriggered: root.saveToLibrary("project")
            }
            ShellMenuItem {
                objectName: "nodeMenuSaveYours"
                iconRole: "save-as"
                text: qsTr("Yours")
                help: qsTr("Keeps a copy of this graph in your user folder, to add to other files.")
                onTriggered: root.saveToLibrary("user")
            }
        }
        ShellMenu {
            objectName: "nodeMenuExport"
            iconRole: "export"
            title: qsTr("Export as template lines")
            enabled: root.controller.hasGraph && root.controller.editable
            ShellMenuItem {
                objectName: "nodeExportKaraOK"
                iconRole: "export"
                text: qsTr("karaOK templates")
                help: qsTr("Uses karaOK template syntax. Runs in HikariSub; in Aegisub it needs the karaOK templater.")
                onTriggered: root.exportAs(true)
            }
            ShellMenuItem {
                objectName: "nodeExportStock"
                iconRole: "export"
                text: qsTr("Aegisub 3.2.2 templates")
                help: qsTr("Adds template lines after the graph line that make the same lines in Aegisub’s karaoke templater.")
                onTriggered: root.exportAs(false)
            }
        }
        MenuSeparator {}
        ShellMenuItem {
            objectName: "nodeMenuDelete"
            iconRole: "delete"
            text: qsTr("Delete graph")
            help: qsTr("Removes the graph line and the lines it wrote. Undo brings them back.")
            enabled: root.controller.current !== 0 && root.controller.editable
            onTriggered: root.controller.deleteGraph()
        }
    }

    ShellMenu {
        id: applyMenu
        objectName: "nodeApplyMenu"
        ShellMenuItem {
            objectName: "nodeApplyAll"
            iconRole: "karaoke"
            visible: !root.controller.typesetting
            height: visible ? implicitHeight : 0
            text: qsTr("Apply to every karaoke line")
            help: qsTr("Runs on every karaoke line of the graph’s style, ticked or not.")
            onTriggered: root.controller.applyToEvery()
        }
        ShellMenuItem {
            objectName: "nodeApplySelected"
            iconRole: "select-lines"
            text: qsTr("Apply to the selected lines")
            help: root.controller.canApplySelected
                  ? qsTr("Only the lines selected in “Source lines” are regenerated; the others keep their output.")
                  : root.controller.typesetting ? qsTr("Select lines in “Source lines” first.")
                  : qsTr("Select karaoke lines in “Source lines” first.")
            enabled: root.controller.canApplySelected
            onTriggered: root.controller.apply(true)
        }
        ShellMenuItem {
            objectName: "nodeApplyPlayhead"
            iconRole: "play-line"
            text: qsTr("Apply to the line at the playhead")
            enabled: root.video !== null && root.video.timeMs >= 0
            onTriggered: root.controller.applyAt(root.video.timeMs)
        }
    }

    Popup {
        id: exportPopup
        objectName: "nodeExportPopup"
        property var blockers: []
        function openWith(rows) {
            blockers = rows
            open()
        }
        parent: graphMenuButton
        y: graphMenuButton.height
        width: 420
        padding: 8
        contentItem: ColumnLayout {
            spacing: 6
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.bold: true
                text: qsTr("These nodes have no form in a karaoke template, so the graph can’t be exported:")
            }
            Repeater {
                model: exportPopup.blockers
                delegate: ItemDelegate {
                    id: blocker
                    required property var modelData
                    required property int index
                    objectName: "nodeExportBlocker_" + index
                    Layout.fillWidth: true
                    Accessible.name: blockerLabel.text
                    contentItem: Label {
                        id: blockerLabel
                        wrapMode: Text.Wrap
                        textFormat: Text.StyledText
                        text: "<b>" + Qt.escapeHtml(blocker.modelData.node) + ":</b> " + Qt.escapeHtml(blocker.modelData.message)
                    }
                    onClicked: {
                        exportPopup.close()
                        if (blocker.modelData.viewNode !== "")
                            root.problemChosen(blocker.modelData.viewNode)
                    }
                }
            }
        }
    }

    Popup {
        id: problemsPopup
        objectName: "nodeProblemsPopup"
        parent: problemsButton
        y: problemsButton.height
        x: problemsButton.width - width
        width: 420
        padding: 8
        contentItem: ColumnLayout {
            spacing: 6
            Repeater {
                model: root.controller.problems
                delegate: ItemDelegate {
                    id: problem
                    required property var modelData
                    required property int index
                    objectName: "nodeProblem_" + index
                    Layout.fillWidth: true
                    Accessible.name: label.text
                    contentItem: RowLayout {
                        spacing: 6
                        Icon {
                            Layout.alignment: Qt.AlignTop
                            iconRole: "problem"
                            color: Theme.danger
                            accentColor: Theme.danger
                        }
                        Label {
                            id: label
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            textFormat: Text.StyledText
                            text: "<b>" + Qt.escapeHtml(problem.modelData.node + (problem.modelData.port !== "" ? " › " + problem.modelData.port : ""))
                                  + ":</b> " + Qt.escapeHtml(problem.modelData.message)
                        }
                    }
                    onClicked: {
                        problemsPopup.close()
                        if (problem.modelData.viewNode !== "")
                            root.problemChosen(problem.modelData.viewNode)
                    }
                }
            }
        }
    }
}
