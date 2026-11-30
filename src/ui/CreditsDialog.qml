pragma ComponentBehavior: Bound
pragma Translator: "HikariSub.MainWindow"
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui

DialogWindow {
    id: credits
    objectName: "creditsDialog"
    required property var app
    dialogId: "credits"
    title: qsTr("Credits")
    defaultButton: ok

    readonly property var components: {
        const all = [
            ["Qt", "The Qt Company Ltd. and other contributors", "LGPL 3"],
            ["KDDockWidgets", "Klarälvdalens Datakonsult AB (KDAB)", "GPL 2 or 3"],
            ["FFmpeg", "The FFmpeg developers", "LGPL 2.1 or later"],
            ["dav1d", "VideoLAN and dav1d authors", "BSD 2-Clause"],
            ["FFMS2", "Fredrik Mellbin and contributors", "MIT"],
            ["libass", "libass contributors", "ISC"],
            ["FreeType", "David Turner, Robert Wilhelm, Werner Lemberg and others", "FreeType License"],
            ["FriBidi", "FriBidi contributors", "LGPL 2.1 or later"],
            ["HarfBuzz", "HarfBuzz contributors", "MIT"],
            ["LuaJIT", "Mike Pall", "MIT"],
            ["Boost", "Boost contributors", "Boost Software License 1.0"],
            ["ICU", "Unicode, Inc. and others", "Unicode License"],
            ["Hunspell", "László Németh and others", "MPL 1.1, GPL 2 or LGPL 2.1"],
            ["PortAudio", "Ross Bencina, Phil Burk and contributors", "MIT"],
            ["SoundTouch", "Olli Parviainen", "LGPL 2.1 or later"],
            ["curl", "Daniel Stenberg and contributors", "curl License"],
            ["libsodium", "Frank Denis", "ISC"],
            ["PCRE2", "University of Cambridge and others", "BSD 3-Clause"],
            ["uchardet", "uchardet contributors", "MPL 1.1, GPL 2 or LGPL 2.1"],
            ["Harper", "Automattic and Harper contributors", "Apache 2.0"],
            ["YTSubConverter", "arcusmaximus", "MIT"],
            ["BezierToText", "an eer? and Bakura", qsTr("No licence stated")],
            ["Clipper2", "Angus Johnson", "Boost Software License 1.0"],
            ["ILL clipper2 wrapper", "Alen and Ruan Dias", "MIT"],
            ["en_US Hunspell dictionary", "Kevin Atkinson, Geoff Kuenning and others", "LGPL and BSD"],
            ["sjp.pl Polish dictionary", "sjp.pl contributors", "GPL 2, LGPL 2.1, MPL 1.1, Apache 2.0 or CC BY 4.0"],
            ["th_TH Hunspell dictionary", "NECTEC (LEXiTRON) and libthai contributors", "LGPL"],
            ["hunspell-dict-ko", "Changwoo Ryu, hunspell-dict-ko contributors and the National Institute of Korean Language", "GPL 3 or later"],
            ["ThamiZha! Solthiruthi", "Ve. Elanjelian and the ThamiZha! team", "MPL 1.1"],
            ["Sprite Fright", "Blender Foundation | studio.blender.org", "CC BY 4.0"],
        ]
        if (app.includesCsri)
            all.push(["CSRI", "David Lamparter", "BSD"])
        if (app.includesVsfilter)
            all.push(["VSFilter", "Gabest and contributors", "GPL 2 or later"])
        return all
    }
    readonly property var sources: [
        ["Aegisub", "Aegisub contributors", "BSD 3-Clause and ISC"],
        ["Aegisub, arch1t3cht's fork", "arch1t3cht and Aegisub contributors", "BSD 3-Clause and ISC"],
        ["Align to video, from arch1t3cht's fork", "2019 Charlie Jiang", "BSD 3-Clause"],
        ["arch1t3cht's Aegisub scripts", "arch1t3cht", "MIT"],
        ["karaOK", "logarithm", "BSD 3-Clause"],
        ["ln.kara, from karaOK", "logarithm and petzku", qsTr("No licence stated")]
    ]

    component CreditRow: Item {
        id: entry
        required property var modelData
        required property font noteFont
        implicitHeight: row.implicitHeight
        Accessible.role: Accessible.ListItem
        Accessible.name: entry.modelData[0] + ", © " + entry.modelData[1] + ", " + entry.modelData[2]
        RowLayout {
            id: row
            x: 10
            width: parent.width - 24
            spacing: 10
            Label {
                id: creditName
                objectName: "creditName"
                text: entry.modelData[0]
                wrapMode: Text.Wrap
                topPadding: 2
                bottomPadding: 4
                Layout.preferredWidth: 104
                Layout.preferredHeight: creditName.contentHeight + creditName.topPadding + creditName.bottomPadding
                Layout.alignment: Qt.AlignTop
            }
            ColumnLayout {
                spacing: 0
                Layout.fillWidth: true
                Label {
                    objectName: "creditCopyright"
                    text: "© " + entry.modelData[1]
                    color: Theme.muted
                    wrapMode: Text.WordWrap
                    topPadding: 2
                    Layout.fillWidth: true
                }
                Label {
                    text: entry.modelData[2]
                    color: Theme.muted
                    font: entry.noteFont
                    bottomPadding: 4
                    Layout.fillWidth: true
                }
            }
        }
    }
    component SectionLabel: Label {
        color: Theme.muted
    }
    component Person: RowLayout {
        id: person
        required property string name
        required property string role
        spacing: 12
        Label { text: person.name; font.weight: Font.DemiBold; Layout.preferredWidth: 110 }
        Label { text: person.role; color: Theme.muted; wrapMode: Text.WordWrap; Layout.fillWidth: true }
    }

    ColumnLayout {
        spacing: 6
        Layout.preferredWidth: 492
        SectionLabel { text: qsTr("Development"); font: credits.fontAt(11, Font.DemiBold); Layout.topMargin: 6 }
        Person { objectName: "creditsDevelopment"; name: "altqx"; role: qsTr("Design and development"); Layout.fillWidth: true }
        Person { objectName: "creditsThaiSupport"; name: "Jibrill"; role: qsTr("Thai support for automation scripts"); Layout.fillWidth: true }
        SectionLabel { text: qsTr("Translation"); font: credits.fontAt(11, Font.DemiBold); Layout.topMargin: 12 }
        Person { objectName: "creditsTranslation"; name: "altqx"; role: qsTr("Korean, Polish, Tamil and Thai"); Layout.fillWidth: true }
        SectionLabel { text: qsTr("Built with"); font: credits.fontAt(11, Font.DemiBold); Layout.topMargin: 12 }
        Rectangle {
            color: Theme.field
            border.width: 1
            border.color: list.activeFocus ? Theme.focus : Theme.line
            Layout.fillWidth: true
            Layout.preferredHeight: 250
            ListView {
                id: list
                objectName: "creditsComponents"
                anchors.fill: parent
                anchors.margins: 1
                clip: true
                topMargin: 6
                bottomMargin: 6
                model: credits.components
                activeFocusOnTab: true
                keyNavigationEnabled: true
                Accessible.role: Accessible.List
                Accessible.name: qsTr("Built with")
                ScrollBar.vertical: ScrollBar { policy: list.contentHeight > list.height ? ScrollBar.AlwaysOn : ScrollBar.AsNeeded }
                delegate: CreditRow { width: ListView.view.width; noteFont: credits.fontAt(11) }
            }
        }
        SectionLabel { text: qsTr("File formats and ideas from"); font: credits.fontAt(11, Font.DemiBold); Layout.topMargin: 12 }
        Rectangle {
            color: Theme.field
            border.width: 1
            border.color: Theme.line
            Layout.fillWidth: true
            Layout.preferredHeight: sourceRows.implicitHeight + 14
            Column {
                id: sourceRows
                objectName: "creditsSources"
                y: 7
                width: parent.width
                Accessible.role: Accessible.List
                Accessible.name: qsTr("File formats and ideas from")
                Repeater {
                    model: credits.sources
                    CreditRow { width: sourceRows.width; noteFont: credits.fontAt(11) }
                }
            }
        }
    }

    buttons: [
        PrimaryButton {
            id: ok
            objectName: "creditsOk"
            text: qsTr("OK")
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            onClicked: credits.accept()
        }
    ]
}
