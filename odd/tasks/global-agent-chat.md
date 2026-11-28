# Global agent chat: separate and save from anywhere

The agent chat must separate voices and save the result from the main screen, into the repertoire the user chooses, and keep working while the user navigates. A separation must not answer "falló" while time remains for a retry.

## Specs

- S1: «no deberia responder fallo, probar reintentos, otra cosa». When a separation attempt fails and the turn still has time, the system retries (same warm GPU if healthy, otherwise another GPU/offer) before answering. The user sees a failure only when no attempt can finish within the turn.
- S2: «no me gusta que tenga que entrar a un repertorio para que el chat recien pueda separar audios y todo eso, deberia poder hacer todo desde la pantalla principal». From the main screen (no repertoire open), the chat can separate a track that exists in any repertoire, a YouTube link, or an attached file.
- S3: «el chat debe poder seguir separando y guardando en el repertorio que yo elija». The user names the destination repertoire in the conversation (by name); the result is saved there. If it is not clear, the agent asks which one, listing the existing repertoires. The destination chosen in the conversation is kept for the rest of the conversation.
- S4: «yo si quiero me muevo a donde se me cante y el chat debe poder seguir separando». Navigating between screens while a separation is running does not cancel it, does not lose the conversation, and the result still lands in the chosen repertoire; the open repertoire view refreshes when the result arrives.
- S5 (live-production invariant, AGENTS.md §0): existing API fields, routes, error codes, QR, ticketing and check-in are unchanged; `presentation_id` stays optional and its current meaning when present is preserved.
- S6: «cuando intenta separar voces dice que no se puede porque demoro mucho, tambien esta mal eso». A separation requested from the browser through the public site (panel.shirleyshow.site, behind Cloudflare, which cuts responses after 100 s) must not fail because it is slow: the chat answers right away and the separation continues in the background until the track is saved.
- S7: «aun asi deberias mostrar de manera mas visual que se esta esperando y como se esta generando el audio». While the separation runs, the chat shows visually that it is waiting and which stage the audio is in (for example looking for a GPU, starting the machine, uploading, separating, downloading, verifying, saving), with elapsed time.

## Tasks

- T1 [S1] Retry a failed Vast/Colab separation within the turn deadline — route: gentle-ai-worker — commit: pending
- T2 [S2, S3, S5] Backend: agent chat without an open repertoire resolves track/destination by name and saves into the chosen repertoire — route: gentle-ai-worker — commit: pending
- T3 [S4, S5] Frontend: chat state and in-flight request survive navigation; chosen destination is not overwritten by route changes; views refresh on result — route: gentle-ai-worker — commit: pending
- T4 [S2, S6, S7, S5] Async agent turns with progress: additive endpoints, separation progress stages, frontend progress card; prove it through the public site — route: gentle-ai-worker — commit: pending

## Log

- L1 (user, 2026-11-27): «Si responde «falló», que la vuelva a pedir enseguida. La segunda vez funciona y tarda unos 2 minutos: lo comprobé hace un rato con «Gitana» y la pista separada quedó agregada al show. no deberia responder fallo, probar reintentos, otra cosa, no me gusta que tenga que entrar a un repertorio para que el chat recien pueda separar audios y todo eso, deberia poder hacer todo desde la pantalla principal, yo si quiero me muevo a donde se me cante y el chat debe poder seguir separando y guardando en el repertorio que yo elija»
- L2 (evidence): the chat is already a global floating bubble (`frontend/js/controllers/agent-chat-controller.js:113`), but `presentation_id` comes from the route context (`:162`, `chat-state.js:110`), and backend tool routing keys on `active_presentation_id` (`src/use_cases/agent_chat.rs:428`). "Repertorio" in UI = presentation (`frontend/js/components/organisms/app-topbar.js`).
- L3 (evidence): live tests on 2026-11-27 — cold Vast start failed with `Connection refused` right after `running` (fixed by PR #118, b8cf1c1); warm reuse succeeded end to end (Gitana, 218.46 s, item 8a4e9fcc).
- L4 (user, 2026-11-28): «el cliente quiere usar desde el chat el separador pero el chat le sigue diciendo que para que lo haga debe entrar en el repertorio para poder guardar canciones ahi, te dije que no deberia ser asi, ademas cuando intenta separar voces dice que no se puede porque demoro mucho, tambien esta mal eso, que mal trabajo que has hecho»
- L5 (evidence): the 2026-11-27 production tests called the container over loopback (127.0.0.1:65529) and never crossed Cloudflare; turns took 177-255 s. panel.shirleyshow.site answers with `server: cloudflare` (cf-ray present), whose origin response limit is 100 s. T2/T3 reopened.
- L6 (user, 2026-11-28): «ok, aun asi deberias mostrar de manera mas visual que se esta esperando y como se esta generando el audio»
- L7 (user, 2026-11-28): «como que arrancar 2 maquinas a la vez?, solo debe arrancar uno y en una maquina hacer la cola si se hacen mas musicas» — parallel launch dropped; one Vast instance at a time, later separations queue on it (stage "queued").
