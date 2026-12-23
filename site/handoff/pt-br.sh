#!/bin/sh
# O que o git e os testes sabem. O resto é com o agente.
echo "# Passagem de trabalho"
echo
echo "Branch $(git branch --show-current), em: $(git log -1 --format='%h %s')"
echo
echo "## Fora de commit"
git status --short -- . ':!HANDOFF.md'
echo
echo "## Os testes, últimas linhas"
${TEST:-npm test} 2>&1 | tail -n 3
cat <<'END'

## Só você sabe
- Pronto quando:
- Próximo passo:
- Decidido, e por quê:
- Tentado e abandonado:
- Não mexer em:
END
