#!/usr/bin/env bash
# Checks the crates that umbruch is built from and publishes to crates.io (umbruch_derive,
# umbruch_paginate, umbruch_usvg) before they are released:
#
# - a version that is already on crates.io must not have changed since it was published, or the
#   crates.io workflow would skip it and publish the engine against the stale copy: bump the
#   version when it has;
# - the engine (Cargo.toml) must require exactly the version in the repository, so that a bump is
#   not left with a requirement that still admits the old version.
#
# Run by the Rust workflow on every pull request and push, so that a missing bump fails on the
# change that needs it, and by the crates.io workflow before it publishes anything. Needs cargo,
# curl, tar and diff; run it from the repository root.

set -euo pipefail

user_agent="umbruch sub-crate check (https://github.com/manuel-rhdt/umbruch)"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
status=0

# the first `version = "…"` of a manifest: the package's own
package_version() {
    sed -n 's/^version = "\(.*\)"$/\1/p' "$1" | head -1
}

# directory, crate name, and the dependency key under which Cargo.toml requires it
for entry in umbruch_derive:umbruch_derive:umbruch_derive \
             umbruch_paginate:umbruch_paginate:umbruch_paginate \
             svg:umbruch_usvg:usvg; do
    IFS=: read -r dir name key <<< "$entry"
    version=$(package_version "$dir/Cargo.toml")

    required=$(sed -n "s/^${key} = {.*version = \"\\([^\"]*\\)\".*/\\1/p" Cargo.toml | head -1)
    if [ "$required" != "$version" ]; then
        echo "::error file=Cargo.toml::Cargo.toml requires ${name} \"${required}\", but ${dir}/Cargo.toml is version ${version}: require \"${version}\""
        status=1
    fi

    published="$scratch/published-$name"
    mkdir "$published"
    code=$(curl -sSL -A "$user_agent" -o "$published/crate.tar.gz" -w '%{http_code}' \
        "https://crates.io/api/v1/crates/${name}/${version}/download")
    case "$code" in
        200) ;;
        404) echo "${name} ${version} is not on crates.io yet: it will be published"; continue ;;
        *) echo "::error::crates.io answered HTTP ${code} for ${name} ${version}"; status=1; continue ;;
    esac
    tar xzf "$published/crate.tar.gz" -C "$published"

    cargo package --quiet --no-verify --allow-dirty --manifest-path "$dir/Cargo.toml"
    packaged="$scratch/packaged-$name"
    mkdir "$packaged"
    tar xzf "$dir/target/package/${name}-${version}.crate" -C "$packaged"

    # The normalized Cargo.toml (which depends on the cargo version), Cargo.lock and the VCS info
    # are left out; Cargo.toml.orig, the manifest as written, is compared.
    if diff -r --exclude=Cargo.toml --exclude=Cargo.lock --exclude=.cargo_vcs_info.json \
            "$published/${name}-${version}" "$packaged/${name}-${version}"; then
        echo "${name} ${version} is on crates.io and unchanged"
    else
        echo "::error file=${dir}/Cargo.toml::${name} ${version} is on crates.io and ${dir}/ has changed since: bump its version (and the requirement in Cargo.toml)"
        status=1
    fi
done

exit $status
