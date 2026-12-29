"""The demo's texts in Spanish. scripts/seed-demo.py has what they hang on."""

AGENTS = {
    "api": "codex-api",
    "web": "claude-web",
    "qa": "gemini-qa",
    "legacy": "migracion-catalogo-antiguo-2026",
}

REVIEW = "En revisión"
WAITING = "En espera de la paquetería"
SECOND_BOARD = "Infraestructura"

CARRIERS = """Precios por zona de entrega, confirmados con cada paquetería.

| Paquetería | Capital | Centro | Bajío | Norte | Occidente | Golfo | Península | Plazo máximo | Rastreo | Seguro |
|---|---|---|---|---|---|---|---|---|---|---|
| Correo ordinario | $62.00 | $62.00 | $62.00 | $62.00 | $62.00 | $62.00 | $62.00 | 12 días hábiles | no | hasta $300 |
| Correo exprés | $118.00 | $129.00 | $141.00 | $165.00 | $152.00 | $158.00 | $189.00 | 3 días hábiles | sí | hasta $1,000 |
| Balsa Envíos | $54.00 | $68.00 | $79.00 | $96.00 | $88.00 | sin servicio | sin servicio | 6 días hábiles | por webhook | hasta $2,000 |
| Mensajero propio | $45.00 | sin servicio | sin servicio | sin servicio | sin servicio | sin servicio | sin servicio | el mismo día | no | no |

## Si hay empate

Entre dos opciones con el mismo precio, gana la más rápida. Si el empate sigue, gana la que avisa por
webhook, porque así no hay que preguntar cada hora.

## Lo que falta

- [x] Precios del Occidente
- [x] Seguro de Balsa Envíos
- [ ] Códigos postales de las islas
"""

EVENTS = """Cada cambio en un pedido se convierte en un evento, y los demás servicios reaccionan a él. Nadie lee
la tabla de otro servicio.

```json
{ "id": "evt_01J9Z3NDEKTSV4RRFFQ69G5FAV", "type": "order.paid", "order": 48213, "amount": { "total": 18900, "currency": "MXN" }, "source": "payment-webhook", "attempt": 1 }
```

| Evento | Lo publica | Lo escucha |
|---|---|---|
| `order.created` | tienda | inventario |
| `order.paid` | pagos | inventario, envíos |
| `order.shipped` | envíos | tienda |

## Reintentos

Un consumidor que falla recibe el evento otra vez después de 1, 5 y 30 minutos. Por eso **cada consumidor
guarda el `id`** e ignora lo que ya vio.

## Firma

El encabezado `X-Marea-Signature` lleva el HMAC-SHA256 del cuerpo:

```sh
printf '%s' "$BODY" | openssl dgst -sha256 -hmac "$WEBHOOK_SECRET" -binary | base64 | tr '+/' '-_' | tr -d '=' | diff - <(echo "$SIGNATURE") && echo "la firma coincide"
```

Consulta también [[base-de-datos]] y [[falla-del-webhook-de-pagos]].
"""

LOAD = """Mil visitantes a la vez durante diez minutos, contra una copia del catálogo de producción.

| Ruta | p50 | p95 | p99 | Errores |
|---|---|---|---|---|
| `/` | 38 ms | 91 ms | 140 ms | 0 |
| `/buscar` | 120 ms | 840 ms | 2.3 s | 0.4 % |
| `/carrito` | 45 ms | 110 ms | 210 ms | 0 |

## Conclusión

La búsqueda es el cuello de botella: sin un índice en `editorial`, cada filtro lee la tabla completa. Con el
índice, el p95 bajó a 95 ms en la misma prueba.

## Para repetirla

```sh
k6 run --vus 1000 --duration 10m scripts/carga/buscar.js --env BASE_URL=https://pruebas.librosmarea.example --summary-trend-stats "p(50),p(95),p(99)"
```
"""

INCIDENT = """El día 14, entre las 9:12 y las 10:05, 37 pedidos siguieron pendientes después de pagados.

## Cronología

1. **9:12** El proveedor empezó a enviar la firma en base64url.
2. **9:31** Saltó la alerta de pedidos detenidos.
3. **9:50** La causa apareció en el registro:

```
ERROR firma no válida recibida=dGhpcyBpcyBub3QgYSByZWFsIHNpZ25hdHVyZSBidXQgaXQgaXMgbG9uZw esperada=dGhpcyBpcyBub3QgYSByZWFsIHNpZ25hdHVyZSBidXQgaXQgaXMgbG9uZw== pedido=48213
```

4. **10:05** Corrección publicada, y los eventos perdidos procesados de nuevo.

## Causa

Comparábamos el texto de la firma, no sus bytes. El `=` del final ya no estaba.

## Qué cambia

> Una firma se compara decodificada, en tiempo constante y con una prueba para cada variante.

El contrato completo está en [[eventos]].
"""

