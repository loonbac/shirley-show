# API del agente (chat global)

El chat global del agente vive bajo `/api/agent`. Hay dos modos de ejecución:
**síncrono** (`POST /api/agent/chat`, sin cambios) y **asíncrono**
(`POST /api/agent/chat/turns` + `GET /api/agent/chat/turns/{turn_id}`), pensado
para separaciones de voces pedidas desde el sitio público (detrás de
Cloudflare, que corta las respuestas del origen a los 100 s): el turno responde
de inmediato y la separación sigue corriendo en el servidor hasta guardar la
pista.

## POST /api/agent/chat (síncrono, sin cambios)

- Usa el modelo activo configurado vía `PATCH /api/agent/model` (ver más abajo); el cambio aplica al **siguiente turno** de este endpoint y de `/api/agent/chat/turns`. El contrato de request/response de este endpoint no cambia.
- Body: `application/json` o `multipart/form-data` con los campos `message`
  (obligatorio, máx. 32.000 caracteres), `presentation_id`, `event_id`,
  `staged_audio_id`, `conversation_id`, `session_id`, `history` (JSON) y, en
  multipart, un único archivo `file` (audio `.mp3`/`.wav`/`.m4a` hasta 100 MiB
  o afiche `.jpg`/`.png`/`.webp` hasta 10 MiB).
- Respuesta: `200` con el cuerpo `AgentChatOutput` (streamed con heartbeats de
  espacios para atravesar proxies): `{"message", "actions_taken",
  "active_presentation_id", "active_event_id", "staged_audio_id", "notice",
  "conversation_id"}`.
- Errores de validación/parseo: mismo status y cuerpo que cualquier otro
  endpoint de error (`400 {"error":{"code":"invalid_request",...}}`,
  `415` para content-type no soportado, etc.).

## POST /api/agent/chat/turns (asíncrono)

- Mismo body, mismo parseo y **los mismos errores de validación (mismo status y
  mismo body) que el endpoint síncrono**. El turno usa el modelo activo
  configurado vía `PATCH /api/agent/model` (aplica al siguiente turno; ver más abajo).
- Si el body es válido: `202` dentro de ~1 s con
  `{"turn_id":"<uuid>","status":"running"}`. El turno sigue corriendo en el
  servidor ejecutando exactamente el mismo caso de uso que el endpoint
  síncrono.

## GET /api/agent/chat/turns/{turn_id}

- `200` con:

```json
{
  "turn_id": "<uuid>",
  "status": "running | done | error",
  "elapsed_ms": 1234,
  "stage": "separating",
  "stage_label": "Separando las voces",
  "stages": [ { "stage": "thinking", "label": "Pensando", "at_ms": 0 } ],
  "response": { "...": "cuerpo exacto del 200 síncrono" },
  "error": { "status": 500, "body": { "...": "cuerpo exacto del error síncrono" } }
}
```

  - `stage`/`stage_label` son la última etapa reportada (o `null` si todavía no
    hay ninguna); `stages` es el historial completo con `at_ms` relativo al
    inicio del turno. Etapas del backend de chat: `thinking` ("Pensando"),
    `youtube` ("Descargando de YouTube"), `saving` ("Guardando en el
    repertorio"); las del separador vocal: `gpu_search`, `gpu_starting`,
    `uploading`, `separating`, `downloading`, `verifying`.
  - Al terminar con éxito (`done`), `response` es exactamente el body `200` que
    habría devuelto `POST /api/agent/chat` para la misma solicitud, y `error` es
    `null`.
  - Si el turno falla (`error`), `error` contiene el `status` y el `body`
    exactos que habría devuelto la llamada síncrona, y `response` es `null`.
- Turno desconocido o expirado: `404 {"error":"turn_not_found"}`. Los turnos
  terminados se retienen 30 minutos; el registro es en memoria y acotado.

## GET /api/agent/gpu-status

- `200 {"mode":"colab"|"local","pc_online":bool}`.

## GET /api/agent/model

Informa el modelo activo para los turnos del chat del agente, junto con una lista
pequeña y curada de identificadores de modelo sugeridos.

- `200` con:

```json
{ "model": "<id del modelo activo>", "suggestions": ["<id de modelo>", "..."] }
```

## PATCH /api/agent/model

Cambia el modelo que usa el chat del agente. El control que llama a este endpoint
vive en el **encabezado del panel de chat de Ressy**, accesible desde cualquier
pantalla del panel.

- Body: `application/json` con `{"model": "<id de modelo>"}`.
- `200` con la misma forma que `GET /api/agent/model`:
  `{"model": "<nuevo id de modelo activo>", "suggestions": [...]}`.
- `model` inválido, vacío o malformado (tipo incorrecto, no string, vacío tras
  recortar espacios, por encima del límite de longitud o con caracteres fuera de
  los usados por los id reales de proveedores): `400 {"error":"invalid_model"}` y
  **sin cambio de estado** — el modelo activo queda como estaba.
- Persistencia: la elección se guarda en `<data_dir>/agent-model.json` (escritura
  atómica). Al reiniciar, una elección persistida **prevalece sobre la variable de
  entorno `OPENCODE_MODEL`**; sin archivo persistido, `OPENCODE_MODEL` (o su valor
  por defecto) sigue siendo el modelo activo.
- Efecto: el modelo activo aplica al **siguiente turno** tanto en
  `POST /api/agent/chat` como en `POST /api/agent/chat/turns`; no hace falta
  redesplegar. Los contratos de request/response de esos dos endpoints no cambian.

## Notas de comportamiento (repertorio destino)

- `presentation_id` es opcional y conserva su significado: es solo el
  **destino por defecto** del turno.
- En cualquier turno de audio el agente dispone siempre de
  `list_presentations` y `get_presentation`: si la usuaria nombra otro
  repertorio (o una canción que vive en otro repertorio), se resuelve por nombre
  y se usa ese repertorio; el chat nunca le pide a la usuaria que abra o entre
  a un repertorio en la interfaz.

## Historial del chat (diagnóstico)

Cada intercambio del chat se guarda en el servidor: el mensaje del usuario
al empezar el turno y la respuesta del asistente al terminarlo, con el
`notice.code` cuando el turno cerró en timeout o error (migración
`0004_chat_history.sql`). Los turnos async además registran su resultado en
`chat_turns`. Solo superficie de panel.

- `GET /api/agent/conversations?limit=20` (1..100, por defecto 20): lista las
  conversaciones recientes con `message_count`, `last_role`, `last_preview`
  (160 caracteres) y `last_notice_code`.
- `GET /api/agent/conversations/{id}/messages`: mensajes en orden
  (`{id, role, content, notice_code, created_at}`). Si la conversación no
  existe: `404 {"error":"conversation_not_found"}`.

El presupuesto de tiempo de un turno arranca corto (75 s) y solo se extiende
a 600 s cuando el turno realmente llama a `separate_vocals` (120 s para
`download_youtube_track`); las preguntas simples ya no esperan el presupuesto
completo de separación.
