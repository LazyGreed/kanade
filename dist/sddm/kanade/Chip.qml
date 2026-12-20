import QtQuick 2.15

Item {
    id: chip

    property string label: ""
    property string icon: ""
    property real iconSize: 13
    property real gap: 5
    property string face: "sans-serif"
    property color ink: "#f4f4f5"
    property color muted: "#9aa0ae"
    property color alarm: "#fb7185"
    property bool light: false
    property bool focused: false
    property bool armed: false
    property bool active: true
    property Item backdropSource: null

    signal activated()

    readonly property bool hovered: area.containsMouse && chip.active
    readonly property color told: armed ? alarm : (hovered || focused ? ink : muted)
    readonly property real rowHeight: Math.max(words.implicitHeight, icon !== "" ? iconSize : 0)

    implicitWidth: words.implicitWidth + (icon !== "" ? iconSize + gap : 0) + 16
    width: implicitWidth
    height: 28

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: chip.armed
            ? Qt.rgba(chip.alarm.r, chip.alarm.g, chip.alarm.b, 0.16)
            : (chip.hovered || chip.focused
                ? (chip.light ? Qt.rgba(0, 0, 0, 0.08) : "#20232e")
                : "transparent")
        border.width: chip.armed || chip.focused ? 1 : 0
        border.color: chip.armed ? chip.alarm : "#3b4052"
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
                font.pixelSize: 12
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
