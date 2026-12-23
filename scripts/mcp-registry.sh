#!/bin/bash
# Checks server.json for a released version with the MCP Registry's own tool, and with --publish sends it. Publishing
# works only in GitHub Actions, whose identity is what the registry trusts. A published version is there for good.
#
# Usage: scripts/mcp-registry.sh <version> [--publish]
set -euo pipefail
version=$1 publish=${2:-}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a released version: $version" >&2; exit 1; }
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

release=https://github.com/modelcontextprotocol/registry/releases/download/v1.8.41
curl -fsSL -o "$work/publisher.tar.gz" "$release/mcp-publisher_linux_amd64.tar.gz"
echo "19c312e8ca959461cdcd66dd64439a0cbfba0ba0ad546faf9ab2b69d66955821  $work/publisher.tar.gz" | sha256sum --check --quiet
tar -xzf "$work/publisher.tar.gz" -C "$work" mcp-publisher

jq --arg version "$version" \
    '.version = $version | .packages[0].identifier = "ghcr.io/cluxnei/feedme:" + $version' server.json >"$work/server.json"
cd "$work"
./mcp-publisher validate
if [ "$publish" = --publish ]; then
    ./mcp-publisher login github-oidc
    ./mcp-publisher publish
fi
