import QtQuick
import QtQuick.Shapes
import QtQuick.Controls.Fusion as F

F.BusyIndicator {
    id: control
    implicitWidth: 32
    implicitHeight: 32
    padding: 2
    contentItem: Item {
        id: spinner
        objectName: "busySpinner"
        implicitWidth: 28
        implicitHeight: 28
        readonly property real side: Math.min(width, height)
        readonly property real weight: Math.max(1, Math.round(side / 16 * 2) / 2)
        readonly property real radius: (side - weight) / 2
        visible: control.running
        Shape {
            id: ring
            anchors.centerIn: parent
            width: spinner.side
            height: spinner.side
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: !StyleColours.themed ? control.palette.mid
                    : StyleColours.highContrast ? "transparent" : StyleColours.line
                strokeWidth: spinner.weight
                fillColor: "transparent"
                PathAngleArc {
                    centerX: spinner.side / 2
                    centerY: spinner.side / 2
                    radiusX: spinner.radius
                    radiusY: spinner.radius
                    startAngle: 0
                    sweepAngle: 360
                }
            }
            ShapePath {
                objectName: "busyArc"
                strokeColor: StyleColours.themed ? StyleColours.accent : control.palette.highlight
                strokeWidth: spinner.weight
                capStyle: ShapePath.RoundCap
                fillColor: "transparent"
                PathAngleArc {
                    centerX: spinner.side / 2
                    centerY: spinner.side / 2
                    radiusX: spinner.radius
                    radiusY: spinner.radius
                    startAngle: -90
                    sweepAngle: 90
                }
            }
            RotationAnimator on rotation {
                running: control.running && spinner.visible
                from: 0
                to: 360
                duration: 1200
                loops: Animation.Infinite
            }
        }
    }
}
