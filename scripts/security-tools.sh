#!/usr/bin/env bash
# Installs the scanners of .github/workflows/security.yml, each at one version and one checksum, on x86_64 Linux.
# gitleaks also on macOS, Windows and arm64, for the hooks of scripts/guard.sh.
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
            case $(uname -sm) in
                "Linux x86_64")
                    asset=gitleaks_8.30.1_linux_x64.tar.gz
                    sha256=551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb
                    ;;
                "Linux aarch64")
                    asset=gitleaks_8.30.1_linux_arm64.tar.gz
                    sha256=e4a487ee7ccd7d3a7f7ec08657610aa3606637dab924210b3aee62570fb4b080
                    ;;
                "Darwin arm64")
                    asset=gitleaks_8.30.1_darwin_arm64.tar.gz
                    sha256=b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5
                    ;;
                "Darwin x86_64")
                    asset=gitleaks_8.30.1_darwin_x64.tar.gz
                    sha256=dfe101a4db2255fc85120ac7f3d25e4342c3c20cf749f2c20a18081af1952709
                    ;;
                MINGW64*x86_64 | MSYS*x86_64)
                    asset=gitleaks_8.30.1_windows_x64.zip
                    sha256=d29144deff3a68aa93ced33dddf84b7fdc26070add4aa0f4513094c8332afc4e
                    ;;
                *)
                    echo "no gitleaks for $(uname -sm): install it yourself, and have it in PATH" >&2
                    exit 2
                    ;;
            esac
            member=gitleaks
            case $asset in *.zip) member=gitleaks.exe ;; esac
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
    # GitHub refuses a download now and then, with a 403 too, which --retry alone takes for an answer.
    curl -fsSL --retry 5 --retry-all-errors -o "$work/$asset" "https://github.com/$repository/releases/download/$tag/$asset"
    if command -v sha256sum >/dev/null; then
        echo "$sha256  $work/$asset" | sha256sum -c --quiet -
    else
        echo "$sha256  $work/$asset" | shasum -a 256 -c - >/dev/null # macOS
    fi
    case $asset in
        # Git for Windows has no unzip, and its tar knows no zip; the one of Windows does.
        *.zip) (cd "$work" && "$SYSTEMROOT/System32/tar.exe" -xf "$asset" "$member") ;;
        *) tar -xzf "$work/$asset" -C "$work" "$member" ;;
    esac
    case $member in *.exe) tool=$tool.exe ;; esac
    # A program that is running cannot be written over, only replaced.
    install -m 755 "$work/$member" "$dir/.new-$tool"
    mv -f "$dir/.new-$tool" "$dir/$tool"
done
