#!/usr/bin/env bash
# Installs the scanners of .github/workflows/security.yml, each at one version and one checksum, on x86_64 Linux.
#
#   scripts/security-tools.sh <dir> cargo-deny|gitleaks|zizmor|grype...
#
# To move one on: change its version, and take the new checksum from the release page on GitHub.
set -euo pipefail

dir=${1:?usage: security-tools.sh <dir> <tool>...}
shift
mkdir -p "$dir"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for tool in "$@"; do
    case $tool in
        cargo-deny)
            repository=EmbarkStudios/cargo-deny tag=0.22.3
            asset=cargo-deny-0.22.3-x86_64-unknown-linux-musl.tar.gz
            sha256=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c
            member=cargo-deny-0.22.3-x86_64-unknown-linux-musl/cargo-deny
            ;;
        gitleaks)
            repository=gitleaks/gitleaks tag=v8.30.1
            asset=gitleaks_8.30.1_linux_x64.tar.gz
            sha256=551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb
            member=gitleaks
            ;;
        zizmor)
            repository=zizmorcore/zizmor tag=v1.33.1
            asset=zizmor-x86_64-unknown-linux-gnu.tar.gz
            sha256=3e6a301c7a820a2501915f5a9de8c0486da82bdec7965f068477538a98743d43
            member=zizmor
            ;;
        grype)
            repository=anchore/grype tag=v0.124.0
            asset=grype_0.124.0_linux_amd64.tar.gz
            sha256=eac3d7bfde660dcf286c32da3e470e1dd957fe5fe31bf4b32967587b35fb28fe
            member=grype
            ;;
        *)
            echo "unknown tool: $tool" >&2
            exit 2
            ;;
    esac
    curl -fsSL --retry 3 -o "$work/$asset" "https://github.com/$repository/releases/download/$tag/$asset"
    echo "$sha256  $work/$asset" | sha256sum -c --quiet -
    tar -xzf "$work/$asset" -C "$work" "$member"
    install -m 755 "$work/$member" "$dir/$tool"
done
