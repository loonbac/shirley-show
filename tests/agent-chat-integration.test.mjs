import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { resolve } from 'node:path';
import { setupDomEnvironment } from './fake-dom.mjs';

setupDomEnvironment();

const activeContextModulePath = resolve(process.cwd(), 'frontend/js/core/state/active-presentation-context.js');
const { activePresentationContextSignal } = await import(pathToFileURL(activeContextModulePath).href);

const agentRefreshModulePath = resolve(process.cwd(), 'frontend/js/core/state/agent-refresh.js');
const { emitAgentRefresh } = await import(pathToFileURL(agentRefreshModulePath).href);

const stageModeStateModulePath = resolve(process.cwd(), 'frontend/js/core/state/stage-mode-state.js');
const { stageModeSignal } = await import(pathToFileURL(stageModeStateModulePath).href);

const presCtrlModulePath = resolve(process.cwd(), 'frontend/js/controllers/presentations-controller.js');
const { createPresentationsController } = await import(pathToFileURL(presCtrlModulePath).href);

const detailCtrlModulePath = resolve(process.cwd(), 'frontend/js/controllers/presentation-detail-controller.js');
const { createPresentationDetailController } = await import(pathToFileURL(detailCtrlModulePath).href);

const chatStateModulePath = resolve(process.cwd(), 'frontend/js/core/state/chat-state.js');
const { createChatState } = await import(pathToFileURL(chatStateModulePath).href);

const chatControllerModulePath = resolve(process.cwd(), 'frontend/js/controllers/agent-chat-controller.js');
const { createAgentChatController } = await import(pathToFileURL(chatControllerModulePath).href);

const chatPanelModulePath = resolve(process.cwd(), 'frontend/js/components/organisms/agent-chat-panel.js');
const { createAgentChatPanel } = await import(pathToFileURL(chatPanelModulePath).href);

const agentChatApiModulePath = resolve(process.cwd(), 'frontend/js/data/agent-chat-api.js');
const { sendAgentChatMessage, getAgentModel, updateAgentModel } = await import(pathToFileURL(agentChatApiModulePath).href);

const requestJsonModulePath = resolve(process.cwd(), 'frontend/js/data/request-json.js');
const { ApiError } = await import(pathToFileURL(requestJsonModulePath).href);

console.log('Running Agent Chat Route and Composition Integration Tests...');

// Older servers without the async turns endpoint answer 404 on POST
// /api/agent/chat/turns; the controller then falls back to the sync
// /api/agent/chat. These mocks emulate that legacy server (PRESERVE evidence).
const isAsyncTurnsUrl = (url) => String(url).includes('/api/agent/chat/turns');
const turnsNotFound = () => ({
  ok: false,
  status: 404,
  headers: { get: () => 'application/json' },
  json: async () => ({ error: { code: 'not_found', message: 'Not found' } }),
});

// 1. Catalog route publishing and reactive refresh subscription
// (single chat entry by design: floating bubble + home hero, NO topbar trigger)
{
  const mockAudio = { stop: () => {} };

  const ctrl = createPresentationsController({
    audioController: mockAudio,
  });

  // Topbar must NOT contain agent-chat-trigger (single global entry point)
  const triggerEl = ctrl.topbarEl.querySelector('.agent-chat-trigger');
  assert.ok(triggerEl === null, 'Catalog topbar must NOT compose agent-chat-trigger');

  // Active presentation context in catalog must be null
  assert.equal(activePresentationContextSignal.get(), null, 'Catalog controller must set active context to null');

  ctrl.destroy();
  console.log('✓ 1. Catalog route sets context to null without topbar trigger');
}

