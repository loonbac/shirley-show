# Cambiar modelo del chat desde el panel

Control visible en el panel para elegir el modelo del chat sin tocar variables de despliegue.

## Specs

S1 — «seria bueno que agregues una manera de poder cambiar de modelo facilmente en el panel, configura eso»

## Tasks

T1 — S1 — backend Rust writer — commit: 34756ca
T2 — S1 — frontend JS writer — commit: 2b93644
T3 — S1 — docs and final gate — commit: caffbfc

## Log

L1 — «seria bueno que agregues una manera de poder cambiar de modelo facilmente en el panel, configura eso»

L2 — Decision: the control lives in the Ressy chat panel, reachable from every screen. `GET /api/agent/model` reports the active model and a small curated list; `PATCH /api/agent/model` validates and stores a new one. The change applies to the next turn without redeploy and survives restarts through a validated file under the writable data directory. The existing `/api/agent/chat` and `/api/agent/chat/turns` contracts are unchanged.

L3 — Decision: model ids are trimmed, length-bounded and restricted to characters used by real provider ids; empty or malformed values are rejected without changing the active model. The persisted file is written atomically.

L4 — Verification: focused Rust tests for validation, persistence, endpoint and next-turn use; focused JS tests for selector rendering and save flow; parent spot check plus applicable full suite before delivery.

L5 — Evidence: T1 RED compile failure then GREEN 13/13 agent_model_api_tests; PRESERVE 38/38 agent_chat_api_tests, 38/38 agent_chat_tests and 6/6 agent_turns_api_tests. T2 RED 2 failures then GREEN 2/2 focused JS files and 4/4 all JS test files. Parent spot checks reproduced 13/13 Rust and 2/2 plus 4/4 JS. Full Rust suite passed serially with `--test-threads=1`; the default parallel run hit a pre-existing race in `colab_vocal_separator_tests` where fixtures overwrite the global `SHIRLEY_COLAB_LEGACY_TOKEN`, and that test passed 8/8 in isolation. Risk: none; no existing endpoint or QR/check-in contract changed.
