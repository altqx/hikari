import QtQuick
import QtTest
import Hikari.QtQualification

TestCase {
    name: "QtQualification"

    QualificationView {
        id: view
    }

    function test_aCompiledFunctionCallsTheRustInvokable() {
        const before = view.counter.count
        compare(view.addTwice(3), before + 6)
        compare(view.lastPrevious, before + 3)
    }

    function test_rowsAppendedInRustReachTheListView() {
        compare(view.appendRow("first"), 1)
        compare(view.appendRow("second"), 2)
        view.list.forceLayout()
        compare(view.list.count, 2)
        compare(view.list.itemAtIndex(1).text, "second")
    }

    function test_qmlCreatesTheRustObject() {
        const counter = Qt.createQmlObject("import Hikari.QtQualification; Counter { count: 4 }", view)
        counter.add(1)
        compare(counter.count, 5)
        counter.destroy()
    }
}