// 2. Presentation detail route publishing, reactive item refresh, and scroll preservation
{
  let fetchCallCount = 0;
  let itemsInShow = [
    {
      id: 'item-1',
      presentation_id: 'pres-test-999',
      kind: 'lyrics',
      position: 0,
      text: 'Letra verso 1',
    },
  ];

  globalThis.fetch = async (url, opts) => {
    fetchCallCount += 1;
    if (String(url).includes('/api/presentations/pres-test-999')) {
      return {
        ok: true,
        status: 200,
        headers: { get: () => 'application/json' },
        json: async () => ({
          presentation: {
            id: 'pres-test-999',
            title: 'Show Acústico en Vivo',
            created_at: new Date().toISOString(),
            updated_at: new Date().toISOString(),
          },
          items: [...itemsInShow],
        }),
      };
    }
    return { ok: false, status: 404, headers: { get: () => 'application/json' }, json: async () => ({ error: 'not found' }) };
  };

  const mockAudio = {
    stop: () => {},
    play: () => {},
    pause: () => {},
    toggle: () => {},
    seek: () => {},
  };

  let openAgentCalled = false;
  const ctrl = createPresentationDetailController({
    presentationId: 'pres-test-999',
    audioController: mockAudio,
    onOpenAgent: () => { openAgentCalled = true; },
  });

  // Await initial loadData() execution
  await new Promise((r) => setTimeout(r, 20));

  // Verify active presentation context is published with id and title
  assert.deepEqual(
    activePresentationContextSignal.get(),
    { id: 'pres-test-999', title: 'Show Acústico en Vivo' },
    'Presentation detail controller must publish active presentation context with id and title'
  );

  const triggerEl = ctrl.topbarEl.querySelector('.agent-chat-trigger');
      assert.ok(triggerEl === null, 'Presentation detail topbar must NOT compose agent-chat-trigger (single global entry)');

  // Setup scroll tracking on window and view element
  window.scrollY = 420;
  if (!ctrl.viewEl) ctrl.viewEl = {};
  ctrl.viewEl.scrollTop = 250;

  let restoredWindowScroll = null;
  window.scrollTo = (x, y) => {
    restoredWindowScroll = { x, y };
  };

  // Ressy adds a second item to the show sequence
  itemsInShow.push({
    id: 'item-2',
    presentation_id: 'pres-test-999',
    kind: 'note',
    position: 1,
    text: 'Afinar en Re',
  });

  const callsBeforeRefresh = fetchCallCount;

  // Emit agent refresh signal for this presentation
  emitAgentRefresh({ scope: 'presentation', presentationId: 'pres-test-999' });

  // Await reactive refresh execution
  await new Promise((r) => setTimeout(r, 30));

  assert.ok(fetchCallCount > callsBeforeRefresh, 'emitAgentRefresh must trigger loadData() in presentation detail controller');
  assert.deepEqual(
    restoredWindowScroll,
    { x: 0, y: 420 },
    'Reactive refresh must capture and restore window scroll position'
  );
  assert.equal(
    ctrl.viewEl.scrollTop,
    250,
    'Reactive refresh must capture and restore container scrollTop'
  );

  ctrl.destroy();
  console.log('✓ 2. Presentation detail controller publishes context, triggers reactive reload, and preserves scroll position');
}

// 3. Stage Mode sets stageModeSignal for shortcut suppression
{
  assert.equal(stageModeSignal.get(), false);
  stageModeSignal.set(true);
  assert.equal(stageModeSignal.get(), true);
  stageModeSignal.set(false);
  assert.equal(stageModeSignal.get(), false);
  console.log('✓ 3. Stage mode signal toggles correctly');
}

// 4. TRIANGULATE: Network error preserves stagedAudioId for retry
{
  const state = createChatState({
    stagedAudioId: 'staged-yt-preserve-123',
  });

  let attemptedPayload = null;
  globalThis.fetch = async (url, opts) => {
    if (isAsyncTurnsUrl(url)) return turnsNotFound();
    attemptedPayload = JSON.parse(opts.body);
    throw new Error('Failed to fetch'); // Network error simulation
  };

  const ctrl = createAgentChatController({ chatState: state });
  state.open();
  state.setDraft('Reintentar agregar pista');

  // Send fails
  await ctrl.sendAndOpen('Reintentar agregar pista');

  // 1. Pending is cleared
  assert.equal(state.get().pending, false);
  // 2. stagedAudioId MUST be preserved for safe retry!
  assert.equal(
    state.get().stagedAudioId,
    'staged-yt-preserve-123',
    'stagedAudioId must be preserved across network errors'
  );
  // 3. Sent payload forwarded the staged_audio_id
  assert.equal(attemptedPayload.staged_audio_id, 'staged-yt-preserve-123');

  ctrl.destroy();
  console.log('✓ 4. Network error preserves stagedAudioId for retry');
}

