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
    readonly property var shownItems: news.items.slice(0, itemCount)

    objectName: "homeWhatsNew"
    Accessible.name: heading.text
    spacing: 10

    RowLayout {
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
        model: card.shownItems
        delegate: ColumnLayout {
            id: entry
            required property var modelData
            required property int index
            objectName: "whatsNewItem" + index
            spacing: 8
            Layout.fillWidth: true
            Rectangle {
                visible: entry.index > 0
                color: Theme.line
                implicitHeight: 1
                Layout.fillWidth: true
            }
            RowLayout {
                spacing: 8
                Layout.fillWidth: true
                Icon {
                    iconRole: entry.modelData.icon
                    size: 16
                    color: Theme.accent
                    accentColor: Theme.accent
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: 1
                }
                ColumnLayout {
                    spacing: 2
                    Layout.fillWidth: true
                    Label {
                        text: entry.modelData.name
                        font: card.home.nameFont
                        wrapMode: Text.Wrap
                        Layout.fillWidth: true
                    }
                    Label {
                        text: entry.modelData.text
                        font: card.home.bodyFont
                        color: Theme.muted
                        wrapMode: Text.Wrap
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }

    Button {
        objectName: "whatsNewAll"
        flat: true
        Layout.leftMargin: -leftPadding
        text: qsTr("All that’s new")
        font: card.home.bodyFont
        onClicked: card.home.allNewsRequested()
    }
}
