import QtQuick 2.15

// Crisp architectural matte surface: clean solid inset plate, sharp 1px hairline border,
// zero glassmorphism, zero fake blur, zero glossy gradients.
Item {
    id: pill

    property real radius: 8
    property color fill: "#181a22"
    property color rim: "#2d313e"
    property color focusRim: "#f4f4f5"
    property Item backdropSource: null
    property bool focused: false

    // Compatibility props kept for callers
    property real blur: 0
    property real drop: 0
    property real darkness: 0
    property int shadowSteps: 0

    Rectangle {
        anchors.fill: parent
        radius: pill.radius
        color: pill.fill
        border.width: 1
        border.color: pill.focused ? pill.focusRim : pill.rim

        Behavior on border.color {
            ColorAnimation { duration: 120; easing.type: Easing.OutCubic }
        }
    }
}
