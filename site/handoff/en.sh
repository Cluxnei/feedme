#!/bin/sh
# What git and the tests know. The rest is for the agent.
echo "# Handoff"
echo
echo "Branch $(git branch --show-current), at: $(git log -1 --format='%h %s')"
echo
echo "## Not committed"
git status --short -- . ':!HANDOFF.md'
echo
echo "## The tests, last lines"
${TEST:-npm test} 2>&1 | tail -n 3
cat <<'END'

## Only you know this
- Done when:
- Next step:
- Decided, and why:
- Tried and dropped:
- Do not touch:
END