PAGES = {
    "inicio": {
        "title": "Empieza aquí",
        "labels": ["guía"],
        "body": "Libros Marea vende libros usados por internet. Los agentes escriben el código; las personas "
        "siguen el trabajo, comentan y deciden.\n\n"
        "- [[arquitectura]]: las partes del sistema\n- [[deploy]]: cómo publicar\n"
        "- [[glosario]]: qué significa aquí cada palabra\n- [[plan-de-marketing]]\n",
    },
    "arquitetura": {
        "title": "Arquitectura",
        "labels": ["arquitectura"],
        "body": "Cuatro servicios pequeños y una base de datos.\n\n```\ntienda ──► pagos ──► envíos\n  │                    │\n"
        "  └───► inventario ◄───┘\n```\n\nSe comunican por [[eventos]]. La tienda nunca espera la respuesta de "
        "otro servicio.\n",
    },
    "eventos": {"title": "Eventos", "labels": ["api", "arquitectura"], "body": EVENTS},
    "banco": {
        "title": "Base de datos",
        "labels": ["infra"],
        "body": "PostgreSQL 17, un esquema por servicio.\n\n## Convenciones\n\n- El dinero en centavos, como `bigint`.\n"
        "- Todas las tablas tienen `created_at` y `updated_at`.\n- Una migración publicada nunca se edita.\n\n## Índices que importan\n\n"
        "```sql\ncreate index concurrently libros_por_editorial_y_disponibilidad_idx on catalogo.libros (editorial_id, disponible, precio_en_centavos) where retirado_en is null;\n```\n",
    },
    "busca": {
        "title": "Búsqueda del catálogo: tokenización, sinónimos, acentos y el orden de los resultados",
        "labels": ["api", "búsqueda"],
        "body": "La búsqueda ignora acentos y mayúsculas, y entiende un ISBN con guiones o sin ellos.\n\n### Orden\n\n"
        "1. Título exacto\n2. Autor\n3. Editorial\n\n### Sinónimos\n\n`cómic` encuentra `novela gráfica`, y `bolsillo` encuentra `tapa blanda`.\n",
    },
    "sinonimos": {
        "title": "Lista de sinónimos",
        "body": "| Término | También encuentra |\n|---|---|\n| cómic | novela gráfica, manga |\n| bolsillo | tapa blanda |\n"
        "| niños | infantil, primeros lectores |\n",
    },
    "operacao": {"title": "Operación", "body": "Qué hacer cuando el sistema ya está en marcha.\n"},
    "deploy": {
        "title": "Deploy",
        "labels": ["guía", "infra"],
        "body": "1. La rama pasa la CI.\n2. `just release` construye la imagen y cambia el contenedor.\n"
        "3. La prueba rápida se ejecuta sola.\n\n## Volver atrás\n\n```sh\njust release --image ghcr.io/librosmarea/tienda@sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\n```\n",
    },
    "alertas": {
        "title": "Las alertas y qué significa cada una",
        "labels": ["infra"],
        "body": "## Pedidos detenidos\n\nMás de cinco pedidos pagados y sin enviar en 30 minutos. Empieza por el webhook.\n\n"
        "## La cola crece\n\nUn consumidor está caído. Mira cuál es en `/admin/colas`.\n",
    },
    "frete": {"title": "Precios de envío", "labels": ["envíos"], "body": CARRIERS},
    "decisoes": {"title": "Decisiones", "body": "Una página por decisión, con lo que se descartó y por qué.\n"},
    "sem-app": {
        "title": "Sin aplicación propia en 2027",
        "labels": ["decisión"],
        "body": "El sitio instalable cubre lo que pidieron los clientes: avisos de entrega y un inicio rápido.\n\n"
        "**Descartado:** una aplicación nativa, por el costo de dos versiones por semana.\n",
    },
    "pagamento": {
        "title": "Un solo proveedor de pagos",
        "labels": ["decisión", "pagos"],
        "body": "Dos proveedores duplicarían las pruebas y la conciliación. Lo revisamos si la comisión pasa del 4 %.\n",
    },
    "glossario": {
        "title": "Glosario",
        "labels": ["guía"],
        "body": "**Lote**: una caja de libros comprados de una vez.\n\n**Estado**: de 1 (muy gastado) a 5 (como nuevo).\n\n"
        "**Reserva**: un libro apartado durante 30 minutos mientras el cliente paga.\n",
    },
    "antigo": {
        "title": "Deploy en el servidor antiguo",
        "body": "Copia los archivos por FTP y reinicia Apache.\n",
    },
    "carga": {"title": "Informe de carga de la búsqueda", "labels": ["búsqueda", "informe"], "body": LOAD},
    "incidente": {"title": "Falla del webhook de pagos", "labels": ["incidente", "pagos"], "body": INCIDENT},
    "acessibilidade": {
        "title": "Auditoría de accesibilidad del pago",
        "labels": ["informe", "sitio"],
        "body": "Ocho problemas, y dos de ellos impiden comprar con un lector de pantalla.\n\n1. El campo del código postal no tiene nombre.\n"
        "2. El error de la tarjeta de crédito no se anuncia.\n3. El foco se pierde al abrir el resumen.\n\nLos demás son de contraste.\n",
    },
    "concorrentes": {
        "title": "Cómo muestran otras librerías de usados el estado de un libro, con lo que vale la pena copiar y lo que confunde a quien compra",
        "labels": ["investigación"],
        "body": "Casi todas usan una escala con palabras. Solo una muestra una foto del ejemplar, y es la que más convence.\n",
    },
}

