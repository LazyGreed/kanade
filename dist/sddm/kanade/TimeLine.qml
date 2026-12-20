import QtQuick 2.15

// Bold macOS/SilentSDDM hero clock: tabular numerals, optically centered colon, crisp AM/PM
// meridian suffix, and soft ambient shadow for effortless legibility over any wallpaper.
Item {
    id: time

    property string text: ""
    property string face: "sans-serif"
    property real size: 132
    property int weight: Font.DemiBold
    property color ink: "#f7f8fa"
    property real shadowOpacity: 0.26
    property color shadowColor: "#000000"
    property bool breatheColon: false

    property real base: 0

    readonly property real cap: capital.tightBoundingRect.height
    readonly property real ascent: metrics.ascent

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
                width: digitOnly ? cell : ruler.advanceWidth * 0.84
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

    // Soft legibility shadow
    Row {
        visible: time.shadowOpacity > 0.005
        x: 0
        y: Math.max(2, Math.round(time.size * 0.025))
        spacing: -Math.round(time.size * 0.02)

        Repeater {
            model: time.glyphs

            Text {
                width: modelData.width
                height: time.height
                text: modelData.ch
                color: time.shadowColor
                opacity: time.shadowOpacity * (modelData.colon ? 0.8 : 1.0)
                font.family: time.face
                font.pixelSize: time.size
                font.weight: time.weight
                textFormat: Text.PlainText
                horizontalAlignment: Text.AlignHCenter
                y: modelData.colon ? -Math.round(time.size * 0.09) : 0
            }
        }
    }

    // Crisp foreground numerals
    Row {
        id: mainRow
        spacing: -Math.round(time.size * 0.02)

        Repeater {
            model: time.glyphs

            Text {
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
                y: modelData.colon ? -Math.round(time.size * 0.09) : 0
            }
        }
    }

    QtObject {
        id: colonPulse
        property real value: 0.90
    }

    SequentialAnimation {
        running: time.breatheColon
        loops: Animation.Infinite
        NumberAnimation { target: colonPulse; property: "value"; from: 0.92; to: 0.45; duration: 1100; easing.type: Easing.InOutSine }
        NumberAnimation { target: colonPulse; property: "value"; from: 0.45; to: 0.92; duration: 1100; easing.type: Easing.InOutSine }
    }

    Text {
        visible: time.suffix !== "" && time.shadowOpacity > 0.005
        x: mainRow.width + Math.round(time.size * 0.08)
        y: time.ascent - implicitHeight + Math.max(1.5, Math.round(time.size * 0.02))
        text: time.suffix
        color: time.shadowColor
        opacity: time.shadowOpacity * 0.85
        font.family: time.face
        font.pixelSize: Math.max(14, Math.round(time.size * 0.21))
        font.weight: Font.DemiBold
        font.letterSpacing: 1.4
        textFormat: Text.PlainText
    }

    Text {
        id: suffixText
        visible: time.suffix !== ""
        x: mainRow.width + Math.round(time.size * 0.08)
        y: time.ascent - implicitHeight
        text: time.suffix
        color: time.ink
        opacity: 0.86
        font.family: time.face
        font.pixelSize: Math.max(14, Math.round(time.size * 0.21))
        font.weight: Font.DemiBold
        font.letterSpacing: 1.4
        textFormat: Text.PlainText
    }
}
