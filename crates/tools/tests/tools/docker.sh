#!/bin/sh
# Stands in for `docker`. A link in the folder of the test points here, and everything it knows is in that folder. A container is a file
# with the id of its command. Files with the name `fail-<command>` or `hang-<command>` change what a command does.
folder=$(dirname "$0")
command=$1

line=
for argument; do
    line="$line$argument$(printf '\037')"
done
printf '%s\036' "$line" >>"$folder/calls"

if [ -f "$folder/hang-$command" ]; then
    echo $$ >"$folder/id-$command"
    exec sleep 20
fi
if [ -f "$folder/fail-$command" ]; then
    cat "$folder/fail-$command" >&2
    exit 7
fi

case $command in
run)
    previous=
    for argument; do
        [ "$previous" = --name ] && name=$argument
        previous=$argument
    done
    container="$folder/container-$name"
    if [ "$2" = -d ]; then
        if [ -f "$folder/slow-run" ]; then
            touch "$folder/loading"
            for _ in $(seq 200); do
                [ -f "$folder/loaded" ] && break
                sleep 0.05
            done
        fi
        touch "$container"
        echo abcdef1234567890
        exit 0
    fi
    # Without an empty input this waits.
    cat >"$folder/input"
    # The last argument is the command.
    sh -c "$argument" &
    echo $! >"$container"
    wait $!
    code=$?
    rm -f "$container"
    exit $code
    ;;
exec)
    if [ ! -f "$folder/container-$3" ]; then
        echo "No such container: $3" >&2
        exit 1
    fi
    shift 3
    # Never run this one: it ends all processes of a container, and here is none.
    if [ "$2" = -c ]; then
        [ ! -f "$folder/fail-end" ]
        exit
    fi
    exec "$@"
    ;;
kill)
    container="$folder/container-$4"
    kill -9 "$(cat "$container")"
    ;;
rm)
    rm -f "$folder/container-$3"
    ;;
version)
    echo 27.0.1
    ;;
esac