// 5. TRIANGULATE: Teardown clears typing indicator and restores composer
{
  const panel = createAgentChatPanel({
    isOpen: true,
    activeContext: null,
    messages: [{ role: 'user', content: 'Descarga https://www.youtube.com/watch?v=dQw4w9WgXcQ' }],
    pending: true,
    pendingLabel: 'Ressy está descargando el audio…',
    draft: 'Borrador',
    onClose: () => {},
    onSend: () => {},
  });

  // While pending: indicator present and textarea disabled
  assert.ok(panel.transcriptEl.querySelector('.agent-typing-indicator') !== null);
  assert.equal(panel.composer.textareaEl.hasAttribute('disabled'), true);

  // Teardown / completion removes indicator and restores composer
  panel.update({ pending: false });
  assert.equal(panel.transcriptEl.querySelector('.agent-typing-indicator'), null);
  assert.equal(panel.composer.textareaEl.hasAttribute('disabled'), false);

  panel.destroy();
  console.log('✓ 5. Teardown clears typing indicator and restores composer');
}

// 6. TRIANGULATE: Spoofed or similar host (notyoutube.com) retains general label
{
  const state = createChatState();
  const turn = state.beginTurn({
    message: 'Descarga https://notyoutube.com/watch?v=fake1234567',
  });

  // General thinking label must be retained, NOT "descargando el audio…"
  assert.notEqual(state.get().pendingLabel, 'Ressy está descargando el audio…');
  assert.ok(
    state.get().pendingLabel.includes('pensando'),
    'Messages with similar or non-youtube hosts must keep general thinking label'
  );

  state.cancelTurn();
  console.log('✓ 6. Spoofed or non-youtube host retains general thinking label');
}

// 7. REGRESSION: Unrelated command clears staged capability and does NOT forward stale ID
{
  const state = createChatState({ stagedAudioId: 'staged-old-cap-to-invalidate' });
  let interceptedPayload = null;

  globalThis.fetch = async (url, opts) => {
    if (isAsyncTurnsUrl(url)) return turnsNotFound();
    interceptedPayload = JSON.parse(opts.body);
    return {
      ok: true,
      status: 200,
      headers: { get: () => 'application/json' },
      json: async () => ({ message: 'ok', actions_taken: [] }),
    };
  };

  const ctrl = createAgentChatController({ chatState: state });
  await ctrl.sendAndOpen('Crea una presentación para el show');

  assert.equal(
    interceptedPayload.staged_audio_id,
    null,
    'Stale staged_audio_id must be null in dispatch payload for unrelated command'
  );
  assert.equal(
    state.get().stagedAudioId,
    null,
    'Chat state stagedAudioId must be cleared'
  );

  ctrl.destroy();
  console.log('✓ 7. Unrelated command invalidates capability and sends null staged_audio_id');
}

// 8. REGRESSION: 3s timer typing indicator specializes only for YouTube URLs
{
  // 8a. Non-YouTube slow command retains generic thinking label after 3.1s
  {
    const state = createChatState();
    let resolveFetch;
    globalThis.fetch = (url) => {
      if (isAsyncTurnsUrl(url)) return Promise.resolve(turnsNotFound());
      return new Promise((res) => {
        resolveFetch = () =>
          res({
            ok: true,
            status: 200,
            headers: { get: () => 'application/json' },
            json: async () => ({ message: 'ok', actions_taken: [] }),
          });
      });
    };

    const ctrl = createAgentChatController({ chatState: state });
    const pendingPromise = ctrl.sendAndOpen('Lista mis presentaciones');

    // Wait >3s to let timer fire
    await new Promise((r) => setTimeout(r, 3100));

    const typingEl = ctrl.panelEl.querySelector('.agent-typing-indicator');
    assert.ok(typingEl !== null, 'Typing indicator must be present while pending');
    assert.equal(
      typingEl.getAttribute('aria-label'),
      'Ressy está pensando...',
      'Non-YouTube slow request must retain generic label'
    );
    assert.ok(
      !typingEl.textContent.includes('descargando el audio'),
      'Non-YouTube slow request must never show download label'
    );

    resolveFetch();
    await pendingPromise;
    ctrl.destroy();
  }

  // 8b. YouTube slow command shows specialized download label after 3.1s
  {
    const state = createChatState();
    let resolveFetch;
    globalThis.fetch = (url) => {
      if (isAsyncTurnsUrl(url)) return Promise.resolve(turnsNotFound());
      return new Promise((res) => {
        resolveFetch = () =>
          res({
            ok: true,
            status: 200,
            headers: { get: () => 'application/json' },
            json: async () => ({ message: 'ok', actions_taken: [] }),
          });
      });
    };

    const ctrl = createAgentChatController({ chatState: state });
    const pendingPromise = ctrl.sendAndOpen(
      'Descarga https://www.youtube.com/watch?v=dQw4w9WgXcQ'
    );

    await new Promise((r) => setTimeout(r, 3100));

    const typingEl = ctrl.panelEl.querySelector('.agent-typing-indicator');
    assert.ok(typingEl !== null, 'Typing indicator must be present while pending');
    assert.equal(
      typingEl.getAttribute('aria-label'),
      'Ressy está descargando el audio…',
      'YouTube slow request must show download label'
    );
    assert.ok(
      typingEl.textContent.includes('descargando el audio…'),
      'YouTube slow request must include download label text'
    );

    resolveFetch();
    await pendingPromise;
    ctrl.destroy();
  }

  console.log('✓ 8. 3s timer typing indicator specializes only for YouTube URLs');
}

