#!/usr/bin/env bash
# Checks the companion crates that the engine is built from and that are published to crates.io
# beside it (the publishable members of the workspace: umbruch_derive, umbruch_paginate and
# umbruch_usvg), before they are released:
#
# - a version that is already on crates.io must not have changed since it was published: it would
#   not be published again, and the engine would be built against the stale crates.io copy. Bump
#   the version when it has;
# - the engine must require exactly the version in the repository, so that a bump is not left
#   with a requirement that still admits the old version.
#
# With SELECTION_FILE set, it also writes there the names of the workspace's publishable packages
# whose versions are not on crates.io yet, the engine included, one per line: what
# `cargo publish -p …` has to publish.
#
# Run by the Rust workflow on every pull request and push, so that a missing bump fails on the
# change that needs it, and by the crates.io workflow, which publishes the selection. Needs cargo,
# jq, curl, tar and diff.

set -euo pipefail
cd "$(dirname "$0")/.."

user_agent="umbruch release check (https://github.com/manuel-rhdt/umbruch)"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
status=0
selection=()

metadata=$(cargo metadata --format-version 1 --no-deps --locked)
target_dir=$(jq -r .target_directory <<< "$metadata")
# the engine: the package of the workspace root's manifest
root=$(jq -c '.workspace_root as $r | .packages[] | select(.manifest_path == ($r + "/Cargo.toml"))' <<< "$metadata")
root_name=$(jq -r .name <<< "$root")
root_version=$(jq -r .version <<< "$root")

# 200 if NAME VERSION is on crates.io (and downloaded to FILE when given), 404 if not
crates_io() {
    local name=$1 version=$2 out=${3:-/dev/null}
    curl -sSL -A "$user_agent" -o "$out" -w '%{http_code}' \
        "https://crates.io/api/v1/crates/${name}/${version}/download"
}

# the other members that can be published (`publish = false` reads as an empty list)
companions=$(jq -c --arg root "$root_name" \
    '.packages[] | select(.name != $root and (.publish == null or (.publish | length) > 0))' <<< "$metadata")

while read -r package; do
    name=$(jq -r .name <<< "$package")
    version=$(jq -r .version <<< "$package")
    dir=$(dirname "$(jq -r .manifest_path <<< "$package")")
    dir=${dir#"$PWD/"}

    required=$(jq -r --arg name "$name" \
        '[.dependencies[] | select(.name == $name and .kind == null) | .req] | first // ""' <<< "$root")
    if [ "$required" != "^${version}" ]; then
        echo "::error file=Cargo.toml::the engine requires ${name} \"${required#^}\", but ${dir}/Cargo.toml is version ${version}: require \"${version}\""
        status=1
    fi

    published="$scratch/published-$name"
    mkdir "$published"
    code=$(crates_io "$name" "$version" "$published/crate.tar.gz")
    case "$code" in
        200) ;;
        404)
            echo "${name} ${version} is not on crates.io yet: it will be published"
            selection+=("$name")
            continue ;;
        *) echo "::error::crates.io answered HTTP ${code} for ${name} ${version}"; status=1; continue ;;
    esac
    tar xzf "$published/crate.tar.gz" -C "$published"

    cargo package --quiet --no-verify --allow-dirty --locked -p "$name"
    packaged="$scratch/packaged-$name"
    mkdir "$packaged"
    tar xzf "$target_dir/package/${name}-${version}.crate" -C "$packaged"

    # The normalized Cargo.toml (which depends on the cargo version), Cargo.lock and the VCS info
    # are left out; Cargo.toml.orig, the manifest as written, is compared.
    if diff -r --exclude=Cargo.toml --exclude=Cargo.lock --exclude=.cargo_vcs_info.json \
            "$published/${name}-${version}" "$packaged/${name}-${version}"; then
        echo "${name} ${version} is on crates.io and unchanged"
    else
        echo "::error file=${dir}/Cargo.toml::${name} ${version} is on crates.io and ${dir}/ has changed since: bump its version (and the requirement in Cargo.toml)"
        status=1
    fi
done <<< "$companions"

code=$(crates_io "$root_name" "$root_version")
case "$code" in
    200) echo "${root_name} ${root_version} is on crates.io" ;;
    404) echo "${root_name} ${root_version} is not on crates.io yet: it will be published"; selection+=("$root_name") ;;
    *) echo "::error::crates.io answered HTTP ${code} for ${root_name} ${root_version}"; status=1 ;;
esac

if [ -n "${SELECTION_FILE:-}" ]; then
    : > "$SELECTION_FILE"
    for name in ${selection[@]+"${selection[@]}"}; do echo "$name" >> "$SELECTION_FILE"; done
fi
exit $status
