import QtQuick 2.15
import "Sanitize.js" as S

// Clean macOS/SilentSDDM frosted pill: real-time Qt6 MultiEffect backdrop blur when hardware
// rendering is active, falling back cleanly to translucent glass on Qt5/software renderers.
// Zero glossy top-gradient sheen—pure flat frost, crisp 1px rim, and subtle elevation shadow.
Item {
    id: pill

    property real radius: height / 2
    property color fill: "#24ffffff"
    property color rim: "#38ffffff"
    property Item backdropSource: null

    // Soft elevation shadow
    property real blur: 14
    property real drop: 4
    property real darkness: 0.20
    property int shadowSteps: 9

    readonly property var layers: S.shadow(blur, shadowSteps, darkness)
    readonly property bool hardwareQt6: typeof Qt.color === "function"
        && GraphicsInfo.api !== GraphicsInfo.Software
        && GraphicsInfo.api !== GraphicsInfo.Unknown

    // Soft ambient drop shadow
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

    // Live frosted backdrop blur slot (populated dynamically on Qt6 hardware only)
    Item {
        id: blurHost
        anchors.fill: parent
        visible: pill.hardwareQt6 && pill.backdropSource !== null
        property var blurItem: null

        function ensureBlur() {
            if (!pill.hardwareQt6 || pill.backdropSource === null || blurItem !== null)
                return
            try {
                blurItem = Qt.createQmlObject(
                    'import QtQuick; import QtQuick.Effects;\n' +
                    'Item {\n' +
                    '  anchors.fill: parent\n' +
                    '  ShaderEffectSource {\n' +
                    '    id: crop\n' +
                    '    anchors.fill: parent\n' +
                    '    sourceItem: pill.backdropSource\n' +
                    '    sourceRect: {\n' +
                    '      if (!pill.backdropSource) return Qt.rect(0, 0, 0, 0);\n' +
                    '      var p = pill.mapToItem(pill.backdropSource, 0, 0);\n' +
                    '      return Qt.rect(p.x, p.y, pill.width, pill.height);\n' +
                    '    }\n' +
                    '    visible: false\n' +
                    '  }\n' +
                    '  Rectangle {\n' +
                    '    id: maskShape\n' +
                    '    anchors.fill: parent\n' +
                    '    radius: pill.radius\n' +
                    '    visible: false\n' +
                    '    layer.enabled: true\n' +
                    '  }\n' +
                    '  MultiEffect {\n' +
                    '    anchors.fill: parent\n' +
                    '    source: crop\n' +
                    '    blurEnabled: true\n' +
                    '    blur: 0.75\n' +
                    '    blurMax: 48\n' +
                    '    saturation: 0.2\n' +
                    '    maskEnabled: true\n' +
                    '    maskSource: maskShape\n' +
                    '  }\n' +
                    '}',
                    blurHost,
                    "FrostedBlur"
                )
            } catch (e) {
                blurItem = null
            }
        }

        Component.onCompleted: ensureBlur()
        Connections {
            target: pill
            function onBackdropSourceChanged() { blurHost.ensureBlur() }
            function onHardwareQt6Changed() { blurHost.ensureBlur() }
        }
    }

    // Crisp flat translucent glass tint + hairline border
    Rectangle {
        anchors.fill: parent
        radius: pill.radius
        color: pill.fill
        border.width: 1
        border.color: pill.rim
    }
}
