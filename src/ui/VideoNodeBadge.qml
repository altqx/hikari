pragma Translator: "HikariSub.NodeEffects"
import QtQuick
import QtQuick.Controls
import QtQuick.Templates as T
import Hikari.Ui

T.Button {
    id: badge
    objectName: "videoNodeBadge"
    required property NodeEffectsController controller
    readonly property bool canCompare: controller.videoPreview
    readonly property bool comparing: canCompare && controller.comparingSource
    readonly property bool warns: !comparing && (controller.previewKept || controller.previewBlocked.length > 0
                                                 || controller.previewResolution.width > 0)
    readonly property bool dims: !comparing && (controller.previewKept || controller.previewBlocked === "problems")
    readonly property string compareKey: {
        const key = MenuKeys.text("NODE_GRAPH_COMPARE_SOURCE", 5) || MenuKeys.text("VIDEO_COMPARE_SOURCE", 3)
        return key.replace(/(Ctrl|Shift|Alt|Meta|Win|Cmd)-/g, "$1+")
    }
    //: Tooltip on the video preview badge; %1 is the bound key, such as "\"
    readonly property string compareTip: compareKey ? qsTr("Compare with the source (%1)").arg(compareKey)
                                                    : qsTr("Compare with the source")
    flat: true
    checkable: canCompare
    enabled: canCompare
    checked: comparing
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    leftPadding: 10
    rightPadding: 10
    topPadding: 0
    bottomPadding: 0
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Theme.controlHeight
    onToggled: {
        controller.comparingSource = checked
        checked = Qt.binding(() => badge.comparing)
    }
    ToolTip.visible: (hovered || visualFocus) && canCompare
    ToolTip.text: compareTip
    Accessible.role: Accessible.Button
    Accessible.checkable: canCompare
    Accessible.checked: comparing
    Accessible.name: label.text.replace(/<[^>]*>/g, "")
    Accessible.description: canCompare ? compareTip : ""

    background: Rectangle {
        radius: height / 2
        color: Theme.raised
        border.width: 1
        border.color: Theme.line
        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            visible: badge.enabled && (badge.hovered || badge.down)
            color: badge.down ? Theme.pressed : Theme.hover
        }
        FocusRing { control: badge; radius: parent.radius + 1 }
    }

    contentItem: Row {
        id: row
        spacing: 6
        Rectangle {
            objectName: "videoNodeBadgeDot"
            anchors.verticalCenter: parent.verticalCenter
            width: 8
            height: 8
            radius: 4
            color: badge.comparing ? Theme.muted : badge.warns ? Theme.warning : Theme.accent
        }
        Label {
            id: label
            objectName: "videoNodeBadgeText"
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.RichText
            color: badge.warns ? Theme.muted : Theme.text
            readonly property string title: "<span style=\"font-weight:600\">" + qsTr("Preview") + "</span>"
            readonly property string sourceTitle: "<span style=\"font-weight:600\">" + qsTr("Source") + "</span>"
            text: badge.comparing
                  //: Over the video while comparing with the source: %1 is "Source", %2 is the line number
                  ? qsTr("%1 · line %2").arg(sourceTitle, badge.controller.sourceNumber)
                  : badge.controller.previewBlocked === "noSource"
                  //: Over the video: the node effects' preview has no source line chosen, or none at the playhead; %1 is "Preview"
                  ? qsTr("%1 · no source line here").arg(title)
                  : badge.controller.previewBlocked === "untrusted"
                  //: Over the video: the node effects' preview waits until the file's Lua is trusted; %1 is "Preview"
                  ? qsTr("%1 off until you trust this file").arg(title)
                  : badge.controller.previewBlocked === "problems"
                  //: Over the video: the graph has problems and no earlier run worked; %1 is "Preview"
                  ? qsTr("%1 · fix the problems to see it").arg(title)
                  : badge.controller.previewResolution.width > 0
                  //: Over the video: the file has no PlayRes, and Apply writes this size with the lines; %1 is "Preview", %2×%3 the size
                  ? qsTr("%1 · no script resolution · Apply sets %2×%3").arg(title, badge.controller.previewResolution.width,
                                                                          badge.controller.previewResolution.height)
                  //: Over the video: %1 is "Preview", then the node effects' preview of Line %2, %3 "not applied" or "last run that worked"
                  : qsTr("%1 · line %2 · %3").arg(title, badge.controller.sourceNumber,
                        badge.controller.previewKept ? qsTr("last run that worked") : qsTr("not applied"))
        }
    }
}
