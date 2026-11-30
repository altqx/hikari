pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Controls.impl
import Hikari.Ui

MenuItem {
    id: control
    property bool keepsMenuOpen: checkable
    property bool holdsMenu: false
    // MUST KILL: holdMenu cuts the menu's own close on first highlight, so onTriggered must dismiss it
    function holdMenu() {
        if (keepsMenuOpen && !subMenu && !holdsMenu)
            holdsMenu = ShellMenus.keepOpen(control)
    }
    function keepsOpenNow() {
        return holdsMenu && keepsMenuOpen && !ShellMenus.shiftHeld()
    }
    onMenuChanged: holdsMenu = false
    visible: !subMenu || subMenu.shown !== false
    height: subMenu && subMenu.shown === false ? 0 : implicitHeight
    onHighlightedChanged: if (highlighted) holdMenu()
    onPressed: holdMenu()
    property string iconRole
    property string command
    property int commandWindow: MenuKeys.windowOf(command)
    property int standardKey: StandardKey.UnknownKey
    property string shortcutText
    property string detailText
    // Qt reads "<" or "&lt;" as rich text; an <img> would be fetched and crashes IconLabel.
    readonly property bool plainLabel: text.indexOf("<") >= 0 || text.indexOf("&lt;") >= 0
    readonly property string keysText: (shortcutText
        || (subMenu && typeof subMenu.shortcutText === "string" ? subMenu.shortcutText : "")
        || MenuKeys.text(command, commandWindow)
        || (standardKey !== StandardKey.UnknownKey ? ShellMenus.standardKeyText(standardKey) : ""))
        .replace(/(Ctrl|Shift|Alt|Meta|Win|Cmd)-/g, "$1+")
    readonly property string columnText: keysText || detailText
        || (subMenu && typeof subMenu.detailText === "string" ? subMenu.detailText : "")
    property string help
    // Shown under the row: a disabled row gets no hover, so a tooltip would never show.
    property string reason
    property string description
    property bool danger: false
    readonly property string underText: reason || description
    readonly property real rowHeight: contentItem?.item ? contentItem.item.rowHeight : implicitHeight
    Accessible.description: underText
    readonly property string shownHelp: help.length > 0 ? help
        : subMenu && typeof subMenu.help === "string" ? subMenu.help
        : action && typeof action.help === "string" ? action.help : ""
    onHoveredChanged: hovered ? StatusHelp.show(control, shownHelp) : StatusHelp.hide(control)
    onReleased: if (!subMenu && !keepsOpenNow()) StatusHelp.activating()
    onTriggered: {
        if (subMenu || keepsOpenNow())
            return
        StatusHelp.activated()
        if (holdsMenu && menu)
            menu.dismiss()
    }
    Component.onCompleted: ShellMenus.takeHoverOnlyFromMotion(control)
    Component.onDestruction: StatusHelp.hide(control)
    readonly property string shownIconRole: iconRole.length > 0 ? iconRole
        : subMenu && typeof subMenu.iconRole === "string" ? subMenu.iconRole : ""
    readonly property bool windowsStyle: ControlsStyle.name === "Windows"
    // The Windows style keeps the text colour under its faint tint, so the icon keeps its colours there.
    readonly property bool iconHighlighted: enabled && (highlighted || down) && !windowsStyle
    icon.source: shownIconRole.length === 0 ? ""
        : IconTheme.image(shownIconRole, !enabled ? IconTheme.disabled : iconHighlighted ? palette.highlightedText : IconTheme.normal,
                          !enabled ? IconTheme.disabled : iconHighlighted ? palette.highlightedText : IconTheme.accent,
                          mirrored && IconTheme.mirrors(shownIconRole))
    icon.color: "transparent" // transparent turns off Qt's icon tint
    icon.width: 16
    icon.height: 16

    indicator: Rectangle {
        objectName: "menuCheckBox"
        x: control.mirrored ? control.width - width - control.rightPadding : control.leftPadding
        y: control.topPadding + (control.availableHeight - height) / 2
        implicitWidth: 14
        implicitHeight: 14
        radius: 3
        visible: control.checkable
        readonly property bool on: control.checked && control.enabled
        color: on ? Theme.accent : Theme.field
        border.color: !control.enabled ? Theme.disabled : on && control.highlighted ? Theme.onAccent : on ? Theme.accent : Theme.control
        Item {
            objectName: "menuCheckMark"
            anchors.fill: parent
            visible: control.checked
            Rectangle {
                x: 2.5; y: 7; width: 4.5; height: 1.6; rotation: 45; antialiasing: true
                color: control.enabled ? Theme.onAccent : Theme.disabled
            }
            Rectangle {
                x: 4.6; y: 6; width: 8; height: 1.6; rotation: -50; antialiasing: true
                color: control.enabled ? Theme.onAccent : Theme.disabled
            }
        }
    }

    contentItem: Loader {
        active: control.menu !== null && control.menu.hasOpened !== false
        sourceComponent: rowVisuals
    }
    Component {
        id: rowVisuals
        Item {
            readonly property real arrowPadding: control.subMenu && control.arrow ? control.arrow.width + control.spacing : 0
            readonly property real checkGutter: control.indicator ? control.indicator.width + control.spacing : 0
            readonly property real iconGutter: control.icon.source.toString().length > 0 ? 0 : control.icon.width + control.spacing
            readonly property bool lit: control.enabled && (control.down || control.highlighted)
            readonly property color textColour: lit ? control.palette.highlightedText
                : control.danger && control.enabled ? Theme.danger : control.palette.text
            readonly property real rowHeight: Math.max(label.implicitHeight, plainText.implicitHeight, keys.implicitHeight)
            readonly property real iconRoom: control.icon.source.toString().length > 0 ? control.icon.width + control.spacing : 0
            readonly property real leadPadding: control.mirrored ? arrowPadding : checkGutter + iconGutter
            readonly property real trailPadding: control.mirrored ? checkGutter + iconGutter : arrowPadding
            readonly property real textStart: leadPadding + (control.mirrored ? 0 : iconRoom)
            readonly property real textEnd: trailPadding + (control.mirrored ? iconRoom : 0)
            implicitWidth: (control.plainLabel ? textStart + plainText.implicitWidth + textEnd : label.implicitWidth)
                + (keys.text.length > 0 ? keys.implicitWidth + 24 : 0)
            implicitHeight: rowHeight + (reasonText.visible ? reasonText.implicitHeight : 0)
            IconLabel {
                id: label
                width: parent.width - (keys.text.length > 0 ? keys.implicitWidth + 24 : 0)
                height: parent.height - (reasonText.visible ? reasonText.implicitHeight : 0)
                x: control.mirrored ? parent.width - width : 0
                leftPadding: parent.leadPadding
                rightPadding: parent.trailPadding
                spacing: control.spacing
                mirrored: control.mirrored
                display: control.display
                alignment: Qt.AlignLeft
                icon: control.icon
                text: control.plainLabel ? "" : control.text
                font: control.font
                color: parent.textColour
            }
            Text {
                id: plainText
                objectName: "menuItemPlainText"
                visible: control.plainLabel
                text: control.plainLabel ? control.text : ""
                textFormat: Text.PlainText
                x: label.x + parent.textStart
                width: Math.max(0, label.width - parent.textStart - parent.textEnd)
                anchors.verticalCenter: label.verticalCenter
                horizontalAlignment: control.mirrored ? Text.AlignRight : Text.AlignLeft
                elide: Text.ElideRight
                font: control.font
                color: parent.textColour
            }
            Text {
                id: reasonText
                objectName: "menuItemReason"
                visible: control.underText.length > 0
                text: control.underText
                textFormat: Text.PlainText
                x: control.mirrored ? parent.textEnd : parent.textStart
                width: Math.max(0, parent.width - parent.textStart - parent.textEnd)
                anchors.bottom: parent.bottom
                horizontalAlignment: control.mirrored ? Text.AlignRight : Text.AlignLeft
                wrapMode: Text.Wrap
                font.family: control.font.family
                font.pointSize: control.font.pointSize * 0.85
                color: parent.lit ? control.palette.highlightedText : Theme.muted
            }
            Text {
                id: keys
                readonly property bool detail: control.keysText.length === 0
                objectName: detail ? "menuItemDetail" : "menuItemKeys"
                text: control.columnText
                visible: text.length > 0
                x: control.mirrored ? parent.arrowPadding : parent.width - width - parent.arrowPadding
                anchors.verticalCenter: label.verticalCenter
                font.family: control.font.family
                font.pointSize: control.font.pointSize
                font.italic: detail
                color: control.enabled && (control.down || control.highlighted) ? control.palette.highlightedText : Theme.muted
            }
            // Qt's Windows style tints only a hovered or pressed item; give the keyboard's highlight that tint.
            Binding {
                when: control.windowsStyle && control.highlighted && !control.down && !control.hovered
                target: control.background
                property: "color"
                value: Color.rgba(0, 0, 0, 0.0373)
            }
        }
    }
}
