# Auditoría completa de UI — barrido interactivo (Helium/CDP)

Método: navegador Helium vía CDP (sesión local/producción solo lectura en la primera pasada; el resto en copia local headless). Cada hallazgo: `[BUG|ESTILO|ANIMACIÓN] Componente / Selector -> problema -> archivo probable -> fix propuesto`. Se corrige uno por uno tras el barrido.

## Hallazgos (en curso)

- [ANIMACIÓN] **Topbar nav / tabs de puerta** -> `transition` usa `var(--duration-fast)` y `var(--ease-standard)`, tokens que no existen en `tokens/motion.css` (los reales son `--transition-duration-fast` y `--transition-timing`); la declaración es inválida al computar y el cambio de estado es instantáneo (en vivo: `transitionProperty` computado = `all` por defecto, sin duración). -> `frontend/styles/organisms/app-topbar.css:60` y `frontend/styles/events/index.css:118-120` -> usar los tokens de motion existentes.
- [ESTILO] **Drag handle (timeline)** -> `border-color: var(--color-border-hover)` y `background-color: var(--color-surface-active)`: tokens inexistentes; los estados hover/activo del handle no aplican ningún color. -> `frontend/styles/molecules/drag-handle.css:25,31` -> `--color-border` / `--color-surface-hover` (o definir tokens hover/active en colors.css si se quiere distinguir).
- [ESTILO] **Tabs/botones de evento** -> `font-size: var(--font-size-md)` no existe (escala real: xs/sm/base/lg/xl); el texto cae al tamaño heredado. -> `frontend/styles/events/index.css:1484,1498,1560,1658` -> `var(--font-size-base)`.
- [ESTILO] **Diálogo de edición rápida** -> `line-height: var(--line-height-normal)` no existe (real: `--line-height-base`). -> `frontend/styles/organisms/quick-edit-dialog.css:35` -> `var(--line-height-base)`.
- [ESTILO] **Card de evento** -> `box-shadow: var(--shadow-xl)` no existe (máxima definida: `--shadow-lg`); la card queda sin sombra. -> `frontend/styles/events/index.css:655` -> `var(--shadow-lg)`.
- [ESTILO] **Landing / screenshots** -> sin hallazgos visuales en desktop/móvil (capturas Helium limpias tras los fixes de contraste).

## Inventario (pasada inicial solo lectura)

- Repertorios: topbar, hero con input de chat, chips, «Nueva Presentación», tarjeta «Evento Prueba», trigger Ressy — todos ≥44px, transiciones concretas salvo topbar (ver hallazgo 1).
- Eventos: «+ Nuevo Evento», card con Ver Detalle/Editar/Eliminar — 44px.
- Detalle de evento: Cambiar afiche, Modo Puerta, Finalizar, Editar, Eliminar, tabs Resumen/Entradas (10)/Interesados (0)/Gastos (1) — 44px; tab Entradas muestra «+ Vender Entradas»; Gastos muestra «+ Registrar Gasto» con fila editable.
- Consola: sin errores de la app (solo favicon 404 preexistente).

## Hallazgos del barrido local (copia headless 127.0.0.1:3100)

- [ANIMACIÓN] **`.app-topbar-nav-btn` / tabs de puerta** -> `transition` con `var(--duration-fast)`/`var(--ease-standard)` inexistentes: computado `transition-property=all`, duración 0s (sin animación). -> `frontend/styles/organisms/app-topbar.css:60`, `frontend/styles/events/index.css:118-120` -> `var(--transition-duration-fast)` + `var(--transition-timing)`.
- [ESTILO] **`.drag-handle:hover/:active`** -> `--color-border-hover` y `--color-surface-active` no existen; estados sin color. -> `frontend/styles/molecules/drag-handle.css:25,31` -> `--color-border` / `--color-surface-hover`.
- [ESTILO] **Tabs y botones de evento** -> `font-size: var(--font-size-md)` no existe (escala: sm/base/lg); cae a heredado. -> `frontend/styles/events/index.css:1484,1498,1560,1658` -> `var(--font-size-base)`.
- [ESTILO] **`.quick-edit-dialog` textarea** -> `line-height: var(--line-height-normal)` no existe. -> `frontend/styles/organisms/quick-edit-dialog.css:35` -> `var(--line-height-base)`.
- [ESTILO] **Card de evento** -> `box-shadow: var(--shadow-xl)` no existe (máxima: `--shadow-lg`); card sin sombra. -> `frontend/styles/events/index.css:655` -> `var(--shadow-lg)`.
- [BUG] **Estado vacío de Modo Escenario** -> el `<p>` computa `rgb(28,25,23)` (texto oscuro del tema claro) sobre fondo `#0d0d11` pese a que `.stage-mode-empty` declara blanco 0.8: una regla global de `p` pinta encima de la herencia. Texto casi invisible en pantalla de escenario (verificado por CDP: caja rgba(255,255,255,.8), párrafo rgb(28,25,23)). -> `frontend/styles/organisms/stage-mode-view.css` -> `.stage-mode-empty p { color: inherit; }`.
- [ESTILO] **Handles/botón del historial de puerta** -> miden 10px (pill), 32px (header) y 23px (botón «Ver todo») en vivo; son operables por teclado (probado) pero el área táctil es baja. -> `frontend/styles/events/index.css` (`.door-log-handle`, `.door-scan-log-header`, `.door-log-expand-btn`) -> `min-height: 44px` en los tres.
- [BUG] **«Finalizar Evento» sin confirmación** -> un clic finaliza el evento (comportamiento observado en la copia local: el botón pasó a «Reabrir Evento» sin diálogo). Riesgo de toque accidental; los demás destructivos (Eliminar) sí confirman. -> `frontend/js/modules/events/views.js` (handler de finalizar) -> diálogo de confirmación como Eliminar. [Se registra; fix en esta pasada solo si el handler lo permite sin rediseño.]

