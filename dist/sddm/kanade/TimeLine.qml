import QtQuick 2.15

// Sculpted hero clock: tabular digits so minutes never jitter, crisp AM/PM suffix in 12-hour mode,
// and subtle layered legibility shadow so numerals float cleanly over any wallpaper.
Item {
    id: time

    property string text: ""
    property string face: "sans-serif"
    property real size: 120
    property int weight: Font.Light
    property color ink: "#f4f6fb"
    property real shadowOpacity: 0.32
    property color shadowColor: "#000000"
    property bool breatheColon: false

    // the baseline, in the parent's coordinates
    property real base: 0

    // the font's capital height, to place the baseline by
    readonly property real cap: capital.tightBoundingRect.height
    readonly property real ascent: metrics.ascent

    // set by `remeasure`, not bound: measuring writes the ruler it reads
    property var glyphs: []
    property string suffix: ""

    width: mainRow.width + (suffix !== "" ? suffixText.implicitWidth + Math.round(size * 0.08) : 0)
    height: metrics.ascent + metrics.descent
    y: base - metrics.ascent

    function remeasure() {
        var core = text
        var tail = ""
        var sp = text.indexOf(" ")
        if (sp > 0) {
            core = text.slice(0, sp)
            tail = text.slice(sp + 1)
        }
        suffix = tail

        var cell = 0
        for (var digit = 0; digit < 10; digit++) {
            ruler.text = String(digit)
            cell = Math.max(cell, ruler.advanceWidth)
        }
        var out = []
        for (var i = 0; i < core.length; i++) {
            var ch = core.charAt(i)
            ruler.text = ch
            var digitOnly = ch >= "0" && ch <= "9"
            out.push({
                ch: ch,
                colon: ch === ":",
                width: digitOnly ? cell : ruler.advanceWidth * 0.88
            })
        }
        glyphs = out
    }

    onTextChanged: remeasure()
    onFaceChanged: remeasure()
    onSizeChanged: remeasure()
    onWeightChanged: remeasure()
    Component.onCompleted: remeasure()

    FontMetrics {
        id: metrics
        font.family: time.face
        font.pixelSize: time.size
        font.weight: time.weight
    }

    TextMetrics {
        id: capital
        font.family: time.face
        font.pixelSize: time.size
        font.weight: time.weight
        text: "H"
    }

    TextMetrics {
        id: ruler
        font.family: time.face
        font.pixelSize: time.size
        font.weight: time.weight
    }

    // Subtle soft shadow pass
    Row {
        id: shadowRow
        visible: time.shadowOpacity > 0.005
        x: 0
        y: Math.max(2, Math.round(time.size * 0.032))
        spacing: -Math.round(time.size * 0.015)

        Repeater {
            model: time.glyphs

            Text {
                width: modelData.width
                height: time.height
                text: modelData.ch
                color: time.shadowColor
                opacity: time.shadowOpacity * (modelData.colon ? 0.7 : 1.0)
                font.family: time.face
                font.pixelSize: time.size
                font.weight: time.weight
                textFormat: Text.PlainText
                horizontalAlignment: Text.AlignHCenter
                y: modelData.colon ? -Math.round(time.size * 0.06) : 0
            }
        }
    }

    // Crisp foreground numerals
    Row {
        id: mainRow
        spacing: -Math.round(time.size * 0.015)

        Repeater {
            model: time.glyphs

            Text {
                id: digitText
                width: modelData.width
                height: time.height
                text: modelData.ch
                color: time.ink
                opacity: modelData.colon ? colonPulse.value : 1.0
                font.family: time.face
                font.pixelSize: time.size
                font.weight: time.weight
                textFormat: Text.PlainText
                horizontalAlignment: Text.AlignHCenter
                y: modelData.colon ? -Math.round(time.size * 0.06) : 0
            }
        }
    }

    QtObject {
        id: colonPulse
        property real value: 0.82
    }

    SequentialAnimation {
        running: time.breatheColon
        loops: Animation.Infinite
        NumberAnimation { target: colonPulse; property: "value"; from: 0.88; to: 0.36; duration: 1100; easing.type: Easing.InOutSine }
        NumberAnimation { target: colonPulse; property: "value"; from: 0.36; to: 0.88; duration: 1100; easing.type: Easing.InOutSine }
    }

    // Refined AM/PM meridian indicator for 12-hour mode
    Text {
        visible: time.suffix !== "" && time.shadowOpacity > 0.005
        x: mainRow.width + Math.round(time.size * 0.08)
        y: time.ascent - implicitHeight + Math.max(1.5, Math.round(time.size * 0.02))
        text: time.suffix
        color: time.shadowColor
        opacity: time.shadowOpacity * 0.85
        font.family: time.face
        font.pixelSize: Math.max(14, Math.round(time.size * 0.22))
        font.weight: Font.Medium
        font.letterSpacing: 1.5
        textFormat: Text.PlainText
    }

    Text {
        id: suffixText
        visible: time.suffix !== ""
        x: mainRow.width + Math.round(time.size * 0.08)
        y: time.ascent - implicitHeight
        text: time.suffix
        color: time.ink
        opacity: 0.82
        font.family: time.face
        font.pixelSize: Math.max(14, Math.round(time.size * 0.22))
        font.weight: Font.Medium
        font.letterSpacing: 1.5
        textFormat: Text.PlainText
    }
}
