import assert from 'node:assert/strict';
import { test } from 'node:test';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { setupDomEnvironment } from '../../tests/fake-dom.mjs';

setupDomEnvironment();

const load = (relativePath) => import(pathToFileURL(resolve(process.cwd(), relativePath)).href);

const { createChatState } = await load('frontend/js/core/state/chat-state.js');
const { createAgentChatController } = await load('frontend/js/controllers/agent-chat-controller.js');
const { activePresentationContextSignal } = await load('frontend/js/core/state/active-presentation-context.js');
const { stageModeSignal } = await load('frontend/js/core/state/stage-mode-state.js');

const TURN_STORAGE_KEY = 'ressy_agent_turn_id';

function installSessionStorage() {
  const store = new Map();
  globalThis.sessionStorage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
    clear: () => store.clear(),
  };
  return globalThis.sessionStorage;
}

function resetSignals() {
  activePresentationContextSignal.set(null);
  stageModeSignal.set(false);
}

function jsonResponse(status, body) {
  return {
    ok: status >= 200 && status < 300,
    status,
    headers: { get: () => 'application/json' },
    json: async () => body,
  };
}

function notFound() {
  return jsonResponse(404, { error: { code: 'not_found', message: 'Not found' } });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitFor(cond, timeoutMs = 3000) {
  const start = Date.now();
  while (!cond()) {
    if (Date.now() - start > timeoutMs) throw new Error('waitFor timeout');
    await sleep(2);
  }
}

const STAGES_ALL = [
  { stage: 'thinking', label: 'Pensando', at_ms: 0 },
  { stage: 'uploading', label: 'Subiendo el audio', at_ms: 400 },
  { stage: 'separating', label: 'Separando las voces', at_ms: 1200 },
];

function runningStatus(turnId, pollCount) {
  if (pollCount === 1) {
    return {
      turn_id: turnId,
      status: 'running',
      elapsed_ms: 900,
      stage: 'uploading',
      stage_label: 'Subiendo el audio',
      stages: STAGES_ALL.slice(0, 2),
      response: null,
      error: null,
    };
  }
  return {
    turn_id: turnId,
    status: 'running',
    elapsed_ms: 4200,
    stage: 'separating',
    stage_label: 'Separando las voces',
    stages: STAGES_ALL,
    response: null,
    error: null,
  };
}

function doneStatus(turnId) {
  return {
    turn_id: turnId,
    status: 'done',
    elapsed_ms: 65000,
    stage: null,
    stage_label: null,
    stages: STAGES_ALL,
    response: {
      message: 'Pista separada y guardada en Peña del Viernes',
      actions_taken: [
        { tool: 'add_track_from_staged', status: 'success', presentation_id: 'pres-elegido' },
      ],
      active_presentation_id: 'pres-elegido',
      active_presentation_title: 'Peña del Viernes',
      conversation_id: 'conv-async-1',
      notice: null,
    },
    error: null,
  };
}

// S6/S7: 202 + running x2 + done -> the response is handled exactly once and storage is cleaned
test('S6: turno asíncrono (202, running x2, done) procesa la respuesta una sola vez', async () => {
  installSessionStorage();
  resetSignals();
  sessionStorage.removeItem(TURN_STORAGE_KEY);

  const calls = [];
  const turnId = 'turn-async-1';
  let pollCount = 0;
  globalThis.fetch = async (url, opts = {}) => {
    const u = String(url);
    calls.push({ url: u, method: opts.method || 'GET', body: opts.body });
    if (u.includes('/api/agent/chat/turns') && (opts.method || 'POST') === 'POST') {
      return jsonResponse(202, { turn_id: turnId, status: 'running' });
    }
    if (u.includes(`/api/agent/chat/turns/${turnId}`)) {
      pollCount += 1;
      return jsonResponse(200, pollCount <= 2 ? runningStatus(turnId, pollCount) : doneStatus(turnId));
    }
    return notFound();
  };

  const chatState = createChatState();
  const controller = createAgentChatController({ chatState, pollIntervalMs: 5 });

  try {
    await controller.sendAndOpen('Separa los coros y guárdalos en Peña del Viernes');
    assert.equal(sessionStorage.getItem(TURN_STORAGE_KEY), turnId, 'el turn_id en vuelo debe persistirse');

    await waitFor(() => !chatState.get().pending);

    const assistants = chatState.get().messages.filter((m) => m.role === 'assistant');
    assert.equal(assistants.length, 1, 'la respuesta del turno asíncrono se incorpora una sola vez');
    assert.equal(assistants[0].content, 'Pista separada y guardada en Peña del Viernes');
    assert.equal(chatState.get().conversationId, 'conv-async-1');
    assert.equal(chatState.get().activeContext.id, 'pres-elegido');
    assert.equal(chatState.get().progress, null, 'el progreso se limpia al terminar');
    assert.equal(sessionStorage.getItem(TURN_STORAGE_KEY), null, 'el turn_id persistido se limpia al terminar');

    const pollsAtDone = pollCount;
    await sleep(40);
    assert.equal(pollCount, pollsAtDone, 'no debe seguir sondeando después de done');

    const postTurns = calls.filter((c) => c.url.includes('/api/agent/chat/turns') && c.method === 'POST');
    const syncChat = calls.filter((c) => c.url === '/api/agent/chat');
    assert.equal(postTurns.length, 1, 'un solo POST a /api/agent/chat/turns');
    assert.equal(syncChat.length, 0, 'no debe caer al endpoint síncrono cuando el asíncrono responde 202');
    const sentBody = JSON.parse(postTurns[0].body);
    assert.equal(sentBody.message, 'Separa los coros y guárdalos en Peña del Viernes');
    assert.ok(pollCount >= 3, 'debe sondear GET /turns/{id} hasta done');
  } finally {
    controller.destroy();
  }
});

// S7: the progress card renders the stages in order, the current label, elapsed mm:ss and aria-live
test('S7: la tarjeta de progreso dibuja los stages en orden con label, elapsed y aria-live', async () => {
  installSessionStorage();
  resetSignals();
  sessionStorage.removeItem(TURN_STORAGE_KEY);

  const turnId = 'turn-stages';
  let pollCount = 0;
  globalThis.fetch = async (url, opts = {}) => {
    const u = String(url);
    if (u.includes('/api/agent/chat/turns') && (opts.method || 'POST') === 'POST') {
      return jsonResponse(202, { turn_id: turnId, status: 'running' });
    }
    if (u.includes(`/api/agent/chat/turns/${turnId}`)) {
      pollCount += 1;
      return jsonResponse(200, runningStatus(turnId, Math.min(pollCount, 2)));
    }
    return notFound();
  };

  const chatState = createChatState();
  const controller = createAgentChatController({ chatState, pollIntervalMs: 5 });

  try {
    const inFlight = controller.sendAndOpen('Separa la pista');
    await waitFor(() => {
      const card = controller.panelEl.querySelector('.agent-chat-progress');
      return card && card.querySelectorAll('.agent-chat-progress-stage').length === 3;
    });

    const card = controller.panelEl.querySelector('.agent-chat-progress');
    const items = Array.from(card.querySelectorAll('.agent-chat-progress-stage'));
    assert.deepEqual(
      items.map((li) => li.getAttribute('data-stage')),
      ['thinking', 'uploading', 'separating'],
      'los stages se renderizan en el orden recibido'
    );
    assert.ok(items[0].classList.contains('is-done'), 'el stage superado queda marcado como hecho');
    assert.ok(items[1].classList.contains('is-done'), 'uploading ya terminó cuando el actual es separating');
    assert.ok(items[2].classList.contains('is-current'), 'el stage actual queda marcado');
    assert.ok(items[2].querySelector('.agent-chat-progress-spinner'), 'el stage actual muestra spinner');

    assert.match(
      card.querySelector('.agent-chat-progress-label').textContent,
      /Separando las voces/,
      'el stage_label actual se muestra de forma prominente'
    );
    assert.match(
      card.querySelector('.agent-chat-progress-elapsed').textContent,
      /^\d{2}:\d{2}$/,
      'el elapsed se muestra en formato mm:ss'
    );
    const statusEl = card.querySelector('.agent-chat-progress-status');
    assert.equal(statusEl.getAttribute('aria-live'), 'polite', 'estado accesible con aria-live polite');
    assert.match(statusEl.textContent, /Separando las voces/);

    // Trigger bubble shows in-progress work while the panel is closed
    chatState.close();
    assert.ok(
      controller.floatingTriggerEl.className.includes('is-busy'),
      'el bubble flotante muestra que hay trabajo en curso con el panel cerrado'
    );
    assert.equal(controller.floatingTriggerEl.getAttribute('aria-busy'), 'true');

    await inFlight;
    // turn never finishes in this mock; teardown must stop everything
  } finally {
    controller.destroy();
    sessionStorage.removeItem(TURN_STORAGE_KEY);
  }
});

// S6: 404/405 on POST /api/agent/chat/turns (older server) falls back to the sync endpoint
test('S6: 404 en POST /turns cae al endpoint síncrono /api/agent/chat con el mismo body', async () => {
  installSessionStorage();
  resetSignals();
  sessionStorage.removeItem(TURN_STORAGE_KEY);

  const calls = [];
  globalThis.fetch = async (url, opts = {}) => {
    const u = String(url);
    calls.push({ url: u, method: opts.method || 'GET', body: opts.body });
    if (u.includes('/api/agent/chat/turns')) return notFound();
    if (u === '/api/agent/chat') {
      return jsonResponse(200, {
        message: 'Listo (sync)',
        actions_taken: [],
        active_presentation_id: null,
        conversation_id: 'conv-sync',
        notice: null,
      });
    }
    return notFound();
  };

  const chatState = createChatState();
  const controller = createAgentChatController({ chatState, pollIntervalMs: 5 });

  try {
    await controller.sendAndOpen('Hola Ressy');
    await waitFor(() => !chatState.get().pending);

    const postTurns = calls.filter((c) => c.url.includes('/api/agent/chat/turns') && c.method === 'POST');
    const syncChat = calls.filter((c) => c.url === '/api/agent/chat' && c.method === 'POST');
    assert.equal(postTurns.length, 1, 'se intentó el endpoint asíncrono primero');
    assert.equal(syncChat.length, 1, 'tras el 404 se usa el endpoint síncrono');
    const sentBody = JSON.parse(syncChat[0].body);
    assert.equal(sentBody.message, 'Hola Ressy');
    assert.equal(sentBody.conversation_id, undefined, 'conversation_id ausente antes de la primera respuesta');

    const assistants = chatState.get().messages.filter((m) => m.role === 'assistant');
    assert.equal(assistants.length, 1);
    assert.equal(assistants[0].content, 'Listo (sync)');
    assert.equal(chatState.get().conversationId, 'conv-sync');
    assert.equal(sessionStorage.getItem(TURN_STORAGE_KEY), null, 'el fallback síncrono no persiste turn_id');
    assert.equal(chatState.get().progress, null);
  } finally {
    controller.destroy();
  }
});

// S6/S4: an in-flight turn_id persisted in sessionStorage resumes polling after a page reload
test('S6/S4: el turn_id persistido en sessionStorage se reanuda al recrear el controlador', async () => {
  installSessionStorage();
  resetSignals();
  const turnId = 'turn-resume';
  sessionStorage.setItem(TURN_STORAGE_KEY, turnId);

  const calls = [];
  globalThis.fetch = async (url, opts = {}) => {
    const u = String(url);
    calls.push({ url: u, method: opts.method || 'GET' });
    if (u.includes(`/api/agent/chat/turns/${turnId}`)) {
      return jsonResponse(200, doneStatus(turnId));
    }
    return notFound();
  };

  const chatState = createChatState();
  const controller = createAgentChatController({ chatState, pollIntervalMs: 5 });

  try {
    assert.equal(chatState.get().pending, true, 'el turno reanudado queda pendiente de inmediato');
    assert.ok(
      controller.panelEl.querySelector('.agent-chat-progress'),
      'al reanudar se muestra la tarjeta de progreso'
    );

    await waitFor(() => !chatState.get().pending);

    const postCalls = calls.filter((c) => c.method === 'POST');
    assert.equal(postCalls.length, 0, 'reanudar no reenvía el turno, solo sondea');
    const assistants = chatState.get().messages.filter((m) => m.role === 'assistant');
    assert.equal(assistants.length, 1, 'la respuesta reanudada se incorpora una sola vez');
    assert.equal(assistants[0].content, 'Pista separada y guardada en Peña del Viernes');
    assert.equal(chatState.get().conversationId, 'conv-async-1');
    assert.equal(sessionStorage.getItem(TURN_STORAGE_KEY), null);
  } finally {
    controller.destroy();
  }
});

// S6: an error turn renders exactly like today's sync error
test('S6: un turno que termina en error muestra el mismo notice que el endpoint síncrono', async () => {
  installSessionStorage();
  resetSignals();
  sessionStorage.removeItem(TURN_STORAGE_KEY);

  const turnId = 'turn-error';
  let pollCount = 0;
  globalThis.fetch = async (url, opts = {}) => {
    const u = String(url);
    if (u.includes('/api/agent/chat/turns') && (opts.method || 'POST') === 'POST') {
      return jsonResponse(202, { turn_id: turnId, status: 'running' });
    }
    if (u.includes(`/api/agent/chat/turns/${turnId}`)) {
      pollCount += 1;
      if (pollCount === 1) return jsonResponse(200, runningStatus(turnId, 1));
      return jsonResponse(200, {
        turn_id: turnId,
        status: 'error',
        elapsed_ms: 3000,
        stage: null,
        stage_label: null,
        stages: STAGES_ALL.slice(0, 2),
        response: null,
        error: {
          status: 400,
          body: { error: { code: 'invalid_request', message: 'El mensaje no puede estar vacío.', field: 'message' } },
        },
      });
    }
    return notFound();
  };

  const chatState = createChatState();
  const controller = createAgentChatController({ chatState, pollIntervalMs: 5 });

  try {
    await controller.sendAndOpen('Separa la pista');
    await waitFor(() => !chatState.get().pending);

    const notice = chatState.get().notice;
    assert.ok(notice, 'el error del turno asíncrono deja notice');
    assert.equal(notice.code, 'invalid_request');
    assert.equal(notice.message, 'El mensaje no puede estar vacío.');
    assert.equal(notice.retryable, false, 'invalid_request no es retryable, igual que en el síncrono');
    assert.equal(sessionStorage.getItem(TURN_STORAGE_KEY), null);
    assert.equal(chatState.get().progress, null);
    const assistants = chatState.get().messages.filter((m) => m.role === 'assistant');
    assert.equal(assistants.length, 0, 'un turno con error no agrega mensaje de asistente');
  } finally {
    controller.destroy();
  }
});
