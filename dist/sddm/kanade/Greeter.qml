import QtQuick 2.15
import QtQuick.Window 2.15
import "Sanitize.js" as S

/*
 * Kanade's clean SilentSDDM / macOS-inspired login screen: unobstructed wallpaper with whisper
 * edge feathering (or a restrained studio gradient when no wallpaper is set), bold sculpted hero
 * clock at the top, bare floating avatar + name + real-time frosted-glass password pill near the
 * lower third (zero card box, zero glossy sheen), and quiet borderless controls at the foot.
 */
Item {
    id: root

    property var host: null
    property bool still: false
    property string phase: ""
    property real shakeSince: 0.5
    property int ring: 0
    property string armed: ""
    property alias password: entry.text
    property int userIndex: 0
    property int sessionIndex: 0

    // ---- host contract
    readonly property var cfg: (host && host.options) ? host.options : ({})
    readonly property var users: (host && host.users && host.users.length) ? host.users : []
    readonly property var sessions: (host && host.sessions && host.sessions.length) ? host.sessions : []
    readonly property var layouts: (host && host.layouts && host.layouts.length) ? host.layouts : []
    readonly property int layoutIndex: (layouts.length > 0 && host) ? Math.max(0, Math.min(layouts.length - 1, Math.floor(Number(host.layoutIndex) || 0))) : 0
    readonly property string layoutName: layouts.length > 1 ? String(layouts[layoutIndex]) : ""
    readonly property bool caps: host ? host.capsLock === true : false
    readonly property string info: (host && typeof host.info === "string") ? host.info : ""
    readonly property bool canSuspend: host ? host.canSuspend === true : false
    readonly property bool canReboot: host ? host.canReboot === true : false
    readonly property bool canPowerOff: host ? host.canPowerOff === true : false

    // ---- sanitized config
    readonly property real ui: S.num(cfg.scale, 1, 0.5, 4)
    readonly property real shade: S.num(cfg.shade, 0.33, 0, 1)
    readonly property bool clock24: S.bool(cfg.clock24, true)
    readonly property var colors: S.palette(cfg.finish, cfg.tone)
    readonly property string surface: S.hex(cfg.surface, colors.surface)
    readonly property string backdropPath: S.backdrop(cfg.backdrop)
    readonly property string facePath: S.path(cfg.face)

    readonly property var installed: (typeof Qt.fontFamilies === "function") ? Qt.fontFamilies() : null
    readonly property string chosen: S.family(cfg.font)
    readonly property string face: installed ? S.pick([chosen, "Inter"], installed, "sans-serif") : (chosen !== "" ? chosen : "Inter")
    readonly property string display: installed ? S.pick([chosen, "Inter Display", "Inter"], installed, "sans-serif") : (chosen !== "" ? chosen : "Inter Display")

    readonly property bool pictured: backdrop.status === Image.Ready
    readonly property color text: colors.text
    readonly property color muted: colors.muted
    readonly property color critical: colors.critical
    readonly property color accent: colors.accent

    readonly property bool busy: phase === "checking"

    readonly property var user: (users.length > 0 && userIndex >= 0 && userIndex < users.length && !manual) ? users[userIndex] : null
    readonly property string userName: manual ? manualUser.text : (user ? String(user.name || "") : "")
    readonly property string shown: manual ? manualUser.text : (user ? String(user.realName || user.name || "") : "")
    readonly property string sessionName: (sessionIndex >= 0 && sessionIndex < sessions.length) ? String(sessions[sessionIndex]) : ""

    property bool manualEntry: false
    readonly property bool manual: manualEntry || users.length === 0

    property date now: new Date()
    property real intro: still ? 1.0 : 0.0

    // ---- responsive layout in logical pixels
    readonly property real viewWidth: width / ui
    readonly property real viewHeight: height / ui
    readonly property real middle: viewWidth / 2
    readonly property bool compact: viewHeight < 450

    readonly property real fieldWidth: Math.min(264, Math.max(200, viewWidth - 48))
    readonly property real fieldHeight: compact ? 36 : 40
    readonly property real statusHeight: 20
    readonly property real avatarSize: compact ? Math.max(44, Math.round(64 * viewHeight / 450)) : 68
    readonly property real gapAvatarName: compact ? 8 : 12
    readonly property real gapNameField: compact ? 10 : 14
    readonly property real gapFieldStatus: compact ? 6 : 10
    readonly property real dot: 3.5
    readonly property real pitch: 11
    readonly property real inset: 18
    readonly property real submitReserve: 34
    readonly property real shakeAmplitude: 12

    readonly property real dateBaseline: (compact ? viewHeight * 0.04 : viewHeight * 0.11) + dateLine.ascent
    readonly property real nameRowHeight: Math.max(nameLine.ascent + nameLine.descent, compact ? 18 : 22)
    readonly property real footerTop: viewHeight - (compact ? 36 : 48)
    readonly property real statusTop: footerTop - (compact ? 10 : 28) - statusHeight
    readonly property real fieldTop: statusTop - gapFieldStatus - fieldHeight
    readonly property real nameTop: fieldTop - gapNameField - nameRowHeight
    readonly property real avatarTop: Math.max(timeLine.y + timeLine.height + (compact ? 10 : 20),
                                               nameTop - gapAvatarName - avatarSize)

    readonly property real shaken: {
        var t = shakeSince / 0.5
        if (t >= 1 || t < 0)
            return 0
        return shakeAmplitude * Math.sin(t * 3.5 * 2 * Math.PI) * (1 - t) * (1 - t)
    }

    readonly property var chips: {
        var list = []
        if (users.length >= 1)
            list.push({ key: "user", label: manual ? "Back to list" : "Other user", icon: "user", active: true })
        if (sessions.length > 0)
            list.push({ key: "session", label: sessionName, icon: "session", active: sessions.length > 1 })
        if (layouts.length > 1)
            list.push({ key: "layout", label: "Keyboard " + layoutName, icon: "keyboard", active: true })
        if (canSuspend)
            list.push({ key: "suspend", label: "Sleep", icon: "sleep", active: true })
        if (canReboot)
            list.push({ key: "reboot", label: armed === "reboot" ? "Confirm restart" : "Restart", icon: "restart", active: true })
        if (canPowerOff)
            list.push({ key: "poweroff", label: armed === "poweroff" ? "Confirm power off" : "Power Off", icon: "power", active: true })
        return list
    }

    readonly property int dots: S.fit(entry.text.length, fieldWidth, inset, dot, pitch,
                                      submitReserve + (caps ? 22 : 0) + (layouts.length > 1 ? 32 : 0))

    function pick(wanted) {
        var found = -1
        for (var i = 0; i < users.length; i++)
            if (users[i].name === wanted)
                found = i
        return found
    }

    property bool picked: false

    function pickUser() {
        var first = host ? Math.floor(Number(host.defaultUser)) : 0
        userIndex = (isFinite(first) && first >= 0 && first < users.length) ? first : 0
    }

    function pickSession() {
        sessionIndex = S.session(cfg.session, sessions, host ? host.defaultSession : 0)
    }

    function reset() {
        picked = false
        manualEntry = false
        manualUser.text = ""
        pickUser()
        pickSession()
    }

    readonly property var hostUser: host ? host.defaultUser : 0
    readonly property var hostSession: host ? host.defaultSession : 0
    onUsersChanged: if (!picked) pickUser()
    onHostUserChanged: if (!picked) pickUser()
    onSessionsChanged: if (!picked) pickSession()
    onHostSessionChanged: if (!picked) pickSession()

    function focusField() {
        ring = 0
        if (manual && manualUser.text.length === 0)
            manualUser.forceActiveFocus()
        else
            entry.forceActiveFocus()
    }

    readonly property int patience: 30000

    function release() {
        S.release()
        giveUp.stop()
    }

    function submit() {
        if (busy)
            return
        if (userName === "") {
            failed()
            return
        }
        armed = ""
        phase = "checking"
        if (!still)
            giveUp.restart()
        if (S.held(Date.now(), patience))
            return
        S.hold(Date.now())
        if (host && typeof host.login === "function")
            host.login(userName, entry.text, sessionIndex)
    }

    function failed() {
        release()
        phase = "wrong"
        entry.text = ""
        if (!still)
            shaking.restart()
        focusField()
    }

    function succeeded() {
        phase = "checking"
        S.hold(Date.now())
        if (!still)
            giveUp.restart()
    }

    function activate(key, byKey) {
        if (key === "user") {
            picked = true
            if (manual) {
                manualEntry = false
                userIndex = 0
                entry.text = ""
                phase = ""
            } else if (users.length > 1 && userIndex < users.length - 1) {
                userIndex = userIndex + 1
                entry.text = ""
                phase = ""
            } else {
                manualEntry = true
                manualUser.text = ""
                entry.text = ""
                phase = ""
                manualUser.forceActiveFocus()
                ring = 0
                return
            }
        } else if (key === "session") {
            picked = true
            if (sessions.length > 1)
                sessionIndex = (sessionIndex + 1) % sessions.length
        } else if (key === "layout") {
            if (host && typeof host.cycleLayout === "function")
                host.cycleLayout()
        } else if (key === "suspend") {
            if (host && typeof host.suspend === "function")
                host.suspend()
        } else if (armed === key) {
            armed = ""
            if (host && key === "reboot" && typeof host.reboot === "function")
                host.reboot()
            else if (host && key === "poweroff" && typeof host.powerOff === "function")
                host.powerOff()
        } else {
            armed = key
            disarm.restart()
        }
        if (byKey)
            entry.forceActiveFocus()
        else
            focusField()
    }

    onRingChanged: {
        if (armed !== "" && ring > 0 && (ring > chips.length || chips[ring - 1].key !== armed))
            armed = ""
    }

    function probe() {
        var box = function (item) {
            var p = item.mapToItem(root, 0, 0)
            return { x: p.x, y: p.y, width: item.width, height: item.height }
        }
        return {
            ui: ui, width: width, height: height, layouts: layouts.length, phase: phase, held: S.held(Date.now(), patience), manual: manual, manualEntry: manualEntry,
            date: { box: box(dateLine), baseline: dateLine.y + dateLine.baselineOffset, ascent: dateLine.ascent, descent: dateLine.descent, size: dateLine.size, text: dateLine.text },
            time: { box: box(timeLine), baseline: timeLine.y + timeLine.ascent, cap: timeLine.cap, text: timeLine.text },
            status: { box: box(statusLine), baseline: statusLine.y + statusLine.baselineOffset, cap: statusLine.cap, text: statusLine.text, visible: statusLine.visible },
            field: box(field),
            paint: { surface: surface, clock: String(timeLine.ink), plate: String(field.fill),
                     avatar: String(avatarItem.fill), radius: field.radius,
                     caret: String(caret.color), scrim: String(scrim.tint), pictured: pictured, size: timeLine.size },
            name: { box: box(nameLine), baseline: nameLine.y + nameLine.baselineOffset, ascent: nameLine.ascent, descent: nameLine.descent, text: nameLine.text },
            avatar: box(avatarItem),
            focus: entry.focus || manualUser.activeFocus, writable: !entry.readOnly, dots: dots, typed: entry.text.length, caps: caps, shaken: shaken,
            manualPill: manual ? box(manualPill) : null,
            caret: { visible: caret.visible, box: box(caret) },
            placeholder: { visible: placeholder.visible, x: placeholder.mapToItem(root, 0, 0).x, baseline: placeholder.y + placeholder.baselineOffset },
            chips: chipRow.children.length,
            backdrop: { path: backdropPath, source: String(backdrop.source) }
        }
    }

    property var joined: null

    function join() {
        if (!host || host === joined)
            return
        joined = host
        if (host.loginFailed && typeof host.loginFailed.connect === "function")
            host.loginFailed.connect(failed)
        if (host.loginSucceeded && typeof host.loginSucceeded.connect === "function")
            host.loginSucceeded.connect(succeeded)
        if (host.now)
            now = host.now
    }

    onHostChanged: {
        join()
        reset()
        focusField()
    }
    onUserIndexChanged: entry.forceActiveFocus()
    onStillChanged: {
        if (still) {
            introAnim.stop()
            intro = 1.0
        }
    }
    onSurfaceChanged: auraCanvas.requestPaint()
    onColorsChanged: auraCanvas.requestPaint()

    Component.onCompleted: {
        join()
        reset()
        focusField()
        if (!still)
            introAnim.start()
    }

    NumberAnimation {
        id: introAnim
        target: root
        property: "intro"
        from: 0.0
        to: 1.0
        duration: 460
        easing.type: Easing.OutCubic
    }

    Timer {
        interval: 120
        running: !root.still
        repeat: false
        onTriggered: root.focusField()
    }

    Timer {
        id: minute
        running: !root.still
        repeat: true
        interval: 1000
        onTriggered: {
            root.now = new Date()
            interval = 60000 - (root.now.getSeconds() * 1000 + root.now.getMilliseconds()) + 50
        }
    }

    NumberAnimation {
        id: shaking
        target: root
        property: "shakeSince"
        from: 0
        to: 0.5
        duration: 500
    }

    Timer {
        id: giveUp
        interval: root.patience
        onTriggered: {
            S.release()
            if (root.phase === "checking")
                root.phase = ""
        }
    }

    Timer {
        id: disarm
        interval: 4000
        onTriggered: root.armed = ""
    }

    // ---- Background layer (captured by frosted pills for real-time Qt6 MultiEffect blur)
    Item {
        id: backdropLayer
        anchors.fill: parent

        Rectangle {
            anchors.fill: parent
            color: root.surface
        }

        Canvas {
            id: auraCanvas
            anchors.fill: parent
            visible: !root.pictured
            renderTarget: Canvas.Image
            canvasSize: Qt.size(480, 270)
            smooth: true

            onPaint: {
                var ctx = getContext("2d")
                var w = 480
                var h = 270
                ctx.reset()
                ctx.fillStyle = root.surface
                ctx.fillRect(0, 0, w, h)

                var drawOrb = function (cx, cy, r, hexColor, peak) {
                    var rr = parseInt(hexColor.slice(1, 3), 16)
                    var gg = parseInt(hexColor.slice(3, 5), 16)
                    var bb = parseInt(hexColor.slice(5, 7), 16)
                    var grad = ctx.createRadialGradient(cx, cy, 0, cx, cy, r)
                    grad.addColorStop(0.0, "rgba(" + rr + "," + gg + "," + bb + "," + peak + ")")
                    grad.addColorStop(0.55, "rgba(" + rr + "," + gg + "," + bb + "," + (peak * 0.25) + ")")
                    grad.addColorStop(1.0, "rgba(" + rr + "," + gg + "," + bb + ",0)")
                    ctx.fillStyle = grad
                    ctx.fillRect(0, 0, w, h)
                }

                var boost = root.colors.light ? 0.55 : 0.65
                drawOrb(w * 0.28, h * 0.24, w * 0.58, root.colors.orb1, boost)
                drawOrb(w * 0.74, h * 0.72, w * 0.56, root.colors.orb2, boost * 0.9)
            }

            onVisibleChanged: if (visible) requestPaint()
        }

        Image {
            id: backdrop
            anchors.fill: parent
            source: root.backdropPath === "" ? "" : (root.backdropPath.charAt(0) === "/" ? "file://" + root.backdropPath : Qt.resolvedUrl(root.backdropPath))
            sourceSize.width: Screen.width
            sourceSize.height: Screen.height
            fillMode: Image.PreserveAspectCrop
            smooth: true
            cache: false
            asynchronous: true
            visible: status === Image.Ready
        }

        // Whisper tint only—preserves wallpaper vibrance instead of muddying it
        Rectangle {
            anchors.fill: parent
            visible: root.pictured
            color: Qt.rgba(0, 0, 0, root.shade * 0.25)
        }

        // Subtle edge feathering for top clock and bottom controls; center stays crystal clear
        Rectangle {
            id: scrim
            anchors.fill: parent
            visible: root.pictured
            readonly property color tint: root.colors.light ? "#40ffffff" : "#3d000000"
            gradient: Gradient {
                GradientStop { position: 0.0; color: scrim.tint }
                GradientStop { position: 0.20; color: "transparent" }
                GradientStop { position: 0.78; color: "transparent" }
                GradientStop { position: 1.0; color: scrim.tint }
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        onPressed: {
            root.armed = ""
            root.focusField()
        }
    }

    // ---- Foreground stage
    Item {
        id: view
        width: root.viewWidth
        height: root.viewHeight
        scale: root.ui
        transformOrigin: Item.TopLeft

        // ---- Bold Hero Clock
        Item {
            anchors.fill: parent
            opacity: root.intro
            y: -(1.0 - root.intro) * 10

            Line {
                id: dateLine
                text: S.date(root.now)
                face: root.face
                ink: root.text
                opacity: 0.90
                size: root.compact ? Math.max(13, Math.round(18 * root.viewHeight / 450)) : 18
                weight: Font.Medium
                letterSpacing: 0.6
                shadowOpacity: root.colors.light ? 0.10 : 0.28
                base: root.dateBaseline
                x: root.middle - width / 2
            }

            TimeLine {
                id: timeLine
                text: S.time(root.now, root.clock24)
                face: root.display
                ink: root.text
                size: root.compact ? Math.min(132, Math.max(48, Math.round(root.viewHeight * 0.20))) : 132
                weight: Font.DemiBold
                shadowOpacity: root.colors.light ? 0.12 : 0.28
                breatheColon: !root.still
                base: root.dateBaseline + dateLine.descent + (root.compact ? 4 : 6) + cap
                x: root.middle - width / 2
            }
        }

        // ---- Bare Floating User + Frosted Password Pill (Zero Card Box)
        Item {
            anchors.fill: parent
            opacity: root.intro
            y: (1.0 - root.intro) * 12

            Avatar {
                id: avatarItem
                fill: root.colors.plate
                rim: root.colors.rim
                backdropSource: backdropLayer
                hovered: userArea.containsMouse
                width: root.avatarSize
                height: root.avatarSize
                x: root.middle - width / 2
                y: root.avatarTop
                face: root.face
                ink: root.text
                initial: root.manual ? (manualUser.text.length > 0 ? manualUser.text.charAt(0).toUpperCase() : "") : (root.shown.length > 0 ? root.shown.charAt(0).toUpperCase() : "")
                sources: {
                    if (root.manual)
                        return []
                    var list = []
                    if (root.facePath !== "" && root.userIndex === Math.max(0, Math.floor(Number(root.host ? root.host.defaultUser : 0))))
                        list.push(Qt.resolvedUrl(root.facePath))
                    if (root.user && root.user.icon)
                        list.push(String(root.user.icon).indexOf("/") === 0 ? "file://" + root.user.icon : String(root.user.icon))
                    return list
                }
            }

            Line {
                id: nameLine
                visible: !root.manual
                text: root.shown
                face: root.face
                ink: root.text
                size: root.compact ? 14 : 16
                weight: Font.DemiBold
                letterSpacing: 0.2
                shadowOpacity: root.colors.light ? 0.08 : 0.30
                maxWidth: Math.min(360, root.viewWidth - 48)
                base: root.nameTop + (root.nameRowHeight - (ascent + descent)) / 2 + ascent
                x: root.middle - width / 2
            }

            Pill {
                id: manualPill
                fill: root.colors.plate
                rim: manualUser.activeFocus ? root.colors.focusRim : root.colors.rim
                backdropSource: backdropLayer
                visible: root.manual
                x: root.middle - root.fieldWidth / 2
                y: root.nameTop - (root.fieldHeight - root.nameRowHeight) / 2
                width: root.fieldWidth
                height: root.fieldHeight

                TextInput {
                    id: manualUser
                    x: root.inset
                    width: parent.width - root.inset * 2
                    height: parent.height
                    verticalAlignment: TextInput.AlignVCenter
                    color: root.text
                    font.family: root.face
                    font.pixelSize: 15
                    font.weight: Font.DemiBold
                    clip: true
                    maximumLength: 256
                    visible: root.manual
                    inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase

                    Keys.onReturnPressed: entry.forceActiveFocus()
                    Keys.onEnterPressed: entry.forceActiveFocus()
                    Keys.onTabPressed: entry.forceActiveFocus()
                    Keys.onEscapePressed: {
                        if (root.users.length > 0) {
                            root.manualEntry = false
                            root.focusField()
                        }
                    }
                }

                Line {
                    id: manualPlaceholder
                    visible: root.manual && manualUser.text.length === 0 && !manualUser.activeFocus
                    text: "Username"
                    face: root.face
                    ink: root.muted
                    size: 14
                    maxWidth: root.fieldWidth - root.inset * 2
                    x: root.inset + 4
                    base: parent.height / 2 + cap / 2
                }
            }

            MouseArea {
                id: userArea
                enabled: root.users.length >= 1 && !root.manual
                hoverEnabled: true
                x: Math.min(avatarItem.x, nameLine.x)
                y: avatarItem.y
                width: Math.max(avatarItem.width, nameLine.width)
                height: (nameLine.y + nameLine.height) - avatarItem.y
                cursorShape: Qt.PointingHandCursor
                onClicked: root.activate("user", false)
            }

            // Real-blur frosted password pill
            Pill {
                id: field
                fill: root.colors.plate
                rim: root.phase === "wrong"
                    ? root.critical
                    : (root.ring === 0 && entry.activeFocus ? root.colors.focusRim : root.colors.rim)
                backdropSource: backdropLayer
                x: root.middle - root.fieldWidth / 2 + root.shaken
                y: root.fieldTop
                width: root.fieldWidth
                height: root.fieldHeight

                Repeater {
                    model: root.dots

                    Rectangle {
                        x: root.inset + index * root.pitch
                        y: field.height / 2 - root.dot
                        width: root.dot * 2
                        height: root.dot * 2
                        radius: root.dot
                        color: root.text
                    }
                }

                Line {
                    id: placeholder
                    visible: entry.text.length === 0
                    text: "Enter password"
                    face: root.face
                    ink: root.muted
                    opacity: 0.85
                    size: 14
                    maxWidth: root.fieldWidth - root.inset * 2 - root.submitReserve
                    x: root.inset + 4
                    base: field.height / 2 + cap / 2
                }

                Rectangle {
                    id: caret
                    width: 1.5
                    height: 18
                    x: root.dots === 0 ? root.inset : root.inset + (root.dots - 1) * root.pitch + root.dot * 2 + 3
                    y: field.height / 2 - 9
                    color: root.colors.caret
                    visible: root.ring === 0 && !root.busy && entry.activeFocus && (root.still || blink.on)
                }

                Timer {
                    id: blink
                    property bool on: true
                    interval: 530
                    repeat: true
                    running: !root.still && root.ring === 0 && !root.busy && entry.activeFocus
                    onTriggered: on = !on
                    onRunningChanged: on = true
                }

                // Minimal integrated submit circle (lights up cleanly once typing)
                Rectangle {
                    id: submitBtn
                    readonly property bool ready: entry.text.length > 0 || root.busy
                    width: field.height - 10
                    height: field.height - 10
                    radius: height / 2
                    x: field.width - width - 5
                    y: 5
                    color: ready
                        ? root.accent
                        : (submitArea.containsMouse
                            ? (root.colors.light ? Qt.rgba(0, 0, 0, 0.10) : Qt.rgba(1, 1, 1, 0.18))
                            : "transparent")
                    opacity: root.busy ? 0.65 : (ready || submitArea.containsMouse ? 1.0 : 0.72)

                    Glyph {
                        anchors.centerIn: parent
                        name: "arrow"
                        size: 14
                        ink: submitBtn.ready ? root.colors.accentInk : root.muted
                    }

                    MouseArea {
                        id: submitArea
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.submit()
                    }
                }

                CapsGlyph {
                    id: capsGlyph
                    visible: root.caps
                    size: 15
                    ink: root.text
                    x: submitBtn.x - 8 - width
                    y: field.height / 2 - height / 2
                }

                Line {
                    id: layoutLine
                    visible: root.layouts.length > 1
                    text: root.layoutName
                    face: root.face
                    ink: root.muted
                    size: 12
                    weight: Font.DemiBold
                    maxWidth: 30
                    x: submitBtn.x - 8 - (root.caps ? 22 : 0) - width
                    base: field.height / 2 + cap / 2
                }

                TextInput {
                    id: entry
                    opacity: 0
                    width: 1
                    height: 1
                    echoMode: TextInput.Password
                    maximumLength: 4096
                    readOnly: root.busy
                    focus: true
                    inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase

                    Keys.onPressed: function (event) {
                        var key = event.key
                        if (key === Qt.Key_Tab || key === Qt.Key_Backtab) {
                            var count = root.chips.length + 1
                            var back = key === Qt.Key_Backtab || (event.modifiers & Qt.ShiftModifier)
                            root.ring = (root.ring + (back ? count - 1 : 1)) % count
                            if (root.ring === 0)
                                root.armed = ""
                            event.accepted = true
                        } else if (root.ring > 0 && (key === Qt.Key_Left || key === Qt.Key_Right || key === Qt.Key_Up || key === Qt.Key_Down)) {
                            var n = root.chips.length
                            var step = (key === Qt.Key_Left || key === Qt.Key_Up) ? n - 1 : 1
                            root.ring = (root.ring - 1 + step) % n + 1
                            event.accepted = true
                        } else if (key === Qt.Key_Return || key === Qt.Key_Enter) {
                            if (root.ring > 0 && root.ring <= root.chips.length)
                                root.activate(root.chips[root.ring - 1].key, true)
                            else
                                root.submit()
                            event.accepted = true
                        } else if (key === Qt.Key_Space && root.ring > 0) {
                            if (root.ring <= root.chips.length)
                                root.activate(root.chips[root.ring - 1].key, true)
                            event.accepted = true
                        } else if (key === Qt.Key_Escape) {
                            if (root.ring > 0) {
                                root.ring = 0
                                root.armed = ""
                            } else {
                                entry.text = ""
                            }
                            event.accepted = true
                        } else if (root.ring > 0 && event.text.length > 0) {
                            root.ring = 0
                        }
                    }
                }
            }

            Line {
                id: statusLine
                readonly property string said: root.phase === "wrong" ? "Wrong password"
                    : root.phase === "checking" ? "Checking…" : root.info
                visible: said !== ""
                text: said
                face: root.face
                ink: root.phase === "wrong" ? root.critical : root.muted
                size: 13
                weight: Font.Medium
                shadowOpacity: root.colors.light ? 0.08 : 0.28
                maxWidth: Math.min(480, root.viewWidth - 48)
                x: root.middle - width / 2
                base: root.statusTop + root.statusHeight / 2 + cap / 2
            }
        }

        // ---- Quiet Borderless Bottom Controls (macOS / SilentSDDM style)
        Row {
            id: chipRow
            spacing: 6
            x: root.middle - width / 2
            y: root.footerTop
            opacity: root.intro

            Repeater {
                model: root.chips

                Chip {
                    label: modelData.label
                    icon: modelData.icon
                    active: modelData.active
                    face: root.face
                    ink: root.text
                    muted: root.muted
                    alarm: root.critical
                    light: root.colors.light
                    focused: root.ring === index + 1
                    armed: (modelData.key === "reboot" || modelData.key === "poweroff") && root.armed === modelData.key
                    onActivated: root.activate(modelData.key, false)
                }
            }
        }
    }
}
