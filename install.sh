#!/usr/bin/env bash
set -euo pipefail

# Distinguish an unpublished asset from a network or server failure.
download_asset() {
    local status
    if status=$(curl -fsSL -o "$1" -w '%{http_code}' "$2"); then
        return 0
    fi
    if [[ $status == 404 ]]; then
        return 44
    fi
    return 1
}

install_umbruch() (
    staging_dir=''
    platform="$(uname -s)/$(uname -m)"
    case "$platform" in
        # A glibc system with the fontconfig runtime gets the build that links fontconfig, which
        # finds fonts the way the other programs on the system do. Anywhere else, and on musl, the
        # static build is used: it needs no shared library at all.
        Linux/x86_64)
            if ldd --version 2>&1 | grep -i musl >/dev/null || ! ldconfig -p 2>/dev/null | grep 'libfontconfig\.so' >/dev/null; then
                target=x86_64-unknown-linux-musl
            else
                target=x86_64-unknown-linux-gnu
            fi
            ;;
        Darwin/arm64) target=aarch64-apple-darwin ;;
        *)
            printf 'Umbruch has no shell installer for %s.\n' "$platform" >&2
            return 1
            ;;
    esac

    releases=https://github.com/manuel-rhdt/umbruch/releases
    release_url=$(curl -fsSL -o /dev/null -w '%{url_effective}' "$releases/latest")
    tag=${release_url##*/}
    if [[ $release_url != "$releases/tag/$tag" || ! $tag =~ ^v[0-9][a-zA-Z0-9._+-]*$ ]]; then
        printf 'Could not determine the latest Umbruch release.\n' >&2
        return 1
    fi
    install_dir="$HOME/.local/bin"
    download_dir=$(mktemp -d)
    trap 'rm -rf -- "$download_dir"; if [[ -n $staging_dir ]]; then rm -rf -- "$staging_dir"; fi' EXIT

    while :; do
        archive="umbruch-$tag-$target.tar.gz"
        if download_asset "$download_dir/$archive" "$releases/download/$tag/$archive" &&
           download_asset "$download_dir/$archive.sha256" "$releases/download/$tag/$archive.sha256"; then
            :
        else
            if [[ $? == 44 && $target == x86_64-unknown-linux-gnu ]]; then
                printf 'GNU build files are unavailable for %s; trying the static Linux build.\n' "$tag" >&2
                target=x86_64-unknown-linux-musl
                continue
            fi
            return 1
        fi

        read -r checksum _ < "$download_dir/$archive.sha256"
        if [[ ! $checksum =~ ^[[:xdigit:]]{64}$ ]]; then
            printf 'Invalid SHA-256 checksum for %s.\n' "$archive" >&2
            return 1
        fi
        (
            cd "$download_dir"
            if [[ $target == aarch64-apple-darwin ]]; then
                printf '%s  %s\n' "$checksum" "$archive" | shasum -a 256 -c -
            else
                printf '%s  %s\n' "$checksum" "$archive" | sha256sum -c -
            fi
        )

        if [[ -z $staging_dir ]]; then
            mkdir -p "$install_dir"
            if [[ -d $install_dir/umbruch ]]; then
                printf 'Cannot install Umbruch because %s is a directory.\n' "$install_dir" >&2
                return 1
            fi
            staging_dir=$(mktemp -d "$install_dir/.umbruch.XXXXXXXX")
        fi
        tar -xOzf "$download_dir/$archive" "umbruch-$tag-$target/umbruch" > "$staging_dir/umbruch"
        chmod 755 "$staging_dir/umbruch"

        # Older GNU releases may need a newer glibc than the host has.
        if [[ $target == x86_64-unknown-linux-gnu ]] && ! "$staging_dir/umbruch" --version >/dev/null; then
            printf 'The GNU build could not start; trying the static Linux build.\n' >&2
            target=x86_64-unknown-linux-musl
            continue
        fi
        break
    done
    mv -f "$staging_dir/umbruch" "$install_dir/"
    printf 'Installed Umbruch %s to %s/umbruch\n' "$tag" "$install_dir"
    case ":${PATH:-}:" in
        *":$install_dir:"*) ;;
        *) printf 'Add %s to PATH to run umbruch by name.\n' "$install_dir" ;;
    esac
)

# Run only after Bash has read the complete installer function.
install_umbruch