## Verificado sin hallazgos

- Puerta: `h1` único sr-only, handles con rol/tabindex/teclado funcionando (Enter expande el historial en vivo), tabs Escanear/Vender con transición, steppers 48–56px.
- Escenario: un solo `h1` (topbar), título en `h2`, controles A-/A+ y Salir visibles.
- Chat: input y Save computados a 44px; panel abre/cierra con transición (transform/opacity .35s/.25s).
- Modales Nuevo Evento / Vender / Gasto / Editar / Eliminar: estilos y estados completos, Cancelar funciona sin enviar.
- Todos los botones/enlaces de las vistas recorridas miden ≥44px salvo los handles de puerta listados.

## Resolución (verificado en copia local headless)

- [ANIMACIÓN] Topbar/tabs: tokens reales `--transition-duration-fast` + `--transition-timing` (computado en vivo: `background-color, color | 0.15s`).
- [ESTILO] Drag handle: `--color-border` / `--color-surface-hover`.
- [ESTILO] `font-size-md` → `--font-size-base`; `line-height-normal` → `--line-height-base`; `--shadow-xl` → `--shadow-lg`.
- [BUG] Escenario vacío: `.stage-mode-empty p { color: inherit; }` (p computa rgba(255,255,255,0.8)).
- [ESTILO] Puerta: `.door-log-handle`, `.door-scan-log-header` y `.door-log-expand-btn` con `min-height: 44px` (computados 44/53/44px).
- [BUG] Finalizar Evento: diálogo de confirmación (mismo patrón que Eliminar); Cancelar deja el evento activo (verificado en vivo).
- Extra: versiones de import `controllers.js?v=` y `forms.js?v=` alineadas a `20261227-8` (el módulo de eventos quedaba cacheado con la versión vieja).

## Cierre: rutas Gastos/Interesados/Chat + árbol AX (copia local)

- [ESTILO] **Gastos** (con gasto sembrado local): 0 fallas — contraste, targets y nombres limpios; alta y cancelar funcionan.
- [ESTILO] **Interesados** (vacío): 0 fallas; alta abre y cancela sin enviar.
- [ESTILO] **Chat abierto**: 0 fallas en su ámbito; selector de modelo input+Save computados a 44px con nombre accesible.
- [BUG] **Handle de puerta duplicado en el árbol AX** -> `.door-log-handle` (role=button, tabindex=0, mismo aria-label que el header) duplica el toggle que ya tienen el header y su botón «Ver todo»: tres paradas de tab para la misma acción y dos con idéntico nombre. -> `frontend/js/modules/events/door-controller.js` (creación del handle) -> handle decorativo (`aria-hidden`, sin rol/tabindex); el teclado queda en header/botón. El arrastre táctil/mouse no cambia.
- Verificado sin hallazgo: AX de puerta con un solo `h1` («Modo Puerta — Escaneo de entradas») y botones nombrados; AX de escenario con dialog `aria-modal="true"` (ya existía) y un solo `h1` (topbar); Enter en el header expande el historial (probado en local).
- Resolución handle duplicado: `.door-log-handle` decorativo (`aria-hidden`, sin rol/tabindex) y `.door-scan-log-header` sin rol/tabindex (el botón interior «Ver todo» es la única parada de teclado, verificado en el árbol AX local: un solo botón expand). Click/arrastre del handle y del header sin cambios.