// 9. Vocal separation intent displays specialized typing indicator and restores composer
{
  const state = createChatState();
  let resolveFetch;
  globalThis.fetch = (url) => {
    if (isAsyncTurnsUrl(url)) return Promise.resolve(turnsNotFound());
    if (typeof url === 'string' && url.includes('/api/agent/gpu-status')) {
      return Promise.resolve({
        ok: true,
        status: 200,
        headers: { get: () => 'application/json' },
        json: async () => ({ mode: 'local', pc_online: true }),
      });
    }
    return new Promise((res) => {
      resolveFetch = () =>
        res({
          ok: true,
          status: 200,
          headers: { get: () => 'application/json' },
          json: async () => ({
            message: 'Separación terminada.',
            actions_taken: [{ tool: 'separate_vocals', status: 'success' }],
            staged_audio_id: 'staged-int-vsep-999',
          }),
        });
    });
  };

  const ctrl = createAgentChatController({ chatState: state });
  const pendingPromise = ctrl.sendAndOpen('Separa los coros de esta pista');

  const typingEl = ctrl.panelEl.querySelector('.agent-typing-indicator');
  assert.ok(typingEl !== null, 'Typing indicator must be present while pending');
  assert.equal(typingEl.getAttribute('aria-live'), 'polite', 'Must have aria-live=polite');
  assert.ok(
    typingEl.getAttribute('aria-label').includes('separando voces…'),
    `aria-label must include 'separando voces…', got: ${typingEl.getAttribute('aria-label')}`
  );
  assert.ok(
    typingEl.textContent.includes('separando voces…'),
    `textContent must include 'separando voces…', got: ${typingEl.textContent}`
  );

  // After resolution: typing indicator removed, composer enabled
  await new Promise((r) => setTimeout(r, 10));
  resolveFetch();
  await pendingPromise;

  const postTypingEl = ctrl.panelEl.querySelector('.agent-typing-indicator');
  assert.equal(postTypingEl, null, 'Typing indicator must be removed after resolution');
  const textarea = ctrl.panelEl.querySelector('.agent-composer-textarea');
  assert.equal(textarea.hasAttribute('disabled'), false, 'Composer must be re-enabled');

  ctrl.destroy();
  console.log('✓ 9. Vocal separation intent displays specialized typing indicator and restores composer');
}


