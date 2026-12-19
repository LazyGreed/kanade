import QtQuick 2.15

// One line of text, set by its baseline, with optional soft drop shadow for legibility over wallpapers.
Item {
    id: line

    property alias text: label.text
    property real size: 14
    property int weight: Font.Normal
    property real letterSpacing: 0
    property string face: "sans-serif"
    property color ink: "#f2f2f7"
    property real shadowOpacity: 0
    property color shadowColor: "#000000"
    property real shadowOffsetY: 1.5

    // where the baseline falls, in the parent's coordinates
    property real base: 0

    // the widest the line gets before it is cut with an ellipsis
    property real maxWidth: 100000

    // the font's ascender and descender, and the height of its capitals
    readonly property real ascent: metrics.ascent
    readonly property real descent: metrics.descent
    readonly property real cap: capital.tightBoundingRect.height

    baselineOffset: label.baselineOffset

    implicitWidth: Math.min(label.implicitWidth, maxWidth)
    implicitHeight: label.implicitHeight
    width: implicitWidth
    height: implicitHeight
    y: base - label.baselineOffset

    Text {
        visible: line.shadowOpacity > 0.005
        x: 0
        y: line.shadowOffsetY
        width: line.width
        text: label.text
        color: line.shadowColor
        opacity: line.shadowOpacity
        font: label.font
        textFormat: Text.PlainText
        wrapMode: Text.NoWrap
        elide: Text.ElideRight
    }

    Text {
        id: label
        width: line.width
        color: line.ink
        font.family: line.face
        font.pixelSize: line.size
        font.weight: line.weight
        font.letterSpacing: line.letterSpacing
        textFormat: Text.PlainText
        wrapMode: Text.NoWrap
        elide: Text.ElideRight
    }

    FontMetrics {
        id: metrics
        font.family: line.face
        font.pixelSize: line.size
        font.weight: line.weight
    }

    TextMetrics {
        id: capital
        font.family: line.face
        font.pixelSize: line.size
        font.weight: line.weight
        text: "H"
    }
}
