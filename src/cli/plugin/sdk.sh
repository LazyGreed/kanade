# POSIX shell builtins only. Keep scratch values in function arguments.
_kanade_string() {
    printf '"'
    while [ -n "$1" ]; do
        set -- "$1" "${1#?}"
        set -- "$2" "${1%"$2"}"
        case $2 in '"'|'\') printf '\\' ;; esac
        printf '%s' "$2"
    done
    printf '"'
}

kanade_widget() {
    [ "$#" -ge 3 ] && [ "$#" -le 5 ] || return 2
    case $2 in ''|*[!0-9]*) return 2 ;; esac
    if [ "$#" -eq 5 ]; then
        case $5 in ''|*[!0-9]*) return 2 ;; esac
    fi
    printf '{"version":1,"widget":{"id":'
    _kanade_string "$1"
    printf ',"seconds":%s,"text":' "$2"
    _kanade_string "$3"
    if [ "$#" -ge 4 ]; then
        printf ',"value":'
        _kanade_string "$4"
    fi
    if [ "$#" -eq 5 ]; then printf ',"percent":%s' "$5"; fi
    printf '}}\n'
}

kanade_island() {
    [ "$#" -eq 2 ] || return 2
    printf '{"version":1,"island":{"id":'
    _kanade_string "$1"
    printf ',"title":'
    _kanade_string "$2"
    printf '}}\n'
}