// 11. Event context travels as event_id, not as presentation_id, to sendAgentChatMessage
{
  activePresentationContextSignal.set({
    id: 'evt-test-777',
    title: 'Festival Criollo',
    type: 'event',
  });

  const state = createChatState();

  let capturedOptions = null;
  const ctrl = createAgentChatController({
    chatState: state,
    sendAgentChatMessageFn: async (options) => {
      capturedOptions = options;
      return {
        message: 'Respuesta de evento',
        actions_taken: [],
        active_presentation_id: null,
        active_event_id: 'evt-test-777',
        notice: null,
      };
    },
  });

  await ctrl.sendAndOpen('¿Cuántas entradas se han vendido?');

  assert.ok(capturedOptions, 'sendAgentChatMessageFn must be invoked');
  assert.equal(capturedOptions.eventId, 'evt-test-777', 'Event context id must travel as eventId');
  assert.equal(capturedOptions.presentationId, null, 'Event context id must NOT travel as presentationId');

  ctrl.destroy();

  // Also test sendAgentChatMessage building JSON payload with event_id
  let sentBody = null;
  globalThis.fetch = async (url, opts) => {
    sentBody = JSON.parse(opts.body);
    return {
      ok: true,
      status: 200,
      headers: { get: () => 'application/json' },
      json: async () => ({
        message: 'OK',
        actions_taken: [],
        active_presentation_id: null,
        active_event_id: 'evt-test-777',
        notice: null,
      }),
    };
  };

  await sendAgentChatMessage({
    message: 'Hola Ressy',
    eventId: 'evt-test-777',
  });

  assert.equal(sentBody.event_id, 'evt-test-777', 'event_id must be sent in JSON payload');
  assert.equal(sentBody.presentation_id, null, 'presentation_id must be null for event context');

  console.log('✓ 11. Event context travels as event_id (not presentation_id) to agent chat API');
}

// 12. Browser preserves active_event_id from backend response and sends it on subsequent turns
{
  activePresentationContextSignal.set(null);

  const state = createChatState();
  assert.equal(state.get().activeContext, null, 'Initial activeContext must be null');

  let callCount = 0;
  let capturedCalls = [];

  const ctrl = createAgentChatController({
    chatState: state,
    sendAgentChatMessageFn: async (options) => {
      callCount += 1;
      capturedCalls.push(options);
      if (callCount === 1) {
        return {
          message: 'Evento creado exitosamente',
          actions_taken: [
            {
              tool: 'crear_evento',
              event_id: 'evt-rec-999',
              details: { nombre: 'Peña Criolla Barranco' },
            },
          ],
          active_presentation_id: null,
          active_event_id: 'evt-rec-999',
          notice: null,
        };
      }
      return {
        message: 'Reporte de entradas',
        actions_taken: [],
        active_presentation_id: null,
        active_event_id: 'evt-rec-999',
        notice: null,
      };
    },
  });

  // Turn 1: User asks to create an event without pre-existing context
  await ctrl.sendAndOpen('Crear peña criolla');

  const contextAfterTurn1 = state.get().activeContext;
  assert.ok(contextAfterTurn1, 'activeContext must be populated after receiving active_event_id');
  assert.equal(contextAfterTurn1.id, 'evt-rec-999');
  assert.equal(contextAfterTurn1.type, 'event');
  assert.equal(contextAfterTurn1.title, 'Peña Criolla Barranco');

  // Turn 2: Follow-up question must automatically carry the preserved eventId
  await ctrl.sendAndOpen('¿Cuántas entradas hay disponibles?');

  assert.equal(capturedCalls.length, 2, 'Two calls should have been made');
  const turn2Options = capturedCalls[1];
  assert.equal(turn2Options.eventId, 'evt-rec-999', 'Turn 2 must send preserved eventId');
  assert.equal(turn2Options.presentationId, null, 'Turn 2 presentationId must remain null');

  ctrl.destroy();
  console.log('✓ 12. active_event_id preserved in chatState and sent on subsequent turns');
}

