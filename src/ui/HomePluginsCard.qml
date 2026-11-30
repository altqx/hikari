pragma Translator: "HikariSub.Home"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

HomeCard {
    id: card
    required property HomePage home
    readonly property var market: home.app.pluginMarketplace
    readonly property var manager: home.app.pluginManager
    readonly property var rows: manager ? manager.plugins : []
    readonly property var turnedOn: rows.filter(r => r.enabled)
    readonly property bool checksUpdates: home.checksPluginUpdates
    readonly property int updates: checksUpdates && market ? market.updates : 0
    readonly property int asking: rows.filter(r => r.held.length > 0).length
    readonly property bool hasMarketplace: market !== null && market.available
    readonly property string firstHeld: rows.find(r => r.held.length > 0)?.id ?? ""

    objectName: "homePlugins"
    Accessible.name: heading.text

    RowLayout {
        spacing: 8
        Layout.fillWidth: true
        Icon { iconRole: "plugins"; size: 16 }
        Label {
            id: heading
            text: qsTr("Plugins")
            font: card.home.titleFont
            Layout.fillWidth: true
        }
        Label {
            objectName: "homePluginsUpdates"
            visible: card.updates > 0
            text: qsTr("%n updates", "", card.updates)
            font: card.home.smallFont
            color: Theme.onAccent
            leftPadding: 6
            rightPadding: 6
            topPadding: 1
            bottomPadding: 1
            background: Rectangle {
                color: Theme.accent
                radius: height / 2
            }
        }
    }

    Label {
        objectName: "homePluginsLine"
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        font: card.home.bodyFont
        color: Theme.muted
        textFormat: Text.StyledText
        linkColor: Theme.accent
        text: {
            const parts = []
            if (card.rows.length === 0) {
                parts.push(qsTr("Official plugins add formats, presets and themes."))
            } else {
                const names = card.turnedOn.slice(0, 3).map(r => r.name).join(", ")
                parts.push(qsTr("%n on", "", card.turnedOn.length)
                           + (names.length > 0 ? " · " + names + (card.turnedOn.length > 3 ? "…" : "") : ""))
            }
            if (card.asking > 0)
                parts.push(qsTr("%n update(s) ask(s) for more permissions.", "", card.asking))
            if (!card.checksUpdates)
                parts.push("<a href=\"settings\">" + qsTr("Update checks are off.") + "</a>")
            return parts.join(" ")
        }
        onLinkActivated: card.home.settingRequested("plugins.checkUpdates")
        HoverHandler { cursorShape: parent.hoveredLink.length > 0 ? Qt.PointingHandCursor : Qt.ArrowCursor }
    }

    RowLayout {
        spacing: 8
        Layout.fillWidth: true
        Button {
            objectName: "homePluginsReview"
            visible: card.asking > 0
            text: qsTr("Review…")
            onClicked: card.home.pluginsRequested("installed", card.firstHeld)
        }
        Button {
            objectName: "homePluginsUpdateAll"
            visible: card.asking === 0 && card.updates > 0
            text: qsTr("Update all")
            onClicked: card.market.updateAll()
        }
        Button {
            objectName: "homePluginsManage"
            visible: card.rows.length > 0 && card.updates === 0 && card.asking === 0
            flat: true
            Layout.leftMargin: -leftPadding
            text: qsTr("Manage")
            onClicked: card.home.pluginsRequested("installed", "")
        }
        IconTextButton {
            objectName: "homePluginsMarketplace"
            visible: card.hasMarketplace
            flat: true
            Layout.leftMargin: card.rows.length === 0 ? -leftPadding : 0
            iconRole: "marketplace"
            text: qsTr("Marketplace")
            onClicked: card.home.pluginsRequested("market", "")
        }
    }
}
