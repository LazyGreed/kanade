import QtQuick 2.15

// Interactive control chip inside the floating liquid-glass dock.
Item {
    id: chip

    property string label: ""
    property string icon: ""
    property real iconSize: 13.5
    property real gap: 6
    property string face: "sans-serif"
    property color ink: "#f4f6fb"
    property color muted: "#b8c0ce"
    property color alarm: "#ff7b72"
    property color accent: "#60a5fa"
    property bool light: false
    property bool still: false

    // the keyboard is on it, and it asks to be pressed again
    property bool focused: false
    property bool armed: false

    // a chip that only tells (one session, say) takes no press
    property bool active: true

    signal activated()

    readonly property bool hovered: area.containsMouse && chip.active
    readonly property color told: armed ? alarm : (hovered || focused ? ink : muted)
    readonly property real rowHeight: Math.max(words.implicitHeight, icon !== "" ? iconSize : 0)

    implicitWidth: words.implicitWidth + (icon !== "" ? iconSize + gap : 0) + 24
    width: implicitWidth
    height: 30

    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: chip.armed
            ? Qt.rgba(chip.alarm.r, chip.alarm.g, chip.alarm.b, 0.22)
            : (chip.hovered
                ? (chip.light ? Qt.rgba(0, 0, 0, 0.08) : Qt.rgba(1, 1, 1, 0.14))
                : (chip.focused
                    ? Qt.rgba(chip.accent.r, chip.accent.g, chip.accent.b, 0.18)
                    : "transparent"))
        border.width: chip.armed || chip.focused ? 1 : 0
        border.color: chip.armed ? chip.alarm : chip.accent
    }

    Row {
        id: content
        anchors.centerIn: parent
        spacing: chip.gap
        height: chip.rowHeight

        Item {
            visible: chip.icon !== ""
            width: chip.iconSize
            height: content.height

            Glyph {
                anchors.verticalCenter: parent.verticalCenter
                width: chip.iconSize
                height: chip.iconSize
                name: chip.icon
                size: chip.iconSize
                ink: chip.told
            }
        }

        Item {
            width: words.implicitWidth
            height: content.height

            Text {
                id: words
                anchors.verticalCenter: parent.verticalCenter
                text: chip.label
                color: chip.told
                font.family: chip.face
                font.pixelSize: 13
                font.weight: Font.Medium
                textFormat: Text.PlainText
            }
        }
    }

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        enabled: chip.active
        cursorShape: Qt.PointingHandCursor
        onClicked: chip.activated()
    }
}
