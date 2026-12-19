// Reads of theme.conf values. Every one takes whatever the config holds (undefined, an empty or a
// garbage string, a number) and gives back a usable value: a bad value must never break the screen.
.pragma library

// a login in flight, as the time it was sent (0 for none). A pragma library is one per QML engine:
// every instance of the theme in an engine shares it, and one's submit holds the others'. If SDDM
// gives each screen its own engine, each instance still guards itself (`busy`).
var sent = 0

function hold(now) {
    sent = now
}

function release() {
    sent = 0
}

function held(now, patience) {
    return sent > 0 && now - sent < patience
}

function str(value, fallback) {
    return (typeof value === "string" || typeof value === "number") ? String(value).trim() : fallback
}

function num(value, fallback, least, most) {
    var text = str(value, "")
    if (text === "" || !/^[-+]?(\d+\.?\d*|\.\d+)$/.test(text))
        return fallback
    var n = parseFloat(text)
    if (!isFinite(n))
        return fallback
    return Math.max(least, Math.min(most, n))
}

function bool(value, fallback) {
    var text = str(value, "").toLowerCase()
    if (text === "true" || text === "1" || text === "yes" || text === "on")
        return true
    if (text === "false" || text === "0" || text === "no" || text === "off")
        return false
    return fallback
}

// Liquid-glass and atmospheric palette per finish (mono, paper, blur) and tone (dark, light).
function palette(finish, tone) {
    var light = str(tone, "").toLowerCase() === "light"
    switch (str(finish, "").toLowerCase()) {
    case "paper":
        return light
            ? {
                light: true,
                surface: "#f4f3ee",
                text: "#15171a",
                muted: "#585d63",
                plate: "#d8efefe8",
                card: "#c2f7f6f1",
                dock: "#c8f4f3ec",
                rim: "#4015171a",
                sheenTop: "#99ffffff",
                sheenBot: "#00ffffff",
                caret: "#485bff",
                accent: "#485bff",
                accentInk: "#ffffff",
                critical: "#c62828",
                orb1: "#c7d2fe",
                orb2: "#fde68a",
                orb3: "#bae6fd"
            }
            : {
                light: false,
                surface: "#121417",
                text: "#f4f4ee",
                muted: "#a9b0b8",
                plate: "#b81d2128",
                card: "#a6181c22",
                dock: "#b0181c22",
                rim: "#3dffffff",
                sheenTop: "#30ffffff",
                sheenBot: "#00ffffff",
                caret: "#8ea0ff",
                accent: "#7c8fff",
                accentInk: "#0c0f1a",
                critical: "#ff7b72",
                orb1: "#3b478f",
                orb2: "#22577a",
                orb3: "#5c3d7a"
            }
    case "blur":
        return light
            ? {
                light: true,
                surface: "#edf1f7",
                text: "#0e1117",
                muted: "#3d4451",
                plate: "#cce4e9f2",
                card: "#b8eef2f9",
                dock: "#c4e8edf6",
                rim: "#52ffffff",
                sheenTop: "#b8ffffff",
                sheenBot: "#14ffffff",
                caret: "#3563e9",
                accent: "#3563e9",
                accentInk: "#ffffff",
                critical: "#c02626",
                orb1: "#93c5fd",
                orb2: "#c4b5fd",
                orb3: "#99f6e4"
            }
            : {
                light: false,
                surface: "#080b14",
                text: "#f3f5fa",
                muted: "#b9c2d3",
                plate: "#b8111827",
                card: "#9e0d1424",
                dock: "#ad0e1526",
                rim: "#48ffffff",
                sheenTop: "#38ffffff",
                sheenBot: "#00ffffff",
                caret: "#9ec5ff",
                accent: "#6ea8fe",
                accentInk: "#07101f",
                critical: "#ff7a70",
                orb1: "#2d4cc8",
                orb2: "#0e7490",
                orb3: "#6d28d9"
            }
    default:
        return light
            ? {
                light: true,
                surface: "#eef0f4",
                text: "#14161a",
                muted: "#4d535e",
                plate: "#d4e6e9ef",
                card: "#c2f4f6fa",
                dock: "#c8eceff5",
                rim: "#3814161a",
                sheenTop: "#a8ffffff",
                sheenBot: "#08ffffff",
                caret: "#2563eb",
                accent: "#2563eb",
                accentInk: "#ffffff",
                critical: "#c62828",
                orb1: "#bfdbfe",
                orb2: "#ddd6fe",
                orb3: "#fbcfe8"
            }
            : {
                light: false,
                surface: "#0b0d14",
                text: "#f4f6fb",
                muted: "#b8c0ce",
                plate: "#b8161a26",
                card: "#9e121622",
                dock: "#ad121622",
                rim: "#42ffffff",
                sheenTop: "#34ffffff",
                sheenBot: "#00ffffff",
                caret: "#93c5fd",
                accent: "#60a5fa",
                accentInk: "#08101e",
                critical: "#ff7b72",
                orb1: "#312e81",
                orb2: "#155e75",
                orb3: "#701a75"
            }
    }
}

