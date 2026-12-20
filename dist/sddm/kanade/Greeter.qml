import QtQuick 2.15
import QtQuick.Window 2.15
import "Sanitize.js" as S

/*
 * Kanade Editorial Matte Monolith:
 * Unobstructed sharp wallpaper across the upper 65%, monumental bottom-left Inter Display
 * Light clock, and a crisp architectural matte obsidian auth card anchored bottom-right.
 * Zero liquid glass, zero fake blur, zero glossy pills.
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
    readonly property real shade: S.num(cfg.shade, 0.14, 0, 1)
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
    readonly property color text: colors.light ? "#14161c" : "#f4f4f5"
    readonly property color muted: colors.light ? "#525866" : "#9aa0ae"
    readonly property color critical: "#fb7185"
    readonly property color accent: "#4ade80"

    // Matte card palette (adapts cleanly to dark/light tone)
    readonly property color cardBg: colors.light ? "#f2f4f7ee" : "#eb101218"
    readonly property color cardBorder: colors.light ? "#d4d8e2" : "#252834"
    readonly property color cardDivider: colors.light ? "#e2e5ed" : "#1f222d"
    readonly property color inputBg: colors.light ? "#ffffff" : "#171922"
    readonly property color inputBorder: colors.light ? "#c6cbd8" : "#2d3140"
    readonly property color inputFocusBorder: colors.light ? "#14161c" : "#f4f4f5"
    readonly property color submitBg: colors.light ? "#14161c" : "#f4f4f5"
    readonly property color submitInk: colors.light ? "#f4f4f5" : "#090a0e"

    readonly property bool busy: phase === "checking"

    readonly property var user: (users.length > 0 && userIndex >= 0 && userIndex < users.length && !manual) ? users[userIndex] : null
    readonly property string userName: manual ? manualUser.text : (user ? String(user.name || "") : "")
    readonly property string shown: manual ? manualUser.text : (user ? String(user.realName || user.name || "") : "")
    readonly property string sessionName: (sessionIndex >= 0 && sessionIndex < sessions.length) ? String(sessions[sessionIndex]) : ""

    property bool manualEntry: false
    readonly property bool manual: manualEntry || users.length === 0

    property date now: new Date()
    property real intro: still ? 1.0 : 0.0

    // ---- responsive layout
    readonly property real viewWidth: width / ui
    readonly property real viewHeight: height / ui
    readonly property bool compact: viewHeight < 480 || viewWidth < 860
    readonly property real marginX: compact ? 24 : 64
    readonly property real marginY: compact ? 24 : 56

    readonly property real cardWidth: Math.min(352, Math.max(272, viewWidth - marginX * 2))
    readonly property real cardPad: 22
    readonly property real fieldWidth: cardWidth - cardPad * 2
    readonly property real fieldHeight: 42
    readonly property real avatarSize: 44
    readonly property real dot: 3.5
    readonly property real pitch: 11
    readonly property real inset: 14
    readonly property real submitReserve: 38
    readonly property real shakeAmplitude: 10

    readonly property real shaken: {
        var t = shakeSince / 0.45
        if (t >= 1 || t < 0)
            return 0
        return shakeAmplitude * Math.sin(t * 3.5 * 2 * Math.PI) * (1 - t) * (1 - t)
    }

    readonly property var chips: {
        var list = []
        if (users.length >= 1)
            list.push({ key: "user", label: manual ? "Back" : "Other user", icon: "user", active: true })
        if (layouts.length > 1)
            list.push({ key: "layout", label: layoutName, icon: "keyboard", active: true })
        if (canSuspend)
            list.push({ key: "suspend", label: "Sleep", icon: "sleep", active: true })
        if (canReboot)
            list.push({ key: "reboot", label: armed === "reboot" ? "Confirm?" : "Restart", icon: "restart", active: true })
        if (canPowerOff)
            list.push({ key: "poweroff", label: armed === "poweroff" ? "Confirm?" : "Power", icon: "power", active: true })
        return list
    }

    readonly property int dots: S.fit(entry.text.length, fieldWidth, inset, dot, pitch,
                                      submitReserve + (caps ? 22 : 0) + (layouts.length > 1 ? 32 : 0))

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

    property double patience: 0
    function submit() {
        if (busy || S.held(Date.now(), patience))
            return
        if (userName === "" || entry.text.length === 0) {
            if (userName === "" && manual)
                manualUser.forceActiveFocus()
            return
        }
        phase = "checking"
        armed = ""
        if (host && typeof host.login === "function")
            host.login(userName, entry.text, sessionIndex)
        entry.text = ""
    }

    function failed() {
        phase = "wrong"
        patience = Date.now() + 900
        entry.text = ""
        shakeSince = 0
        shakeAnim.restart()
        clearWrong.restart()
        focusField()
    }

    function succeeded() {
        phase = ""
        entry.text = ""
    }

    function activate(key, fromKey) {
        if (key === "user") {
            armed = ""
            if (manual) {
                manualEntry = false
                manualUser.text = ""
                focusField()
            } else if (users.length > 1) {
                picked = true
                userIndex = (userIndex + 1) % users.length
                focusField()
            } else {
                manualEntry = true
                manualUser.text = ""
                manualUser.forceActiveFocus()
            }
            return
        }
        if (key === "session") {
            armed = ""
            if (sessions.length > 1)
                sessionIndex = (sessionIndex + 1) % sessions.length
            if (!fromKey) focusField()
            return
        }
        if (key === "layout") {
            armed = ""
            if (layouts.length > 1 && host && typeof host.setLayout === "function")
                host.setLayout((layoutIndex + 1) % layouts.length)
            if (!fromKey) focusField()
            return
        }
        if (key === "suspend") {
            armed = ""
            if (canSuspend && host && typeof host.suspend === "function")
                host.suspend()
            return
        }
        if (key === "reboot" || key === "poweroff") {
            if (armed === key) {
                armed = ""
                if (key === "reboot" && canReboot && host && typeof host.reboot === "function")
                    host.reboot()
                else if (key === "poweroff" && canPowerOff && host && typeof host.powerOff === "function")
                    host.powerOff()
            } else {
                armed = key
                disarmTimer.restart()
            }
        }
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
        if (!host || host === joined) return
        joined = host
        if (host.loginFailed && typeof host.loginFailed.connect === "function") host.loginFailed.connect(failed)
        if (host.loginSucceeded && typeof host.loginSucceeded.connect === "function") host.loginSucceeded.connect(succeeded)
        if (host.now) now = host.now
    }

    onHostChanged: { join(); reset(); focusField() }
    onUserIndexChanged: entry.forceActiveFocus()
    onStillChanged: { if (still) { introAnim.stop(); intro = 1.0 } }
    onSurfaceChanged: auraCanvas.requestPaint()
    onColorsChanged: auraCanvas.requestPaint()

    Component.onCompleted: {
        join(); reset(); focusField()
        if (!still) introAnim.start()
    }

    NumberAnimation {
        id: introAnim
        target: root; property: "intro"; from: 0.0; to: 1.0
        duration: 420; easing.type: Easing.OutCubic
    }
    Timer { interval: 120; running: !root.still; repeat: false; onTriggered: root.focusField() }
    Timer { id: minute; interval: 1000; running: !root.still; repeat: true; onTriggered: root.now = new Date() }
    NumberAnimation {
        id: shakeAnim
        target: root; property: "shakeSince"; from: 0; to: 0.45; duration: 450
    }
    Timer { id: clearWrong; interval: 2800; repeat: false; onTriggered: if (root.phase === "wrong") root.phase = "" }
    Timer { id: disarmTimer; interval: 4000; repeat: false; onTriggered: root.armed = "" }

    // ---- Razor-sharp full-bleed backdrop
    Item {
        id: backdropLayer
        anchors.fill: parent

        Rectangle { anchors.fill: parent; color: root.surface }

        Canvas {
            id: auraCanvas
            anchors.fill: parent
            visible: !root.pictured
            onPaint: {
                var ctx = getContext("2d")
                ctx.fillStyle = root.surface
                ctx.fillRect(0, 0, width, height)
            }
        }

        Image {
            id: backdrop
            anchors.fill: parent
            source: root.backdropPath === "" ? "" : (root.backdropPath.charAt(0) === "/" ? "file://" + root.backdropPath : Qt.resolvedUrl(root.backdropPath))
            fillMode: Image.PreserveAspectCrop
            asynchronous: true
            smooth: true
            visible: root.pictured
        }

        // Bottom-only subtle readability scrim (top 62% stays 100% pure untouched wallpaper)
        Rectangle {
            id: scrim
            anchors.fill: parent
            visible: root.pictured
            readonly property color tint: root.colors.light ? "#48ffffff" : "#9c07080c"
            gradient: Gradient {
                GradientStop { position: 0.00; color: "transparent" }
                GradientStop { position: 0.56; color: "transparent" }
                GradientStop { position: 1.00; color: scrim.tint }
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        onPressed: { root.armed = ""; root.focusField() }
    }

    // ---- Foreground stage
    Item {
        id: view
        width: root.viewWidth
        height: root.viewHeight
        scale: root.ui
        transformOrigin: Item.TopLeft

        // ---- Monumental Editorial Clock (Bottom-Left on desktop, Top-Left on compact)
        Item {
            id: clockBlock
            opacity: root.intro
            x: root.marginX
            y: root.compact
                ? root.marginY
                : root.viewHeight - root.marginY - (timeLine.height + dateLine.height + 14) + (1.0 - root.intro) * 10
            width: Math.max(timeLine.width, dateLine.width)
            height: timeLine.height + dateLine.height + 14

            Line {
                id: dateLine
                text: S.date(root.now).toUpperCase()
                face: root.face
                ink: "#e4e7ef"
                opacity: 0.78
                size: root.compact ? 11 : 13
                weight: Font.Medium
                letterSpacing: 2.6
                shadowOpacity: 0.45
                x: 4
                base: ascent
            }

            TimeLine {
                id: timeLine
                text: S.time(root.now, root.clock24)
                face: root.display
                ink: "#fafafa"
                size: root.compact ? 68 : 144
                weight: Font.Light
                shadowOpacity: 0.38
                breatheColon: !root.still
                x: 0
                base: dateLine.height + (root.compact ? 8 : 14) + cap
            }
        }

        // ---- Architectural Matte Obsidian Auth Card (Bottom-Right)
        Rectangle {
            id: authCard
            opacity: root.intro
            width: root.cardWidth
            height: cardCol.implicitHeight + root.cardPad * 2
            x: (root.compact ? (root.viewWidth - width) / 2 : root.viewWidth - root.marginX - width) + root.shaken
            y: root.viewHeight - root.marginY - height + (1.0 - root.intro) * 14
            radius: 14
            color: root.cardBg
            border.width: 1
            border.color: root.cardBorder

            // Soft crisp elevation shadow
            Rectangle {
                z: -1
                x: -6; y: 10
                width: parent.width + 12
                height: parent.height + 6
                radius: 18
                color: Qt.rgba(0, 0, 0, 0.36)
            }

            Column {
                id: cardCol
                x: root.cardPad
                y: root.cardPad
                width: root.fieldWidth
                spacing: 14

                // Header row: Avatar + User + Session badge
                Item {
                    width: parent.width
                    height: root.avatarSize

                    Avatar {
                        id: avatarItem
                        width: root.avatarSize
                        height: root.avatarSize
                        x: 0; y: 0
                        face: root.face
                        ink: root.text
                        fill: root.inputBg
                        rim: root.inputBorder
                        hovered: userArea.containsMouse
                        initial: root.manual
                            ? (manualUser.text.length > 0 ? manualUser.text.charAt(0).toUpperCase() : "?")
                            : (root.shown.length > 0 ? root.shown.charAt(0).toUpperCase() : "")
                        sources: {
                            if (root.manual) return []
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
                        size: 16
                        weight: Font.DemiBold
                        maxWidth: parent.width - root.avatarSize - 12 - (sessionBadge.visible ? sessionBadge.width + 8 : 0)
                        x: root.avatarSize + 12
                        base: parent.height / 2 - 4 + cap / 2
                    }

                    Text {
                        visible: !root.manual
                        x: root.avatarSize + 12
                        y: parent.height / 2 + 5
                        text: "Sign in to session"
                        color: root.muted
                        font.family: root.face
                        font.pixelSize: 11
                        textFormat: Text.PlainText
                    }

                    Text {
                        visible: root.manual
                        x: root.avatarSize + 12
                        anchors.verticalCenter: parent.verticalCenter
                        text: "Other account"
                        color: root.text
                        font.family: root.face
                        font.pixelSize: 15
                        font.weight: Font.DemiBold
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: userArea
                        enabled: root.users.length > 1 && !root.manual
                        hoverEnabled: true
                        x: 0; y: 0
                        width: root.avatarSize + 140
                        height: parent.height
                        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                        onClicked: root.activate("user", false)
                    }

                    // Compact session pill in card header
                    Rectangle {
                        id: sessionBadge
                        visible: root.sessions.length > 0
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        height: 26
                        width: sessRow.implicitWidth + 18
                        radius: 6
                        color: sessArea.containsMouse ? "#222634" : root.inputBg
                        border.width: 1
                        border.color: root.inputBorder

                        Row {
                            id: sessRow
                            anchors.centerIn: parent
                            spacing: 6
                            Rectangle {
                                width: 6; height: 6; radius: 3
                                anchors.verticalCenter: parent.verticalCenter
                                color: root.accent
                            }
                            Text {
                                text: root.sessionName
                                color: root.text
                                font.family: root.face
                                font.pixelSize: 11
                                font.weight: Font.Medium
                                textFormat: Text.PlainText
                            }
                        }
                        MouseArea {
                            id: sessArea
                            anchors.fill: parent
                            hoverEnabled: true
                            enabled: root.sessions.length > 1
                            cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                            onClicked: root.activate("session", false)
                        }
                    }
                }

                // Manual username field (Other user mode)
                Pill {
                    id: manualPill
                    visible: root.manual
                    width: root.fieldWidth
                    height: root.fieldHeight
                    radius: 8
                    fill: root.inputBg
                    rim: root.inputBorder
                    focusRim: root.inputFocusBorder
                    focused: manualUser.activeFocus

                    TextInput {
                        id: manualUser
                        x: root.inset
                        width: parent.width - root.inset * 2
                        height: parent.height
                        verticalAlignment: TextInput.AlignVCenter
                        color: root.text
                        font.family: root.face
                        font.pixelSize: 14
                        font.weight: Font.Medium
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
                        visible: root.manual && manualUser.text.length === 0
                        opacity: manualUser.activeFocus ? 0.45 : 0.72
                        text: "Username"
                        face: root.face
                        ink: root.muted
                        size: 13
                        maxWidth: root.fieldWidth - root.inset * 2
                        x: root.inset
                        base: parent.height / 2 + cap / 2
                    }
                }

                // Crisp Matte Password Input
                Pill {
                    id: field
                    width: root.fieldWidth
                    height: root.fieldHeight
                    radius: 8
                    fill: root.inputBg
                    rim: root.phase === "wrong" ? root.critical : root.inputBorder
                    focusRim: root.phase === "wrong" ? root.critical : root.inputFocusBorder
                    focused: root.ring === 0 && entry.activeFocus

                    // Custom crisp dots
                    Row {
                        id: dotRow
                        x: root.inset
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: root.pitch - root.dot * 2
                        Repeater {
                            model: root.dots
                            Rectangle {
                                width: root.dot * 2
                                height: root.dot * 2
                                radius: root.dot
                                color: root.text
                            }
                        }
                    }

                    // Blinking caret
                    Rectangle {
                        id: caret
                        visible: root.ring === 0 && entry.activeFocus && !root.busy
                        x: root.inset + (root.dots > 0 ? dotRow.width + 3 : 0)
                        y: (parent.height - 16) / 2
                        width: 1.5
                        height: 16
                        radius: 1
                        color: root.text
                        SequentialAnimation on opacity {
                            running: caret.visible && !root.still
                            loops: Animation.Infinite
                            NumberAnimation { to: 1; duration: 480 }
                            NumberAnimation { to: 0.15; duration: 480 }
                        }
                    }

                    Line {
                        id: placeholder
                        visible: entry.text.length === 0
                        opacity: entry.activeFocus ? 0.52 : 0.78
                        text: "Enter password"
                        face: root.face
                        ink: root.muted
                        size: 13
                        maxWidth: root.fieldWidth - root.inset - root.submitReserve - 8
                        x: root.inset + (caret.visible ? 6 : 0)
                        base: parent.height / 2 + cap / 2
                    }

                    CapsGlyph {
                        visible: root.caps
                        anchors.verticalCenter: parent.verticalCenter
                        x: parent.width - root.submitReserve - 20
                        width: 14; height: 14
                        ink: root.critical
                    }

                    // High-contrast crisp square-rounded submit button
                    Rectangle {
                        id: submitBtn
                        anchors.right: parent.right
                        anchors.rightMargin: 6
                        anchors.verticalCenter: parent.verticalCenter
                        width: 30; height: 30; radius: 6
                        color: root.busy ? root.inputBorder : root.submitBg
                        opacity: entry.text.length > 0 || submitArea.containsMouse ? 1.0 : 0.85

                        Canvas {
                            anchors.centerIn: parent
                            width: 14; height: 14
                            onPaint: {
                                var ctx = getContext("2d")
                                ctx.clearRect(0, 0, width, height)
                                ctx.strokeStyle = root.submitInk
                                ctx.lineWidth = 1.8
                                ctx.lineCap = "round"
                                ctx.lineJoin = "round"
                                ctx.beginPath()
                                ctx.moveTo(2.5, 7)
                                ctx.lineTo(11.5, 7)
                                ctx.moveTo(7.5, 3)
                                ctx.lineTo(11.5, 7)
                                ctx.lineTo(7.5, 11)
                                ctx.stroke()
                            }
                        }

                        MouseArea {
                            id: submitArea
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.submit()
                        }
                    }

                    TextInput {
                        id: entry
                        anchors.fill: parent
                        opacity: 0
                        echoMode: TextInput.Password
                        readOnly: root.busy
                        maximumLength: 256
                        focus: true
                        Keys.onPressed: function (event) {
                            var key = event.key
                            if (key === Qt.Key_Tab || key === Qt.Key_Backtab) {
                                var n = root.chips.length
                                if (n > 0) {
                                    var back = key === Qt.Key_Backtab || (event.modifiers & Qt.ShiftModifier)
                                    var count = n + 1
                                    var step = back ? count - 1 : 1
                                    root.ring = (root.ring + step) % count
                                }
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
                                if (root.ring > 0) { root.ring = 0; root.armed = "" }
                                else entry.text = ""
                                event.accepted = true
                            } else if (root.ring > 0 && event.text.length > 0) {
                                root.ring = 0
                            }
                        }
                    }
                }

                // Inline status line (only takes height when active)
                Line {
                    id: statusLine
                    readonly property string said: root.phase === "wrong" ? "Incorrect password"
                        : root.phase === "checking" ? "Authenticating…" : root.info
                    visible: said !== ""
                    text: said
                    face: root.face
                    ink: root.phase === "wrong" ? root.critical : root.muted
                    size: 12
                    weight: Font.Medium
                    maxWidth: root.fieldWidth
                    x: 2
                    base: ascent
                }

                // Hairline divider
                Rectangle {
                    width: parent.width
                    height: 1
                    color: root.cardDivider
                }

                // Compact flat matte action row
                Flow {
                    id: chipRow
                    width: parent.width
                    spacing: 4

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
    }
}