// 13. Safe tool execution reactive refresh signals (presentations, items, events, expenses, leads)
{
  const dataRefreshPath = resolve(process.cwd(), 'frontend/js/data/agent-refresh.js');
  const { onAgentRefresh, agentRefreshSignal } = await import(pathToFileURL(dataRefreshPath).href);

  const capturedEvents = [];
  const unsubscribe = onAgentRefresh((event) => {
    capturedEvents.push(event);
  });

  const state = createChatState();
  const ctrl = createAgentChatController({
    chatState: state,
    sendAgentChatMessageFn: async () => ({
      message: 'Acciones seguras ejecutadas',
      actions_taken: [
        { tool: 'renombrar_presentacion', presentation_id: 'pres-1', status: 'success' },
        { tool: 'editar_elemento', presentation_id: 'pres-1', status: 'success' },
        { tool: 'reordenar_elemento', presentation_id: 'pres-1', status: 'success' },
        { tool: 'editar_evento', event_id: 'evt-1', status: 'success' },
        { tool: 'reabrir_evento', event_id: 'evt-1', status: 'success' },
        { tool: 'editar_gasto', event_id: 'evt-1', status: 'success' },
        { tool: 'editar_interesado', event_id: 'evt-1', status: 'success' },
        { tool: 'confirmar_interesado', event_id: 'evt-1', status: 'success' },
      ],
      active_presentation_id: 'pres-1',
      active_event_id: 'evt-1',
      notice: null,
    }),
  });

  await ctrl.sendAndOpen('Actualizar repertorio y evento');

  // Verify captured refresh scopes
  const scopes = capturedEvents.map((e) => e.scope);
  assert.ok(scopes.includes('catalog'), 'Must emit catalog refresh for renombrar_presentacion');
  assert.ok(scopes.includes('presentation'), 'Must emit presentation refresh for safe item/presentation edits');
  assert.ok(scopes.includes('events'), 'Must emit events refresh for editar_evento/reabrir_evento');
  assert.ok(scopes.includes('event'), 'Must emit event detail refresh for expenses, leads, and event updates');

  const presEvents = capturedEvents.filter((e) => e.scope === 'presentation');
  assert.ok(presEvents.every((e) => e.presentationId === 'pres-1'));

  const evtEvents = capturedEvents.filter((e) => e.scope === 'event');
  assert.ok(evtEvents.every((e) => e.eventId === 'evt-1'));

  unsubscribe();
  ctrl.destroy();
  console.log('✓ 13. Safe tool execution triggers reactive view refresh for presentations, items, events, expenses, and leads');
}

// 14. subir_afiche execution triggers reactive view refresh for event
{
  const dataRefreshPath = resolve(process.cwd(), 'frontend/js/data/agent-refresh.js');
  const { onAgentRefresh } = await import(pathToFileURL(dataRefreshPath).href);

  const capturedEvents = [];
  const unsubscribe = onAgentRefresh((event) => {
    capturedEvents.push(event);
  });

  const state = createChatState();
  const ctrl = createAgentChatController({
    chatState: state,
    sendAgentChatMessageFn: async () => ({
      message: 'Afiche actualizado',
      actions_taken: [
        { tool: 'subir_afiche', event_id: 'evt-poster-42', status: 'success' },
      ],
      active_event_id: 'evt-poster-42',
      notice: null,
    }),
  });

  await ctrl.sendAndOpen('Ponle este afiche');

  const evtEvents = capturedEvents.filter((e) => e.scope === 'event');
  assert.ok(evtEvents.length > 0, 'subir_afiche must emit event refresh');
  assert.equal(evtEvents[0].eventId, 'evt-poster-42', 'eventId must match target event');

  unsubscribe();
  ctrl.destroy();
  console.log('✓ 14. subir_afiche execution triggers reactive view refresh for event');
}