LEGACY_LOG = """La importación se detiene en el lote 312. El registro que falla:

```
thread 'importador' panicked at 'valor inesperado: LIBRO_USADO_TAPA_DURA_SIN_SOBRECUBIERTA_CON_DEDICATORIA_EN_LA_PORTADILLA', src/importador/estado_del_libro.rs:214:17
```

El archivo está en `s3://librosmarea-antiguo/exportaciones/2026/12/catalogo-completo-con-imagenes-e-historial-de-precios.parquet`.
"""

CARDS = {
    "pix": {
        "title": "Aceptar Apple Pay al pagar",
        "description": "El cliente paga con un toque, y la página avisa sola cuando llega el pago.\n\n"
        "- [x] Crear el cobro\n- [x] Mostrar el botón\n- [ ] Vencer a los 30 minutos, junto con la reserva\n\n"
        "El evento es `order.paid`, descrito en [[eventos]].",
        "labels": ["pagos", "sitio"],
        "comments": [("web", "El botón está listo. Falta el vencimiento: usaré los mismos 30 minutos de la reserva."),
                     ("api", "`order.expired` ya se publica. Solo tienes que escucharlo.")],
    },
    "legado": {
        "title": "Importar los 48 mil libros del catálogo antiguo sin perder fotos, historial de precios ni dedicatorias escritas a mano",
        "description": LEGACY_LOG, "labels": ["antiguo", "datos"],
        "comments": [("legacy", "Lotes 1 a 311 importados: 31,100 libros, ninguna foto perdida."),
                     ("qa", "Comparé 200 al azar con el sistema antiguo. Dos tienen mal el precio: "
                      "`9788437604947` y `9780141439518`.")],
    },
    "indice": {
        "title": "Indexar la búsqueda por editorial",
        "description": "Sin el índice, cada filtro lee la tabla completa. Los números están en el informe.",
        "labels": ["api", "búsqueda"],
        "comments": [("api", "El p95 pasó de 840 ms a 95 ms. La migración está en revisión.")],
    },
    "leitor": {
        "title": "Un pago que funcione con lector de pantalla",
        "description": "Los dos problemas que impiden comprar, de la [[auditoria-de-accesibilidad-del-pago]].",
        "labels": ["accesibilidad", "sitio"],
    },
    "etiqueta": {
        "title": "Imprimir la etiqueta de Balsa Envíos",
        "labels": ["envíos"],
        "description": "Su API devuelve un PDF en A4. Necesitamos 10 × 15 cm.",
    },
    "avisos": {
        "title": "Avisar al cliente cuando el pedido salga a reparto",
        "labels": ["envíos", "sitio"],
        "description": "Una notificación del navegador, para quienes aceptaron recibirlas.",
    },
    "rastreio": {
        "title": "Página de seguimiento del pedido", "labels": ["envíos", "sitio"],
        "description": "Una línea de tiempo con cada `order.*`, del pago a la entrega.",
    },
    "conciliacao": {
        "title": "Conciliar los pagos con el estado de cuenta",
        "labels": ["pagos"], "description": "Una vez al día, con un informe de lo que no coincide.",
    },
    "fotos": {
        "title": "Mostrar una foto del ejemplar, no la portada genérica", "labels": ["catálogo", "sitio"],
        "description": "Es lo que convence a quien compra libros usados.",
    },
    "devolucao": {"title": "Devoluciones en 14 días desde la cuenta del cliente", "labels": ["pagos", "sitio"]},
    "isbn": {"title": "Completar título, autor y editorial a partir del ISBN", "labels": ["catálogo"]},
    "carrinho": {"title": "El carrito pierde los libros al cambiar de pestaña en Safari", "labels": ["error", "sitio"],
                 "comments": [("qa", "Reproducido en Safari 26 y 18. No ocurre en Chrome ni en Firefox.")]},
    "cupom": {"title": "Cupón de primera compra", "labels": ["marketing"]},
    "lista": {"title": "Lista de deseos con aviso cuando vuelva a haber", "labels": ["sitio"]},
    "mapa": {"title": "Mapa del sitio con los libros disponibles", "labels": ["seo"]},
    "erro404": {"title": "La página de un libro vendido sugiere otros parecidos", "labels": ["seo", "sitio"]},
    "variavel": {
        "title": "Quitar CONFIGURACION_DE_COMPATIBILIDAD_DEL_IMPORTADOR_DEL_CATALOGO_ANTIGUO del deploy",
        "labels": ["infra", "antiguo", "limpieza", "sin-prisa", "buena-primera-tarjeta"],
        "description": "Solo cuando haya entrado el último lote.",
    },
    "backup": {"title": "Probar cada mes la restauración de la copia de seguridad", "labels": ["infra"]},
    "estoque": {"title": "Reservar el libro 30 minutos durante el pago", "labels": ["api", "inventario"],
                "comments": [("api", "Hecho con `select … for update skip locked`. Dos clientes nunca reservan el mismo ejemplar."),
                             ("qa", "Hice 500 compras del mismo libro a la vez: una reserva, 499 rechazos.")]},
    "webhook": {"title": "Comparar la firma del webhook por sus bytes", "labels": ["error", "pagos"],
                "description": "La solución definitiva de la [[falla-del-webhook-de-pagos]]."},
    "carga": {"title": "Medir la búsqueda con mil visitantes a la vez", "labels": ["búsqueda"]},
    "auditoria": {"title": "Auditar la accesibilidad del pago", "labels": ["accesibilidad"]},
    "acentos": {"title": "Buscar sin importar los acentos", "labels": ["búsqueda"]},
    "sinonimos": {"title": "Sinónimos en la búsqueda", "labels": ["búsqueda"]},
    "cep": {"title": "Calcular el envío con el código postal", "labels": ["envíos"]},
    "escuro": {"title": "Tema oscuro", "labels": ["sitio"]},
    "instalar": {"title": "Sitio instalable en el teléfono", "labels": ["sitio"]},
    "imagens": {"title": "Servir las portadas en AVIF", "labels": ["rendimiento", "sitio"]},
    "logs": {"title": "Quitar los datos personales de los registros", "labels": ["infra", "privacidad"]},
    "fumaca": {"title": "Prueba rápida después de cada deploy", "labels": ["infra"]},
    "ftp": {"title": "Apagar el servidor antiguo", "labels": ["antiguo", "infra"]},
    "vps": {"title": "Pasar la base de datos a la máquina nueva", "labels": ["infra"]},
    "metricas": {"title": "Panel con los pedidos por hora", "labels": ["infra"]},
    "certificado": {"title": "Renovar el certificado automáticamente", "labels": ["infra"]},
}

