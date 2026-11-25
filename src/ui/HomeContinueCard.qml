pragma Translator: "HikariSub.Home"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

HomeCard {
    id: card
    required property HomePage home
    readonly property StartupOffer offer: home.offer
    readonly property bool offered: offer !== null && offer.active
    readonly property string shows: offered && offer.kind === "crash" ? "crash"
                                  : offered && offer.kind === "ask" ? "ask"
                                  : home.projectName.length > 0 && home.lastTabs.length > 0 ? "project"
                                  : home.sessionNames.length > 0 ? "session"
                                  : ""
    readonly property bool crash: shows === "crash"

    objectName: "homeContinue"
    visible: shows.length > 0
    boundary: crash ? Theme.warning : Theme.line
    Accessible.name: qsTr("Continue: %1").arg(title.text)

    function documentsText(names) {
        const count = names.length === 1 ? qsTr("1 document") : qsTr("%n documents", "", names.length)
        return count + " · " + home.namesText(names)
    }

    Rectangle {
        parent: card
        visible: card.crash
        width: 3
        height: card.height
        radius: card.radius
        color: Theme.warning
    }

    RowLayout {
        spacing: 12
        Layout.fillWidth: true
        Icon {
            iconRole: card.crash ? "notice-warning" : card.shows === "project" ? "project" : "session-open"
            size: 22
            color: card.crash ? Theme.warning : Theme.accent
            accentColor: card.crash ? Theme.warning : Theme.accent
            Layout.alignment: Qt.AlignVCenter
        }
        ColumnLayout {
            spacing: 2
            Layout.fillWidth: true
            Label {
                id: title
                objectName: "homeContinueTitle"
                font: card.home.titleFont
                Layout.fillWidth: true
                elide: Text.ElideRight
                text: card.offered ? card.offer.title
                    : card.shows === "project" ? card.home.projectName
                    : card.shows === "session" ? qsTr("Continue where you left off")
                    : ""
            }
            Label {
                objectName: "homeContinueLine"
                font: card.home.bodyFont
                color: Theme.muted
                Layout.fillWidth: true
                wrapMode: card.crash ? Text.Wrap : Text.NoWrap
                elide: Text.ElideRight
                text: card.crash ? card.offer.detail
                    : card.shows === "ask" ? card.documentsText(card.offer.names)
                    : card.shows === "project" ? qsTr("Last tabs: %1").arg(card.home.namesText(card.home.lastTabs))
                    : card.shows === "session" ? card.documentsText(card.home.sessionNames)
                    : ""
            }
        }
        Button {
            objectName: "homeContinueDismiss"
            visible: card.crash
            flat: true
            text: qsTr("Dismiss")
            onClicked: card.offer.end()
        }
        IconTextButton {
            objectName: "homeContinueAutosaves"
            visible: card.crash && card.offer.autosaveCount > 0
            flat: true
            iconRole: "autosave"
            text: qsTr("Autosaves…")
            onClicked: card.home.autosavesRequested()
        }
        CheckBox {
            objectName: "homeContinueAlways"
            visible: card.shows === "ask"
            text: qsTr("Restore it at every start")
            onToggled: card.offer.setRestoreAlways(checked)
        }
        Button {
            objectName: "homeContinueLastSession"
            visible: card.shows === "project" && card.home.sessionNames.length > 0
            flat: true
            text: qsTr("Last session")
            onClicked: card.home.restoreRequested()
        }
        PrimaryButton {
            objectName: "homeReopenTabs"
            visible: card.shows === "project"
            text: qsTr("Reopen last tabs (%1)").arg(card.home.lastTabs.length)
            Accessible.description: title.text
            onClicked: card.home.app.reopenProjectTabs(card.home.shellWindow)
        }
        PrimaryButton {
            objectName: "homeContinueRestore"
            visible: card.shows === "session" || (card.offered && card.offer.restorable)
            text: card.crash ? qsTr("Restore session") : qsTr("Restore")
            Accessible.description: title.text
            onClicked: card.offered ? card.offer.restore() : card.home.restoreRequested()
        }
    }
}
