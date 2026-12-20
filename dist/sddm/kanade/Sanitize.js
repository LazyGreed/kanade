// Reads of theme.conf values. Every one takes whatever the config holds (undefined, an empty or a
// garbage string, a number) and gives back a usable value: a bad value must never break the screen.
.pragma library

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

// Clean frosted-glass palette per finish (mono, paper, blur) and tone (dark, light).
function palette(finish, tone) {
    var light = str(tone, "").toLowerCase() === "light"
    switch (str(finish, "").toLowerCase()) {
    case "paper":
        return light
            ? {
                light: true,
                surface: "#f3f2ec",
                text: "#141619",
                muted: "#52575e",
                plate: "#99ffffff",
                rim: "#30141619",
                focusRim: "#80485bff",
                caret: "#485bff",
                accent: "#485bff",
                accentInk: "#ffffff",
                critical: "#c62828",
                orb1: "#dbeafe",
                orb2: "#fef3c7"
            }
            : {
                light: false,
                surface: "#121417",
                text: "#f5f5f0",
                muted: "#c5c9cf",
                plate: "#26ffffff",
                rim: "#38ffffff",
                focusRim: "#85ffffff",
                caret: "#f5f5f0",
                accent: "#8ea0ff",
                accentInk: "#101218",
                critical: "#ff7b72",
                orb1: "#252c48",
                orb2: "#1c3144"
            }
    case "blur":
        return light
            ? {
                light: true,
                surface: "#ecf0f6",
                text: "#0f1218",
                muted: "#3b424f",
                plate: "#8cffffff",
                rim: "#55ffffff",
                focusRim: "#903563e9",
                caret: "#2563eb",
                accent: "#2563eb",
                accentInk: "#ffffff",
                critical: "#c02626",
                orb1: "#bfdbfe",
                orb2: "#ddd6fe"
            }
            : {
                light: false,
                surface: "#0a0d14",
                text: "#f7f8fb",
                muted: "#cfd5e0",
                plate: "#24ffffff",
                rim: "#3dffffff",
                focusRim: "#8cffffff",
                caret: "#ffffff",
                accent: "#ffffff",
                accentInk: "#0e1118",
                critical: "#ff7a70",
                orb1: "#1e2948",
                orb2: "#16334a"
            }
    default:
        return light
            ? {
                light: true,
                surface: "#eff1f5",
                text: "#14161a",
                muted: "#4c525d",
                plate: "#94ffffff",
                rim: "#2b14161a",
                focusRim: "#7514161a",
                caret: "#14161a",
                accent: "#14161a",
                accentInk: "#ffffff",
                critical: "#c62828",
                orb1: "#dbeafe",
                orb2: "#e2e8f0"
            }
            : {
                light: false,
                surface: "#0d0f14",
                text: "#f7f8fa",
                muted: "#cdd3dc",
                plate: "#24ffffff",
                rim: "#38ffffff",
                focusRim: "#85ffffff",
                caret: "#ffffff",
                accent: "#ffffff",
                accentInk: "#0f1117",
                critical: "#ff7b72",
                orb1: "#1e2438",
                orb2: "#1a2b3c"
            }
    }
}

function hex(value, fallback) {
    var text = str(value, "")
    return /^#[0-9a-fA-F]{6}$/.test(text) ? text.toLowerCase() : fallback
}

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

var backdropFile = "/usr/local/share/kanade-sddm-data/backdrop.png"

function backdrop(value) {
    var text = str(value, "")
    if (text === backdropFile)
        return text
    return path(text)
}

function family(value) {
    var text = str(value, "")
    return (text.length > 0 && text.length <= 64 && /^[A-Za-z0-9][A-Za-z0-9 _.+-]*$/.test(text)) ? text : ""
}

function pick(wanted, installed, last) {
    for (var i = 0; i < wanted.length; i++)
        if (wanted[i] !== "" && installed.indexOf(wanted[i]) >= 0)
            return wanted[i]
    return last
}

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

function date(now) {
    var days = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]
    var months = ["January", "February", "March", "April", "May", "June", "July", "August",
                  "September", "October", "November", "December"]
    return days[now.getDay()] + ", " + now.getDate() + " " + months[now.getMonth()]
}

function time(now, clock24) {
    var minutes = now.getMinutes()
    var tail = (minutes < 10 ? "0" : "") + minutes
    var hours = now.getHours()
    if (clock24)
        return (hours < 10 ? "0" : "") + hours + ":" + tail
    return (hours % 12 === 0 ? 12 : hours % 12) + ":" + tail + (hours < 12 ? " AM" : " PM")
}

function fit(typed, width, inset, dot, pitch, room) {
    var space = width - inset * 2 - room
    var fits = Math.floor(Math.max(0, (space - dot * 2) / pitch)) + 1
    return Math.min(typed, fits)
}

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