# What changes in a few pages, so that there are versions to compare.
EDITS = {
    "shorter_title": {"title": "Alertas: qué significa cada una", "summary": "Título más corto"},
    "retries": {
        "summary": "Cuatro reintentos en lugar de tres",
        "replace": {"old": "después de 1, 5 y 30 minutos", "new": "después de 1, 5, 30 y 120 minutos"},
    },
    "dead_queue": {
        "summary": "Explica qué hacer cuando nada más funciona",
        "append": """## Cola muerta

Después del último intento, el evento va a `dead_events`, y salta la alerta de la cola. Para intentarlo de nuevo:

```sh
just reprocesar evt_01J9Z3NDEKTSV4RRFFQ69G5FAV
```
""",
    },
    "one_more_word": {"append": "**Sobrecubierta**: la cubierta de papel suelta, sobre la tapa dura."},
}

# The report of a card, linked to it as it is created.
REPORT = {
    "title": "Reservas de inventario: qué se hizo",
    "labels": ["informe"],
    "body": "Una reserva dura 30 minutos, y termina con el pago, cuando el cliente desiste o cuando se acaba el tiempo.\n\n"
    "- Una fila por ejemplar, bloqueada con `skip locked`\n- Una tarea libera cada minuto las vencidas\n",
}

CHECKOUT = "checkout-es.png"
FILES = {
    "checkout": "pago-telefono.png",
    "checkout_alt": "La página de pago en un teléfono, con el botón para pagar con un toque",
    "checkout_comment": "Así se ve en un teléfono. ¿Está bien el orden de las dos formas de pago?",
    "chart": "busqueda-p95.png",
    "chart_alt": "El p95 de la búsqueda, antes del índice y después",
    "chart_summary": "Gráfica de las dos pruebas",
}