function hex(value, fallback) {
    var text = str(value, "")
    return /^#[0-9a-fA-F]{6}$/.test(text) ? text.toLowerCase() : fallback
}

// a path inside the theme's directory: relative, no `..`, no scheme, plain characters; else ""
function path(value) {
    var text = str(value, "")
    if (text === "" || text.length > 128)
        return ""
    if (!/^[A-Za-z0-9_][A-Za-z0-9_. \/-]*$/.test(text))
        return ""
    var parts = text.split("/")
    for (var i = 0; i < parts.length; i++)
        if (parts[i] === "" || parts[i] === "." || parts[i] === "..")
            return ""
    return text
}

// the one mutable data file outside the root-owned theme tree
var backdropFile = "/usr/local/share/kanade-sddm-data/backdrop.png"

// a backdrop may be this fixed mutable data file, or a plain relative file shipped in the theme
function backdrop(value) {
    var text = str(value, "")
    if (text === backdropFile)
        return text
    return path(text)
}

// a family name: plain characters, not absurdly long; else ""
function family(value) {
    var text = str(value, "")
    return (text.length > 0 && text.length <= 64 && /^[A-Za-z0-9][A-Za-z0-9 _.+-]*$/.test(text)) ? text : ""
}

// the first of `wanted` that `installed` lists, else `last`
function pick(wanted, installed, last) {
    for (var i = 0; i < wanted.length; i++)
        if (wanted[i] !== "" && installed.indexOf(wanted[i]) >= 0)
            return wanted[i]
    return last
}

// a session index: the one named `wanted` (any case), else `last`, kept inside `names`
function session(wanted, names, last) {
    var want = str(wanted, "").toLowerCase()
    if (want !== "")
        for (var i = 0; i < names.length; i++)
            if (String(names[i]).toLowerCase() === want)
                return i
    var n = Math.floor(Number(last))
    if (!isFinite(n) || n < 0 || n >= names.length)
        return 0
    return n
}

// the date as the lock screen sets it, in English whatever the locale: "Friday, 16 October"
function date(now) {
    var days = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]
    var months = ["January", "February", "March", "April", "May", "June", "July", "August",
                  "September", "October", "November", "December"]
    return days[now.getDay()] + ", " + now.getDate() + " " + months[now.getMonth()]
}

// 24h "HH:MM", 12h "H:MM AM"
function time(now, clock24) {
    var minutes = now.getMinutes()
    var tail = (minutes < 10 ? "0" : "") + minutes
    var hours = now.getHours()
    if (clock24)
        return (hours < 10 ? "0" : "") + hours + ":" + tail
    return (hours % 12 === 0 ? 12 : hours % 12) + ":" + tail + (hours < 12 ? " AM" : " PM")
}

// how many of `typed` dots the field shows: as many as fit, `room` being what the caps lock
// arrow, layout label, and submit button take at its end
function fit(typed, width, inset, dot, pitch, room) {
    var space = width - inset * 2 - room
    var fits = Math.floor(Math.max(0, (space - dot * 2) / pitch)) + 1
    return Math.min(typed, fits)
}

// the soft shadow as stacked translucent layers whose alphas compose a gaussian edge of `blur`/3
// and `peak` opacity: [{grow, alpha}], outermost first
function shadow(blur, steps, peak) {
    var sigma = blur / 3
    var layers = []
    var previous = 0
    var erf = function (x) {
        var t = 1 / (1 + 0.3275911 * Math.abs(x))
        var y = 1 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592)
                * t * Math.exp(-x * x)
        return x >= 0 ? y : -y
    }
    for (var i = 0; i < steps; i++) {
        var grow = blur - (2 * blur) * i / (steps - 1)
        var target = peak * 0.5 * (1 + erf(-grow / (sigma * Math.SQRT2)))
        var alpha = previous >= 1 ? 0 : 1 - (1 - target) / (1 - previous)
        layers.push({ grow: grow, alpha: Math.max(0, Math.min(1, alpha)) })
        previous = target
    }
    return layers
}
