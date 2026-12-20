import QtQuick 2.15

// Clean macOS-style circular avatar: crisp photo crop or frosted monogram disc with a single
// razor-thin translucent rim and soft elevation shadow.
Item {
    id: avatar

    property var sources: []
    property string initial: ""
    property string face: "sans-serif"
    property color fill: "#24ffffff"
    property color rim: "#42ffffff"
    property color ink: "#f7f8fa"
    property Item backdropSource: null
    property bool hovered: false

    readonly property int chosen: first.status === Image.Ready ? 0 : (second.status === Image.Ready ? 1 : -1)

    width: 68
    height: 68

    Pill {
        anchors.fill: parent
        fill: avatar.fill
        rim: avatar.hovered ? avatar.ink : avatar.rim
        backdropSource: avatar.backdropSource
        radius: width / 2
        blur: 14
        drop: 4
        darkness: 0.24
    }

    Line {
        visible: avatar.chosen < 0
        text: avatar.initial
        face: avatar.face
        ink: avatar.ink
        size: Math.round(avatar.height * 0.42)
        weight: Font.Medium
        x: (avatar.width - width) / 2
        base: avatar.height / 2 + cap / 2
    }

    Image {
        id: first
        visible: false
        asynchronous: true
        source: avatar.sources.length > 0 ? avatar.sources[0] : ""
        onStatusChanged: canvas.requestPaint()
    }

    Image {
        id: second
        visible: false
        asynchronous: true
        source: avatar.sources.length > 1 ? avatar.sources[1] : ""
        onStatusChanged: canvas.requestPaint()
    }

    Canvas {
        id: canvas
        width: avatar.width * 4
        height: avatar.height * 4
        scale: 0.25
        transformOrigin: Item.TopLeft
        visible: avatar.chosen >= 0
        renderTarget: Canvas.Image
        canvasSize: Qt.size(width, height)
        smooth: true

        onPaint: {
            var ctx = getContext("2d")
            var size = avatar.width * 4
            ctx.reset()
            ctx.clearRect(0, 0, size, size)
            var source = avatar.chosen === 0 ? first : (avatar.chosen === 1 ? second : null)
            if (source === null)
                return
            var w = source.implicitWidth
            var h = source.implicitHeight
            if (w <= 0 || h <= 0)
                return
            var cover = size / Math.min(w, h)
            ctx.save()
            ctx.beginPath()
            ctx.arc(size / 2, size / 2, size / 2 - 4, 0, Math.PI * 2, true)
            ctx.closePath()
            ctx.clip()
            ctx.drawImage(source, (size - w * cover) / 2, (size - h * cover) / 2, w * cover, h * cover)
            ctx.restore()
        }

        onVisibleChanged: requestPaint()
    }

    Rectangle {
        visible: avatar.chosen >= 0
        anchors.fill: parent
        radius: width / 2
        color: "transparent"
        border.width: 1.5
        border.color: avatar.hovered ? avatar.ink : avatar.rim
    }

    onChosenChanged: canvas.requestPaint()
}