# The frames of the canvas are in frames/, with these words in them.
CANVAS = {
    "canvas": "Nuevo checkout",
    "ideas": "Portadas para la campaña de otoño",
    "old": "Primeros bocetos",
    # What is said on the checkout: by the names in THREADS, of seed-demo.py.
    "threads": {
        "colour": ["El botón tiene el color de la barra de arriba, así que nadie lo mira primero.", "Naranja desde la versión 3, y nada más en la página lo es."],
        "fields": ["Con tarjeta, los campos empujan el botón hacia abajo. ¿Sigue en la pantalla de un teléfono?"],
        "voucher": ["Con un cupón hay una línea más aquí. ¿Caben dos?", "La API responde con una lista de descuentos, así que puede haber más de dos."],
        "names": ["Las dos formas de pago necesitan un nombre que el lector de pantalla diga, con el precio."],
    },
    "titles": {
        "checkout": "Checkout: forma de pago",
        "product": "Un libro, en el teléfono",
        "sales": "Ventas del mes",
        "flow": "Del pedido al inventario",
        "shipping": "Calculadora de envío",
    },
    "summaries": {
        "checkout": ["Primer borrador de la página", "Pix va primero, con su descuento", "El pedido queda junto al pago, y la página da las gracias"],
        "product": ["Tres formatos, uno al lado del otro"],
        "sales": ["Números de los últimos 30 días"],
        "flow": ["Lo que pasa después de que alguien paga"],
        "shipping": ["Peso y distancia, para probar precios"],
    },
    "words": {
        "shop": "Livraria Horizonte",
        "secure": "Compra segura",
        "how": "¿Cómo quieres pagar?",
        "pix": "Aprobado en segundos",
        "card": "Tarjeta de crédito",
        "card_hint": "Hasta 6 cuotas sin interés",
        "pay": "Pagar",
        "thanks": "¡Gracias!",
        "thanks_hint": "Tus libros van en camino. El recibo está en tu cuenta.",
        "order": "Tu pedido",
        "shipping": "Envío",
        "paper": "Impreso",
        "ebook": "E-book",
        "audio": "Audiolibro",
        "about": "Una familia cruza la sequía del sertón con una perra llamada Baleia. Una de las grandes novelas de Brasil, en trece capítulos que se leen en cualquier orden.",
        "add": "Agregar al carrito",
        "added": "En el carrito",
        "sales": "Ventas",
        "last_days": "Últimos 30 días",
        "orders": "Pedidos",
        "revenue": "Ingresos",
        "ticket": "Pedido medio",
        "per_day": "Pedidos por día",
        "genres": "Por género",
        "novel": "Novelas",
        "children": "Infantiles",
        "essay": "Ensayos",
        "poetry": "Poesía",
        "flow": "Del pedido al inventario",
        "store": "Tienda",
        "bank": "Banco",
        "queue": "Cola",
        "stock": "Inventario",
        "ship": "Calculadora de envío",
        "ship_hint": "Mueve los dos y mira cuánto paga el cliente.",
        "weight": "Peso",
        "distance": "Distancia",
        "free": "Gratis",
        "days": "días",
    },
}
