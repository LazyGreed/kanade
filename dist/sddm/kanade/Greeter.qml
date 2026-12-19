import QtQuick 2.15
import QtQuick.Window 2.15
import "Sanitize.js" as S

/*
 * Kanade's liquid-glass login screen: atmospheric backdrop with subtle legibility feathering
 * (or a procedural multi-orb aurora mesh when no backdrop is set), sculpted top display clock,
 * floating liquid-glass login card with luminous avatar bezel and tactile password field,
 * and a floating glass control dock at the foot.
 *
 * It touches no SDDM global: everything comes from `host`, so a preview can mock it cleanly.
 */
Item {
    id: root

    property var host: null

    // a test: no blink, no timers, no running animation; the shake is set by `shakeSince`
    property bool still: false

    // what to say under the field: "" nothing, "wrong", "checking"
    property string phase: ""

    // seconds since the last refusal; 0.5 and over is at rest
    property real shakeSince: 0.5

    // the key ring: 0 is the field, 1 and up the chips in order
    property int ring: 0

    // a power button asked once, to be asked again
    property string armed: ""

    property alias password: entry.text

    property int userIndex: 0
    property int sessionIndex: 0

    // ---- what the host says, each with a default so any gap leaves a usable screen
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

    // ---- the config, checked
    readonly property real ui: S.num(cfg.scale, 1, 0.5, 4)
    readonly property real shade: S.num(cfg.shade, 0.33, 0, 1)
    readonly property bool clock24: S.bool(cfg.clock24, true)
    readonly property var colors: S.palette(cfg.finish, cfg.tone)
    readonly property string surface: S.hex(cfg.surface, colors.surface)
    readonly property string backdropPath: S.backdrop(cfg.backdrop)
    readonly property string facePath: S.path(cfg.face)

    // the families the system has; where Qt cannot say, the chain is left to its own fallback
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

    // manual username entry: always when the user list is empty, else toggled by the user chip
    property bool manualEntry: false
    readonly property bool manual: manualEntry || users.length === 0

    // the date and time, now
    property date now: new Date()

    // entrance choreography (instant when `still` is true)
    property real intro: still ? 1.0 : 0.0

    // ---- responsive layout in logical pixels
    readonly property real viewWidth: width / ui
    readonly property real viewHeight: height / ui
    readonly property real middle: viewWidth / 2
    readonly property bool compact: viewHeight < 450

    readonly property real cardWidth: Math.min(344, Math.max(240, viewWidth - 40))
    readonly property real fieldWidth: Math.min(284, cardWidth - 48)
    readonly property real fieldHeight: compact ? 36 : 42
    readonly property real statusHeight: 20
    readonly property real avatarSize: compact ? Math.max(46, Math.round(76 * viewHeight / 450)) : 84
    readonly property real cardPadTop: compact ? 12 : 26
    readonly property real cardPadBot: compact ? 10 : 18
    readonly property real gapAvatarName: compact ? 8 : 14
    readonly property real gapNameField: compact ? 10 : 16
    readonly property real gapFieldStatus: compact ? 6 : 10
    readonly property real dot: 3.5
    readonly property real pitch: 11
    readonly property real inset: 18
    readonly property real submitReserve: 36
    readonly property real shakeAmplitude: 12

    readonly property real dateBaseline: (compact ? viewHeight * 0.04 : viewHeight * 0.085) + dateLine.ascent
    readonly property real nameRowHeight: Math.max(nameLine.ascent + nameLine.descent, compact ? 20 : 24)
    readonly property real cardHeight: cardPadTop + avatarSize + gapAvatarName + nameRowHeight + gapNameField + fieldHeight + gapFieldStatus + statusHeight + cardPadBot
    readonly property real dockHeight: 38
    readonly property real dockTop: viewHeight - dockHeight - (compact ? 8 : 26)
    readonly property real cardTop: Math.max(timeLine.y + timeLine.height + (compact ? 10 : 24),
                                             dockTop - (compact ? 12 : 34) - cardHeight)

    readonly property real avatarTop: cardTop + cardPadTop
    readonly property real nameTop: avatarTop + avatarSize + gapAvatarName
    readonly property real fieldTop: nameTop + nameRowHeight + gapNameField
    readonly property real statusTop: fieldTop + fieldHeight + gapFieldStatus

    // how far the field is shaken aside now
    readonly property real shaken: {
        var t = shakeSince / 0.5
        if (t >= 1 || t < 0)
            return 0
        return shakeAmplitude * Math.sin(t * 3.5 * 2 * Math.PI) * (1 - t) * (1 - t)
    }

    // the chips in the floating dock, in key order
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

    // the dots the field shows (leaves room for submit button, caps lock, and layout label)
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

    // geometry for preview & regression tests, in the root's pixels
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
            card: box(loginCard),
            dock: box(dockPill),
            field: box(field),
            paint: { surface: surface, clock: String(timeLine.ink), plate: String(field.fill),
                     card: String(loginCard.fill), avatar: String(avatarItem.fill), radius: field.radius,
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
        duration: 520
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

    // ---- the atmospheric backdrop
    Rectangle {
        anchors.fill: parent
        color: root.surface
    }

    // Procedural multi-orb aurora mesh when no wallpaper is loaded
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
                grad.addColorStop(0.45, "rgba(" + rr + "," + gg + "," + bb + "," + (peak * 0.35) + ")")
                grad.addColorStop(1.0, "rgba(" + rr + "," + gg + "," + bb + ",0)")
                ctx.fillStyle = grad
                ctx.fillRect(0, 0, w, h)
            }

            var boost = root.colors.light ? 0.52 : 0.62
            drawOrb(w * 0.22, h * 0.20, w * 0.52, root.colors.orb1, boost)
            drawOrb(w * 0.80, h * 0.34, w * 0.48, root.colors.orb2, boost * 0.85)
            drawOrb(w * 0.48, h * 0.86, w * 0.56, root.colors.orb3, boost * 0.78)
            drawOrb(w * 0.50, h * 0.12, w * 0.34, root.colors.accent, root.colors.light ? 0.16 : 0.22)

            // Soft peripheral vignette to frame the focal stage
            var vig = ctx.createRadialGradient(w * 0.5, h * 0.46, w * 0.22, w * 0.5, h * 0.5, w * 0.72)
            vig.addColorStop(0.0, "rgba(0,0,0,0)")
            vig.addColorStop(1.0, root.colors.light ? "rgba(15,23,42,0.08)" : "rgba(0,0,0,0.46)")
            ctx.fillStyle = vig
            ctx.fillRect(0, 0, w, h)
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

    Rectangle {
        anchors.fill: parent
        visible: root.pictured
        color: Qt.rgba(0, 0, 0, root.shade * 0.65)
    }

    // Silky top & bottom legibility feather that keeps the wallpaper luminous in the center
    Rectangle {
        id: scrim
        anchors.fill: parent
        visible: root.pictured
        readonly property color tint: root.colors.light ? "#66ffffff" : "#6b000000"
        gradient: Gradient {
            GradientStop { position: 0.0; color: scrim.tint }
            GradientStop { position: 0.26; color: "transparent" }
            GradientStop { position: 0.62; color: "transparent" }
            GradientStop { position: 1.0; color: scrim.tint }
        }
    }

    MouseArea {
        anchors.fill: parent
        onPressed: {
            root.armed = ""
            root.focusField()
        }
    }

    // ---- the screen, whole on every output
    Item {
        id: view
        width: root.viewWidth
        height: root.viewHeight
        scale: root.ui
        transformOrigin: Item.TopLeft

        // ---- Sculpted Hero Clock
        Item {
            id: clockCluster
            anchors.fill: parent
            opacity: root.intro
            y: -(1.0 - root.intro) * 14

            Line {
                id: dateLine
                text: S.date(root.now)
                face: root.face
                ink: root.text
                opacity: 0.88
                size: root.compact ? Math.max(13, Math.round(19 * root.viewHeight / 450)) : 19
                weight: Font.Medium
                letterSpacing: 1.4
                shadowOpacity: root.colors.light ? 0.12 : 0.34
                base: root.dateBaseline
                x: root.middle - width / 2
            }

            TimeLine {
                id: timeLine
                text: S.time(root.now, root.clock24)
                face: root.display
                ink: root.text
                size: root.compact ? Math.min(120, Math.max(48, Math.round(root.viewHeight * 0.19))) : 120
                weight: Font.Light
                shadowOpacity: root.colors.light ? 0.14 : 0.36
                breatheColon: !root.still
                base: root.dateBaseline + dateLine.descent + (root.compact ? 4 : 6) + cap
                x: root.middle - width / 2
            }
        }

        // ---- Floating Liquid Glass Login Card
        Item {
            id: cardStage
            anchors.fill: parent
            opacity: root.intro
            y: (1.0 - root.intro) * 18

            Pill {
                id: loginCard
                x: root.middle - root.cardWidth / 2
                y: root.cardTop
                width: root.cardWidth
                height: root.cardHeight
                radius: root.compact ? 22 : 28
                fill: root.colors.card
                rim: root.colors.rim
                sheenTop: root.colors.sheenTop
                sheenBot: root.colors.sheenBot
                blur: 24
                drop: 12
                darkness: root.colors.light ? 0.16 : 0.44
                shadowSteps: 13
            }

            // Luminous double-ring avatar
            Avatar {
                id: avatarItem
                fill: root.colors.plate
                rim: root.colors.rim
                accent: root.accent
                sheenTop: root.colors.sheenTop
                sheenBot: root.colors.sheenBot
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
                size: root.compact ? 15 : 18
                weight: Font.DemiBold
                letterSpacing: 0.2
                maxWidth: root.cardWidth - 40
                base: root.nameTop + (root.nameRowHeight - (ascent + descent)) / 2 + ascent
                x: root.middle - width / 2
            }

            // Username field in the same place as the name, for manual entry
            Pill {
                id: manualPill
                fill: root.colors.plate
                rim: root.colors.rim
                sheenTop: root.colors.sheenTop
                sheenBot: root.colors.sheenBot
                glowColor: root.accent
                glowStrength: manualUser.activeFocus ? 0.9 : 0
                blur: 10
                drop: 3
                darkness: 0.20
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

            // Recessed liquid-glass password field with animated focus/alarm halo and submit button
            Pill {
                id: field
                fill: root.colors.plate
                rim: root.colors.rim
                sheenTop: root.colors.sheenTop
                sheenBot: root.colors.sheenBot
                glowColor: root.phase === "wrong" ? root.critical : root.accent
                glowStrength: root.phase === "wrong" ? 0.95 : (root.ring === 0 && entry.activeFocus ? 0.82 : 0)
                blur: 12
                drop: 4
                darkness: root.colors.light ? 0.14 : 0.26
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
                    opacity: 0.78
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

                // Integrated circular submit trigger at the right end of the password pill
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
                            ? (root.colors.light ? Qt.rgba(0, 0, 0, 0.10) : Qt.rgba(1, 1, 1, 0.16))
                            : (root.colors.light ? Qt.rgba(0, 0, 0, 0.05) : Qt.rgba(1, 1, 1, 0.08)))
                    opacity: root.busy ? 0.65 : 1.0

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

                // Caps Lock indicator and keyboard layout badge neatly left of submit button
                CapsGlyph {
                    id: capsGlyph
                    visible: root.caps
                    size: 15
                    ink: root.accent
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

                // Hidden password input receiving keystrokes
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

            // Inline authentication feedback inside the card
            Line {
                id: statusLine
                readonly property string said: root.phase === "wrong" ? "Wrong password"
                    : root.phase === "checking" ? "Checking…" : root.info
                visible: said !== ""
                text: said
                face: root.face
                ink: root.phase === "wrong" ? root.critical : (root.phase === "checking" ? root.accent : root.muted)
                size: 13
                weight: Font.Medium
                maxWidth: root.cardWidth - 36
                x: root.middle - width / 2
                base: root.statusTop + root.statusHeight / 2 + cap / 2
            }
        }

        // ---- Floating Liquid Glass Control Dock
        Item {
            id: dockStage
            anchors.fill: parent
            opacity: root.intro
            y: (1.0 - root.intro) * 14

            Pill {
                id: dockPill
                visible: root.chips.length > 0 && chipRow.width > 0
                x: root.middle - width / 2
                y: root.dockTop
                width: chipRow.width + 16
                height: root.dockHeight
                radius: height / 2
                fill: root.colors.dock
                rim: root.colors.rim
                sheenTop: root.colors.sheenTop
                sheenBot: root.colors.sheenBot
                blur: 18
                drop: 8
                darkness: root.colors.light ? 0.14 : 0.36
            }

            Row {
                id: chipRow
                spacing: 4
                x: root.middle - width / 2
                y: root.dockTop + (root.dockHeight - 30) / 2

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
                        accent: root.accent
                        light: root.colors.light
                        still: root.still
                        focused: root.ring === index + 1
                        armed: (modelData.key === "reboot" || modelData.key === "poweroff") && root.armed === modelData.key
                        onActivated: root.activate(modelData.key, false)
                    }
                }
            }
        }
    }
}
