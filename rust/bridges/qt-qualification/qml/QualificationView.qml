import QtQuick
import Hikari.QtQualification

Item {
    id: root

    property alias counter: counter
    property alias rows: rows
    property alias list: list
    property int lastPrevious: -1

    function addTwice(step: int): int {
        counter.add(step)
        counter.add(step)
        return counter.count
    }

    function appendRow(label: string): int {
        rows.append(label)
        return rows.rowCount()
    }

    width: 200
    height: 200

    Counter {
        id: counter
        onStepped: previous => root.lastPrevious = previous
    }

    Rows {
        id: rows
    }

    ListView {
        id: list
        anchors.fill: parent
        model: rows
        delegate: Text {
            required property string label
            text: label
        }
    }
}
