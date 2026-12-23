#!/usr/bin/env bash
# Fails when an exception of the security checks is past its date: each says "until YYYY-MM-DD".
set -euo pipefail
cd "$(dirname "$0")/.."

today=$(date -u +%F)
expired=0
while IFS=: read -r file line until; do
    if [[ ${until#until } < $today ]]; then
        echo "$file:$line: expired, $until"
        expired=1
    fi
done < <(grep -HnoE 'until [0-9]{4}-[0-9]{2}-[0-9]{2}' \
    deny.toml .grype.yaml .gitleaks.toml .guard-exceptions .github/zizmor.yml)
exit $expired