// 15. S1/T2: model control loads the current model on panel open (GET /api/agent/model)
//     and saves a valid choice through PATCH with saving/saved feedback.
{
  const modelCalls = [];
  let currentModel = 'gpt-4o-mini';
  const suggestions = ['gpt-4o-mini', 'gpt-4o'];

  globalThis.fetch = async (url, opts = {}) => {
    const method = (opts.method || 'GET').toUpperCase();
    if (String(url).includes('/api/agent/model')) {
      modelCalls.push({ url: String(url), method, body: opts.body });
      if (method === 'GET') {
        return {
          ok: true,
          status: 200,
          headers: { get: () => 'application/json' },
          json: async () => ({ model: currentModel, suggestions }),
        };
      }
      if (method === 'PATCH') {
        const parsed = JSON.parse(opts.body);
        if (!suggestions.includes(parsed.model)) {
          // Contract: invalid -> 400 {"error":"invalid_model"}
          return {
            ok: false,
            status: 400,
            headers: { get: () => 'application/json' },
            json: async () => ({ error: 'invalid_model' }),
          };
        }
        currentModel = parsed.model;
        return {
          ok: true,
          status: 200,
          headers: { get: () => 'application/json' },
          json: async () => ({ model: currentModel, suggestions }),
        };
      }
    }
    return {
      ok: false,
      status: 404,
      headers: { get: () => 'application/json' },
      json: async () => ({ error: { code: 'not_found', message: 'Not found' } }),
    };
  };

  const state = createChatState();
  const ctrl = createAgentChatController({ chatState: state });

  // No model request while the panel has never been opened
  assert.equal(modelCalls.length, 0, 'Model must not load before the panel opens');

  ctrl.open();
  await new Promise((r) => setTimeout(r, 20));

  assert.ok(
    modelCalls.some((c) => c.method === 'GET' && c.url.includes('/api/agent/model')),
    'Opening the panel must GET /api/agent/model'
  );

  const selectorEl = ctrl.panelEl.querySelector('.agent-model-selector');
  assert.ok(selectorEl !== null, 'Panel header must contain the model selector');
  const inputEl = selectorEl.querySelector('.agent-model-selector-input');
  const saveBtn = selectorEl.querySelector('.agent-model-selector-save');
  const statusEl = selectorEl.querySelector('.agent-model-selector-status');

  assert.equal(inputEl.value, 'gpt-4o-mini', 'Loaded model must be visible in the input');
  assert.equal(selectorEl.querySelectorAll('option').length, 2, 'Suggestions must render as datalist options');
  assert.ok(selectorEl.classList.contains('is-idle'), 'After load the selector returns to idle');

  // Save a valid model: PATCH body, saved feedback, visible value updated
  inputEl.value = 'gpt-4o';
  saveBtn.dispatchEvent(new Event('click'));
  await new Promise((r) => setTimeout(r, 20));

  const patchCall = modelCalls.find((c) => c.method === 'PATCH');
  assert.ok(patchCall, 'Save must PATCH /api/agent/model');
  assert.deepEqual(JSON.parse(patchCall.body), { model: 'gpt-4o' }, 'PATCH body must be {"model": string}');
  assert.equal(inputEl.value, 'gpt-4o', 'Saved model from the response must update the visible value');
  assert.ok(selectorEl.classList.contains('is-saved'));
  assert.ok(statusEl.textContent.includes('Saved'), 'Saved feedback must be announced');

  // Invalid model: 400 invalid_model -> error feedback, active model unchanged
  inputEl.value = 'not a valid model';
  saveBtn.dispatchEvent(new Event('click'));
  await new Promise((r) => setTimeout(r, 20));

  assert.ok(selectorEl.classList.contains('is-error'), 'Rejected model must show error state');
  assert.ok(statusEl.textContent.includes('Invalid model'), 'invalid_model must map to invalid feedback');
  assert.equal(currentModel, 'gpt-4o', 'Active model must be unchanged after rejection');
  assert.equal(inputEl.value, 'gpt-4o', 'Input must revert to the active model after rejection');

  ctrl.destroy();
  console.log('✓ 15. Panel open loads the model (GET), save PATCHes and shows saved/invalid feedback');
}

// 16. S1/T2: saving feedback while the PATCH is in flight (button disabled, status announced)
{
  const state = createChatState();
  let resolveSave = null;
  const ctrl = createAgentChatController({
    chatState: state,
    getAgentModelFn: async () => ({ model: 'm-old', suggestions: ['m-old', 'm-new'] }),
    updateAgentModelFn: () =>
      new Promise((res) => {
        resolveSave = () => res({ model: 'm-new', suggestions: ['m-old', 'm-new'] });
      }),
  });

  ctrl.open();
  await new Promise((r) => setTimeout(r, 10));

  const selectorEl = ctrl.panelEl.querySelector('.agent-model-selector');
  const inputEl = selectorEl.querySelector('.agent-model-selector-input');
  const saveBtn = selectorEl.querySelector('.agent-model-selector-save');
  const statusEl = selectorEl.querySelector('.agent-model-selector-status');

  assert.equal(inputEl.value, 'm-old');

  inputEl.value = 'm-new';
  saveBtn.dispatchEvent(new Event('click'));
  await new Promise((r) => setTimeout(r, 10));

  assert.ok(selectorEl.classList.contains('is-saving'), 'Saving state must be visible while the PATCH runs');
  assert.ok(saveBtn.hasAttribute('disabled'), 'Save button must be disabled while saving');
  assert.ok(statusEl.textContent.includes('Saving'), 'Saving feedback must be announced');
  assert.equal(inputEl.value, 'm-new', 'Typed value must remain while saving');

  resolveSave();
  await new Promise((r) => setTimeout(r, 10));

  assert.ok(selectorEl.classList.contains('is-saved'));
  assert.equal(saveBtn.hasAttribute('disabled'), false);
  assert.ok(statusEl.textContent.includes('Saved'));
  assert.equal(inputEl.value, 'm-new', 'Response model must update the visible value');

  ctrl.destroy();
  console.log('✓ 16. In-flight save shows saving feedback with a disabled button, then saved');
}

