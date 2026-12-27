# Audit fixes (Impeccable audit ALL) — 13/20 Acceptable

## Specs

- S1: [P1] Contraste AA del dorado primario y del texto secundario: `--color-primary` sobre blanco y texto sobre primario deben dar ≥ 4.5:1; `--color-text-dim` ≥ 4.5:1 sobre `--color-bg`. Valores guía calculados: primario `#8a6408` (5.37:1 en blanco), hover `#75560a` (6.79:1), text-dim `#6f6455` (5.46:1 en bg).
- S2: [P1] Un solo `h1` real en landing (`pres__hero-sub` pasa a `h1` conservando clase/estilos) y `h1` en el shell del panel (`class="sr-only"`, utilidad global nueva en `styles/base/reset.css`).
- S3: [P2] Foco visible: quitar `outline: none` bajo `:focus` en inputs (6 archivos) y regla global `:focus-visible` con anillo `var(--color-focus-ring)` en base.
- S4: [P2] Hex fuera de tokens migrados a tokens en los peores frentes (`styles/events/index.css`, `organisms/welcome-header.css`, moléculas del chat): equivalencias exactas primero, fallback `var(--x, #hex)` actualizado o eliminado. Modo oscuro del panel vía `prefers-color-scheme: dark` en `tokens/colors.css` (bg `#141210`, primario `#e8c15a`, `--color-on-primary` oscuro sobre primario claro) y texto blanco sobre primario reemplazado por el token on-primary donde el fondo es `--color-primary`.
- S5: [P2] Targets táctiles ≥ 44px: `.agent-chat-retry-btn` (36→44) y `.door-stepper-btn` si está bajo 44 en `styles/events/index.css`. Los iconos SVG de 24/32px no son targets: no tocar.
- S6: [P2] Handles de puerta (`handleBar`, `logHeader` en door-controller.js) operables por teclado: `role="button"`, `tabindex="0"`, `aria-label` y Enter/Espacio invocando el mismo handler que click.
- S7: [P3] Limpieza: `transition: all` → propiedades concretas (topbar, events ×3); alt del hero de landing descriptivo; acento lateral de ítems documentado como sistema intencional en `tokens/colors.css`; modo oscuro también en landing (`landing.css`).

## Tasks

- T1 [S2, S7 landing] Landing + shell: h1, alt, oscuro — route: gentle-ai-worker — commit: 0ade793
- T2 [S1, S3, S4 tokens, S5, S7] CSS del panel: contraste, oscuro, foco, hex→tokens, targets, transiciones — route: gentle-ai-worker — commit: 0ade793
- T3 [S6] Door controller: handles por teclado — route: gentle-ai-worker — commit: 0ade793
- T4 [S1-S7] Gate del padre: tests JS completos, verify-frontend-graph, build backend (tests de grafo) — route: inline — commit: 0ade793
- T5 [S1-S7] PR, merge, deploy a hostbrr, verificación pública — route: inline — commit: 0ade793

## Log

- L1 (user, 2026-12-27): «/impeccable audit ALL» → auditoría 13/20 Acceptable (P1 contraste dorado + sin h1; P2 text-dim, foco, hex fuera de tokens, targets <44px, handles de puerta; P3 transition:all/!important, alt hero, sin modo oscuro, side-tab).
- L2 (user): «corrige todos esos puntos»
- L3 (evidence): contraste calculado — primario actual 3.25:1, text-dim 4.38:1, texto principal 17.49:1, muted 7.59:1.

- L4 (evidence): gate verde — tests JS 4/4, test:door 1/1, verify-frontend-graph OK (249 imports), node --check OK, contrastes light/dark/landing ≥4.5:1 calculados. Subagentes writers fallaron por modelo inválido (hy4-flash-free no incluido en OpenCode Go); ejecución inline del padre.
