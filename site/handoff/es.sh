#!/bin/sh
# Lo que saben git y las pruebas. El resto lo escribe el agente.
echo "# Traspaso"
echo
echo "Rama $(git branch --show-current), en: $(git log -1 --format='%h %s')"
echo
echo "## Sin commit"
git status --short -- . ':!HANDOFF.md'
echo
echo "## Las pruebas, últimas líneas"
${TEST:-npm test} 2>&1 | tail -n 3
cat <<'END'

## Solo tú sabes esto
- Terminado cuando:
- Siguiente paso:
- Decidido, y por qué:
- Probado y descartado:
- No tocar:
END
