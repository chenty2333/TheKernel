#!/usr/bin/env bash
# The package byte pins and the Fedora release key are independent checks.
# Fingerprint: https://fedoraproject.org/security/
FEDORA44_FINGERPRINT=36F612DCF27F7D1A48A835E4DBFCF71C6D9F90A6
FEDORA44_GLIBC_RELEASE=2.43-8.fc44
FEDORA44_GLIBC_SHA256=84f0af455b8f541ead8ae4b74c220563babd9980dbd308226b90a22d6144ea14

fedora44_init_trust() {
    local trust=$1
    local key=/etc/pki/rpm-gpg/RPM-GPG-KEY-fedora-44-primary
    mkdir -m 0700 "$trust/gpg" "$trust/rpmdb" || return 1
    if [ ! -r "$key" ]; then
        key=$trust/fedora.gpg
        curl --fail --location --retry 3 --output "$key" \
            https://fedoraproject.org/fedora.gpg || return 1
    fi
    # The official bundle contains several releases. Export only the pinned
    # key, and do not let the host's rpm database supply other trusted keys.
    gpg --no-options --batch --quiet --homedir "$trust/gpg" --import "$key" || return 1
    gpg --no-options --batch --homedir "$trust/gpg" --armor --export "$FEDORA44_FINGERPRINT" \
        > "$trust/fedora44.gpg" || return 1
    [ -s "$trust/fedora44.gpg" ] || return 1
    FEDORA44_RPMDB=$trust/rpmdb
    rpmkeys --dbpath "$FEDORA44_RPMDB" --import "$trust/fedora44.gpg"
}

fedora44_verify_rpm() {
    local rpm=$1 sha=$2
    printf '%s  %s\n' "$sha" "$rpm" | sha256sum --check --status || {
        printf 'Fedora RPM does not match the pinned bytes: %s\n' "$rpm" >&2
        return 1
    }
    # A digest-only (unsigned) RPM must not pass even if it matches a hash.
    rpmkeys --define '_pkgverify_level all' --dbpath "$FEDORA44_RPMDB" --checksig "$rpm" >&2
}

fetch_fedora44_rpm() {
    local package=$1 release=$2 sha=$3
    local source=$package
    case "$package" in
        glibc-devel) source=glibc ;;
        cpp|libatomic|libgcc) source=gcc ;;
        libzstd) source=zstd ;;
        zlib-ng-compat) source=zlib-ng ;;
    esac
    local file="$package-$release.x86_64.rpm"
    local path="$SOURCE_CACHE/rpm/$file"
    if [ -f "$path" ]; then
        fedora44_verify_rpm "$path" "$sha" || return 1
    else
        mkdir -p "$SOURCE_CACHE/rpm" || return 1
        local download
        download=$(mktemp "$SOURCE_CACHE/rpm/.$file.XXXXXX") || return 1
        # Koji's ordinary build path can contain unsigned packages; use the
        # signed path so exact pins remain usable after mirror rotation.
        if ! curl --fail --location --retry 3 --output "$download" \
            "https://kojipkgs.fedoraproject.org/packages/$source/${release%%-*}/${release#*-}/data/signed/6d9f90a6/x86_64/$file" ||
            ! fedora44_verify_rpm "$download" "$sha"; then
            rm -f -- "$download"
            return 1
        fi
        mv -- "$download" "$path" || return 1
    fi
    printf '%s\n' "$path"
}
