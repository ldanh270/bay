#!/bin/sh
# Some Cargo dependencies copy permissions during the build, which DrvFS can reject.
set -eu

cargo=$1
output=$2
shift 2

target=x86_64-unknown-linux-gnu
repo_key=$(pwd -P | sha256sum | cut -d ' ' -f 1)
build_dir=${XDG_CACHE_HOME:-$HOME/.cache}/bay/windows-setup/$repo_key

"$cargo" build -p bay -p bayd --target "$target" --target-dir "$build_dir" "$@"
mkdir -p "$output"
for binary in bay bayd; do
    staging="$output/$binary.$$.new"
    cat "$build_dir/$target/release/$binary" > "$staging"
    mv -f -- "$staging" "$output/$binary"
done
