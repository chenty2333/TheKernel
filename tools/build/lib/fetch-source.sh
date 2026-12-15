#!/usr/bin/env bash
# All mirrors and cache hits must match the same repository pin.
verify_source() {
    printf '%s  %s\n' "$2" "$1" | sha256sum --check --status
}

fetch_source() (
    local archive=$1 digest=$2 timeout=$3 url download
    shift 3
    if [[ -f "$archive" ]]; then
        if verify_source "$archive" "$digest"; then
            return 0
        fi
        printf 'fetch: checksum mismatch for %s; refetching\n' "$archive" >&2
    fi

    # Keep partial transfers private, even when two builds share the cache.
    download=$(mktemp "$archive.tmp.XXXXXX") || return 1
    trap 'rm -f -- "$download"' EXIT
    for url in "$@"; do
        printf 'fetch: %s\n' "$url" >&2
        if ! curl --disable --fail --silent --show-error --location --proto '=https' \
                --tlsv1.2 --connect-timeout 10 --max-time "$timeout" \
                --output "$download" "$url"; then
            continue
        fi
        if ! verify_source "$download" "$digest"; then
            printf 'fetch: checksum mismatch for %s\n' "$url" >&2
            continue
        fi
        mv -T -- "$download" "$archive" || return 1
        return 0
    done
    printf 'fetch: FAIL: no verified source for %s\n' "${archive##*/}" >&2
    return 1
)