// 17. S1/T2: graceful API failure — load and save errors never break the panel
{
  const state = createChatState();
  const ctrl = createAgentChatController({
    chatState: state,
    getAgentModelFn: async () => {
      throw new ApiError(0, 'network_error', 'No se pudo conectar con el servidor.');
    },
    updateAgentModelFn: async () => {
      throw new ApiError(500, 'http_500', 'Server error');
    },
  });

  // Opening with a failing GET must not throw and must show error feedback
  ctrl.open();
  await new Promise((r) => setTimeout(r, 10));

  const selectorEl = ctrl.panelEl.querySelector('.agent-model-selector');
  const inputEl = selectorEl.querySelector('.agent-model-selector-input');
  const saveBtn = selectorEl.querySelector('.agent-model-selector-save');
  const statusEl = selectorEl.querySelector('.agent-model-selector-status');

  assert.ok(selectorEl.classList.contains('is-error'), 'Failed load must show the error state');
  assert.ok(statusEl.textContent.length > 0, 'Failed load must announce a message');
  assert.equal(saveBtn.hasAttribute('disabled'), false, 'Control stays usable after a failed load');

  // A failing save also degrades to error feedback without throwing
  inputEl.value = 'whatever';
  saveBtn.dispatchEvent(new Event('click'));
  await new Promise((r) => setTimeout(r, 10));

  assert.ok(selectorEl.classList.contains('is-error'));
  assert.ok(statusEl.textContent.includes('Could not save'), 'Non-400 failures must map to a generic save error');
  assert.equal(saveBtn.hasAttribute('disabled'), false);

  // The chat itself is untouched: sending still goes through the normal flow
  let chatCalled = false;
  globalThis.fetch = async (url) => {
    if (String(url).includes('/api/agent/chat')) chatCalled = true;
    if (isAsyncTurnsUrl(url)) return turnsNotFound();
    return {
      ok: true,
      status: 200,
      headers: { get: () => 'application/json' },
      json: async () => ({ message: 'ok', actions_taken: [] }),
    };
  };
  await ctrl.sendAndOpen('Hola');
  assert.equal(chatCalled, true, 'Chat send path must be unaffected by model-control failures');

  ctrl.destroy();
  console.log('✓ 17. Model load/save API failures degrade to error feedback without breaking chat');
}

// 18. S1/T2: API client functions hit the fixed contract endpoints
{
  const calls = [];
  globalThis.fetch = async (url, opts = {}) => {
    calls.push({ url: String(url), method: (opts.method || 'GET').toUpperCase(), body: opts.body });
    if (String(url).includes('/api/agent/model') && (opts.method || '').toUpperCase() === 'PATCH') {
      return {
        ok: false,
        status: 400,
        headers: { get: () => 'application/json' },
        json: async () => ({ error: 'invalid_model' }),
      };
    }
    return {
      ok: true,
      status: 200,
      headers: { get: () => 'application/json' },
      json: async () => ({ model: 'gpt-4o-mini', suggestions: ['gpt-4o-mini'] }),
    };
  };

  const loaded = await getAgentModel();
  assert.deepEqual(loaded, { model: 'gpt-4o-mini', suggestions: ['gpt-4o-mini'] });
  assert.equal(calls[0].method, 'GET');
  assert.ok(calls[0].url.includes('/api/agent/model'));

  let patchError = null;
  try {
    await updateAgentModel('bad model');
  } catch (err) {
    patchError = err;
  }
  assert.ok(patchError instanceof ApiError, 'PATCH rejection must surface as ApiError');
  assert.equal(patchError.status, 400);
  assert.equal(patchError.code, 'invalid_model', '400 {"error":"invalid_model"} must normalize to code invalid_model');
  assert.deepEqual(JSON.parse(calls[1].body), { model: 'bad model' });
  assert.equal(calls[1].method, 'PATCH');

  console.log('✓ 18. getAgentModel/updateAgentModel follow the GET/PATCH /api/agent/model contract');
}

console.log('All Agent Chat Route and Composition integration tests passed!');
