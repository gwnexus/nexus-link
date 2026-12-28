#!/bin/sh
# Stand-in for the docker CLI in the log stream tests.
#   ps:   prints <dir>/ps-all (with -a) or <dir>/ps-running, where <dir> is
#         the compose directory from the label filter
#   logs: runs the script named by the last argument (the container name)
command=$1
shift
case $command in
ps)
    file=ps-running
    for arg in "$@"; do
        case $arg in
        -a) file=ps-all ;;
        label=*) dir=${arg##*=} ;;
        esac
    done
    cat "$dir/$file"
    ;;
logs)
    for name in "$@"; do :; done
    exec sh "$name" "$@"
    ;;
esac
