import QtQuick 2.15

// User portrait with a luminous liquid-glass double-ring bezel, soft drop shadow,
// smooth high-DPI circular crop, and a refined monogram disc fallback.
Item {
    id: avatar

    // image urls to try in order; the first that loads is drawn
    property var sources: []
    property string initial: ""
    property string face: "sans-serif"
    property color fill: "#b8161a26"
    property color rim: "#42ffffff"
    property color accent: "#60a5fa"
    property color sheenTop: "#34ffffff"
    property color sheenBot: "#00ffffff"
    property color ink: "#f4f6fb"
    property bool hovered: false

    // the first source whose image has loaded, or -1
    readonly property int chosen: first.status === Image.Ready ? 0 : (second.status === Image.Ready ? 1 : -1)

    width: 84
    height: 84

    // Subtle outer ambient halo ring
    Rectangle {
        x: -5
        y: -5
        width: avatar.width + 10
        height: avatar.height + 10
        radius: width / 2
        color: "transparent"
        border.width: 1.5
        border.color: avatar.hovered ? avatar.accent : avatar.rim
        opacity: avatar.hovered ? 0.65 : 0.35
    }

    // Soft glass disc & shadow base (always provides elevation shadow even when photo is loaded)
    Pill {
        anchors.fill: parent
        fill: avatar.fill
        rim: avatar.rim
        sheenTop: avatar.sheenTop
        sheenBot: avatar.sheenBot
        glowColor: avatar.accent
        glowStrength: avatar.hovered ? 0.85 : 0.18
        radius: width / 2
        blur: 18
        drop: 6
        darkness: 0.34
    }

    // Monogram initial when no portrait is loaded
    Line {
        visible: avatar.chosen < 0
        text: avatar.initial
        face: avatar.face
        ink: avatar.ink
        size: Math.round(avatar.height * 0.40)
        weight: Font.Medium
        x: (avatar.width - width) / 2
        base: avatar.height / 2 + cap / 2
    }

    // read for status and pixels only, never shown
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
        // drawn at four times the size and shown at a quarter, so the cut edge is smooth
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
            var inset = 6
            var r = size / 2 - inset
            var cover = (r * 2) / Math.min(w, h)
            ctx.save()
            ctx.beginPath()
            ctx.arc(size / 2, size / 2, r, 0, Math.PI * 2, true)
            ctx.closePath()
            ctx.clip()
            ctx.drawImage(source, (size - w * cover) / 2, (size - h * cover) / 2, w * cover, h * cover)
            ctx.restore()
        }

        onVisibleChanged: requestPaint()
    }

    // Crisp inner glass rim over the portrait
    Rectangle {
        visible: avatar.chosen >= 0
        anchors.fill: parent
        radius: width / 2
        color: "transparent"
        border.width: 1.5
        border.color: avatar.rim
    }

    onChosenChanged: canvas.requestPaint()
}
