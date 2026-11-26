#!/usr/bin/env sh
# Test double for the OCI runtime binary. Runs no command from the bundle.
set -eu
oci_root=''
if [ "${1:-}" = '--root' ]; then
    oci_root=$2
    shift 2
fi
if [ "${1:-}" = kill ]; then
    printf '%s\n' "$3" > "$oci_root/../containers/$2/signal"
    exit 0
fi
if [ "${1:-}" = delete ]; then
    test "$2" = '--force'
    rmdir -- "$oci_root/$3"
    exit 0
fi
if [ "${1:-}" = exec ]; then
    test "$2" = '--process' && test -f "$3" && grep -q '"rdocker-exec"' "$3"
    printf 'exec-stdout\n'
    printf 'exec-stderr\n' >&2
    exit 13
fi
pid_file=''
bundle=''
while [ "$#" -ne 0 ]; do
    case "$1" in
        --pid-file) pid_file=$2; shift 2 ;;
        --bundle|-b) bundle=$2; shift 2 ;;
        --root) shift 2 ;;
        *) shift ;;
    esac
done
test -n "$pid_file" && test -f "$bundle/config.json" && test -f "$bundle/rootfs/bin/busybox"
if grep -q '"rdocker-start-fail"' "$bundle/config.json"; then
    mkdir -- "$oci_root/${bundle##*/}"
    printf 'fixture refused startup\n' >&2
    exit 77
fi
printf '%s\n' "$$" > "$pid_file"
if grep -q '"rdocker-stop"' "$bundle/config.json"; then
    printf 'ready\n'
    for attempt in $(seq 1 120); do
        if [ -s "$bundle/signal" ]; then
            case "$(cat "$bundle/signal")" in
                USR1|SIGUSR1) exit 42 ;;
                KILL) exit 137 ;;
            esac
        fi
        sleep 0.1
    done
    exit 1
fi
if grep -q '"rdocker-hold"' "$bundle/config.json"; then
    sleep 4
fi
printf 'pid=1\n'
printf 'diagnostic\n' >&2
exit 7
