pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.Home"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

HomeCard {
    id: card
    required property HomePage home
    required property WhatsNewContent news
    property bool showsPicture: true
    property int itemCount: news ? news.items.length : 0
    property bool fitsItemsToHeight: false
    readonly property var shownItems: news.items.slice(0, itemCount)
    readonly property real chromeHeight: header.implicitHeight + spacing
                                         + (picture.visible ? picture.Layout.preferredHeight + spacing : 0)
                                         + spacing + allNews.implicitHeight
    readonly property int fittingCount: {
        if (!fitsItemsToHeight)
            return entries.count
        let used = 0
        for (let i = 0; i < entries.count; ++i) {
            const entry = entries.itemAt(i)
            if (!entry)
                return i
            used += (i > 0 ? spacing : 0) + entry.implicitHeight
            if (used > height - 2 * padding - chromeHeight + 0.5)
                return i
        }
        return entries.count
    }

    implicitHeight: fitsItemsToHeight ? 2 * padding + chromeHeight + itemsHeight() : naturalHeight

    function itemsHeight() {
        let total = 0
        for (let i = 0; i < entries.count; ++i) {
            const entry = entries.itemAt(i)
            if (entry)
                total += (i > 0 ? spacing : 0) + entry.implicitHeight
        }
        return total
    }

    objectName: "homeWhatsNew"
    Accessible.name: heading.text
    spacing: 10

    RowLayout {
        id: header
        spacing: 8
        Layout.fillWidth: true
        Icon { iconRole: "whats-new"; size: 16 }
        Label {
            id: heading
            objectName: "whatsNewHeading"
            text: qsTr("New in %1").arg(card.home.version)
            font: card.home.titleFont
            elide: Text.ElideRight
            Layout.fillWidth: true
        }
        IconToolButton {
            objectName: "whatsNewClose"
            iconRole: "tab-close"
            text: qsTr("Close until the next version")
            onClicked: card.home.closeWhatsNew()
        }
    }

    Item {
        id: picture
        objectName: "whatsNewPicture"
        visible: card.showsPicture && card.news.picture.toString().length > 0
        Layout.fillWidth: true
        Layout.preferredHeight: 108
        Accessible.role: Accessible.Graphic
        Accessible.name: card.news.caption
        Accessible.description: card.news.credit
        Image {
            anchors.fill: parent
            source: card.news.picture
            fillMode: Image.PreserveAspectCrop
        }
        Rectangle {
            anchors.fill: parent
            anchors.margins: -Theme.radius
            radius: 2 * Theme.radius
            border.width: Theme.radius
            border.color: Theme.panel
            color: "transparent"
        }
        Label {
            id: caption
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 6
            width: Math.min(implicitWidth, parent.width - 16)
            elide: Text.ElideRight
            text: card.news.caption
            font: card.home.smallFont
            color: "white"
            style: Text.Outline
            styleColor: "#cc000000"
        }
        HoverHandler { id: pictureHover }
        ToolTip.visible: pictureHover.hovered && card.news.credit.length > 0
        ToolTip.text: card.news.credit
    }

    Repeater {
        id: entries
        model: card.shownItems
        delegate: Item {
            id: entry
            required property var modelData
            required property int index
            readonly property real nameTop: index > 0 ? divider.height + 8 : 0
            objectName: "whatsNewItem" + index
            visible: index < card.fittingCount
            implicitHeight: nameTop + name.implicitHeight + 2 + body.implicitHeight
            Layout.fillWidth: true
            Rectangle {
                id: divider
                visible: entry.index > 0
                color: Theme.line
                width: card.contentWidth
                height: 1
            }
            Icon {
                y: entry.nameTop + 1
                iconRole: entry.modelData.icon
                size: 16
                color: Theme.accent
                accentColor: Theme.accent
            }
            Label {
                id: name
                x: 24
                y: entry.nameTop
                width: card.contentWidth - x
                text: entry.modelData.name
                font: card.home.nameFont
                wrapMode: Text.Wrap
            }
            Label {
                id: body
                x: 24
                y: name.y + name.implicitHeight + 2
                width: card.contentWidth - x
                text: entry.modelData.text
                font: card.home.bodyFont
                color: Theme.muted
                wrapMode: Text.Wrap
            }
        }
    }

    Button {
        id: allNews
        objectName: "whatsNewAll"
        flat: true
        Layout.leftMargin: -leftPadding
        text: qsTr("All that’s new")
        font: card.home.bodyFont
        onClicked: card.home.allNewsRequested()
    }
}
