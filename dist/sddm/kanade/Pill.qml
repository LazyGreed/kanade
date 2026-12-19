import QtQuick 2.15
import "Sanitize.js" as S

// Liquid-glass pill/card surface: soft gaussian drop shadow, optional focus/alarm halo,
// translucent body, vertical specular sheen, and crisp glass rim. Works on Qt 5, Qt 6,
// hardware, and software renderers with zero external shader dependencies.
Item {
    id: pill

    property real radius: height / 2
    property color fill: "#b8161a26"
    property color rim: "#42ffffff"
    property color sheenTop: "#34ffffff"
    property color sheenBot: "#00ffffff"
    property color glowColor: "transparent"
    property real glowStrength: 0

    // Shadow geometry
    property real blur: 16
    property real drop: 6
    property real darkness: 0.28
    property int shadowSteps: 11

    readonly property var layers: S.shadow(blur, shadowSteps, darkness)

    // Soft multi-layer ambient drop shadow
    Repeater {
        model: pill.layers

        Rectangle {
            x: -modelData.grow
            y: pill.drop - modelData.grow
            width: pill.width + modelData.grow * 2
            height: pill.height + modelData.grow * 2
            radius: Math.max(0, pill.radius + modelData.grow)
            color: Qt.rgba(0, 0, 0, modelData.alpha)
        }
    }

    // Subtle outer halo glow (e.g. active password focus or wrong-password pulse)
    Rectangle {
        visible: pill.glowStrength > 0.005
        x: -3
        y: -3
        width: pill.width + 6
        height: pill.height + 6
        radius: pill.radius + 3
        color: "transparent"
        border.width: 3
        border.color: pill.glowColor
        opacity: pill.glowStrength * 0.28
    }

    Rectangle {
        visible: pill.glowStrength > 0.005
        x: -1
        y: -1
        width: pill.width + 2
        height: pill.height + 2
        radius: pill.radius + 1
        color: "transparent"
        border.width: 1.5
        border.color: pill.glowColor
        opacity: pill.glowStrength * 0.72
    }

    // Main translucent glass body
    Rectangle {
        id: body
        anchors.fill: parent
        radius: pill.radius
        color: pill.fill
        border.width: 1
        border.color: pill.rim
        clip: true

        // Liquid-glass vertical specular sheen
        Rectangle {
            anchors.fill: parent
            anchors.margins: 1
            radius: Math.max(0, pill.radius - 1)
            gradient: Gradient {
                GradientStop { position: 0.0; color: pill.sheenTop }
                GradientStop { position: 0.36; color: pill.sheenBot }
                GradientStop { position: 1.0; color: pill.sheenBot }
            }
        }

        // Top specular rim gleam
        Rectangle {
            anchors.top: parent.top
            anchors.topMargin: 1
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.max(0, parent.width - Math.min(parent.width * 0.5, pill.radius * 1.4))
            height: 1
            color: pill.sheenTop
            opacity: 0.9
        }
    }
}
