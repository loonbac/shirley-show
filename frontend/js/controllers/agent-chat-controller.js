import { createAgentChatPanel } from '../components/organisms/agent-chat-panel.js';
import { createAgentFloatingTrigger } from '../components/molecules/agent-chat-trigger.js';
import {
  sendAgentChatMessage,
  startAgentChatTurn,
  getAgentChatTurn,
  getAgentModel,
  updateAgentModel,
  apiErrorFromBody,
} from '../data/agent-chat-api.js';
import { emitAgentRefresh } from '../core/state/agent-refresh.js';
import { activePresentationContextSignal } from '../core/state/active-presentation-context.js';
import { stageModeSignal } from '../core/state/stage-mode-state.js';
import { containsYouTubeUrl } from '../utils/validation/contains-youtube-url.js';
import { isVocalSeparationIntent } from '../utils/validation/is-vocal-separation-intent.js';
import { isStagedAudioUnrelated } from '../utils/validation/is-staged-audio-unrelated.js';

let activeAgentChatController = null;

// sessionStorage key holding the in-flight async turn id so polling resumes after a page reload
const TURN_STORAGE_KEY = 'ressy_agent_turn_id';
const DEFAULT_POLL_INTERVAL_MS = 1500;
const MAX_POLL_FAILURES = 10;

function readPersistedTurnId() {
  try {
    if (typeof sessionStorage !== 'undefined' && sessionStorage) {
      const value = sessionStorage.getItem(TURN_STORAGE_KEY);
      return typeof value === 'string' && value ? value : null;
    }
  } catch {
    // storage unavailable (private mode, tests): nothing to resume
  }
  return null;
}

function persistTurnId(turnId) {
  try {
    if (typeof sessionStorage !== 'undefined' && sessionStorage) {
      sessionStorage.setItem(TURN_STORAGE_KEY, turnId);
    }
  } catch {
    // storage unavailable: the turn still runs, it just won't survive a reload
  }
}

function clearPersistedTurnId() {
  try {
    if (typeof sessionStorage !== 'undefined' && sessionStorage) {
      sessionStorage.removeItem(TURN_STORAGE_KEY);
    }
  } catch {
    // ignore
  }
}

/**
 * True when the async turns endpoint is not usable on this server (404/405 from an
 * older build) or the request never reached it (network error): the caller must
 * fall back to the synchronous POST /api/agent/chat.
 * @param {any} err
 * @returns {boolean}
 */
function isAsyncUnsupportedError(err) {
  const status = err && typeof err.status === 'number' ? err.status : null;
  return status === 404 || status === 405 || status === 0;
}

/**
 * Returns the currently active agent chat controller singleton instance, if initialized.
 * @returns {ReturnType<typeof createAgentChatController> | null}
 */
export function getActiveAgentChatController() {
  return activeAgentChatController;
}

/**
 * Controller orchestrating the Ressy AI Agent conversational lifecycle.
 * Manages the singleton panel, network dispatch, reactive view refresh signals,
 * and ephemeral state synchronization.
 *
 * @param {{
 *   chatState: any,
 * }} deps
 * @returns {{
 *   open: (initialMessage?: string) => void,
 *   close: () => void,
 *   toggle: () => void,
 *   sendAndOpen: (message: string) => Promise<void> | void,
 *   subscribe: (listener: (state: any) => void) => () => void,
 *   panelEl: HTMLElement,
 *   floatingTriggerEl: HTMLElement,
 *   destroy: () => void,
 * }}
 */
export function createAgentChatController(deps) {
  const {
    chatState,
    sendAgentChatMessageFn = sendAgentChatMessage,
    startAgentChatTurnFn = startAgentChatTurn,
    getAgentChatTurnFn = getAgentChatTurn,
    getAgentModelFn = getAgentModel,
    updateAgentModelFn = updateAgentModel,
    pollIntervalMs = DEFAULT_POLL_INTERVAL_MS,
    maxPollFailures = MAX_POLL_FAILURES,
  } = deps;

  const sessionId =
    (chatState && typeof chatState.get === 'function' && chatState.get().sessionId) ||
    (typeof crypto !== 'undefined' && crypto.randomUUID
      ? crypto.randomUUID()
      : `session-${Date.now()}-${Math.random().toString(36).slice(2, 11)}`);

  if (chatState && typeof chatState.setSessionId === 'function' && !chatState.get().sessionId) {
    chatState.setSessionId(sessionId);
  }

  // Initialize with current route context if present
  const initialRouteContext = activePresentationContextSignal.get();
  if (initialRouteContext) {
    chatState.setRouteContext(initialRouteContext);
  }

  // Sync route context changes into chat state
  const unsubscribeContext = activePresentationContextSignal.subscribe((context) => {
    chatState.setRouteContext(context);
  });

  // ---- In-panel chat model switch (S1/T2) -------------------------------------
  // Model UI state lives here, not in chatState: it is independent of the
  // chat/turn contracts, which stay unchanged.
  let model = '';
  let modelSuggestions = [];
  let modelStatus = 'idle'; // 'idle' | 'loading' | 'saving' | 'saved' | 'error'
  let modelStatusMessage = '';
  let destroyed = false;

  function syncModelToPanel() {
    panel.update({
      model,
      modelSuggestions,
      modelStatus,
      modelStatusMessage,
    });
  }

  function isInvalidModelError(err) {
    return Boolean(err) && (err.code === 'invalid_model' || err.status === 400);
  }

  async function loadModel() {
    try {
      if (destroyed) return;
      modelStatus = 'loading';
      modelStatusMessage = 'Loading model…';
      syncModelToPanel();
      const res = await getAgentModelFn();
      if (destroyed) return;
      model = res && typeof res.model === 'string' ? res.model : '';
      modelSuggestions = res && Array.isArray(res.suggestions) ? res.suggestions : [];
      modelStatus = 'idle';
      modelStatusMessage = '';
    } catch (err) {
      if (destroyed) return;
      modelStatus = 'error';
      modelStatusMessage = 'Could not load the current model.';
    }
    syncModelToPanel();
  }

  async function handleSaveModel(value) {
    try {
      if (destroyed || modelStatus === 'saving') return;
      const requested = typeof value === 'string' ? value.trim() : '';
      modelStatus = 'saving';
      modelStatusMessage = 'Saving…';
      syncModelToPanel();
      const res = await updateAgentModelFn(requested);
      if (destroyed) return;
      model = res && typeof res.model === 'string' ? res.model : requested;
      modelSuggestions = res && Array.isArray(res.suggestions) ? res.suggestions : modelSuggestions;
      modelStatus = 'saved';
      modelStatusMessage = 'Saved';
    } catch (err) {
      if (destroyed) return;
      // The active model is unchanged server-side: revert the input to it.
      modelStatus = 'error';
      modelStatusMessage = isInvalidModelError(err) ? 'Invalid model' : 'Could not save the model.';
    }
    syncModelToPanel();
  }

  const panel = createAgentChatPanel({
    isOpen: chatState.get().isOpen,
    activeContext: chatState.get().activeContext,
    messages: chatState.get().messages,
    pending: chatState.get().pending,
    pendingLabel: chatState.get().pendingLabel,
    progress: chatState.get().progress,
    draft: chatState.get().draft,
    attachment: chatState.get().attachment,
    notice: chatState.get().notice,
    model,
    modelSuggestions,
    modelStatus,
    modelStatusMessage,
    onSaveModel: (value) => {
      handleSaveModel(value);
    },
    onClose: () => {
      chatState.close();
    },
    onSend: (message) => {
      handleSend(message);
    },
    onChangeDraft: (draft) => {
      chatState.setDraft(draft);
    },
    onAttach: (file) => {
      chatState.setAttachment(file);
    },
    onRemoveAttachment: () => {
      chatState.clearAttachment();
    },
    onRetry: () => {
      handleRetry();
    },
  });

  // Keep panel updated with chat state changes
  const unsubscribeState = chatState.subscribe((newState) => {
    panel.update({
      isOpen: newState.isOpen,
      activeContext: newState.activeContext,
      messages: newState.messages,
      pending: newState.pending,
      pendingLabel: newState.pendingLabel,
      progress: newState.progress,
      draft: newState.draft,
      attachment: newState.attachment,
      notice: newState.notice,
    });
    floatingTrigger.update({
      isOpen: newState.isOpen,
      isBusy: newState.pending && !newState.isOpen,
    });
  });

  // Global floating bubble trigger mounted alongside panel
  const floatingTrigger = createAgentFloatingTrigger({
    isOpen: chatState.get().isOpen,
    isHidden: stageModeSignal ? stageModeSignal.get() : false,
    isBusy: chatState.get().pending && !chatState.get().isOpen,
    onClick: () => {
      toggle();
    },
  });

  // Stage Mode listener: hide floating trigger during live stage performance
  const unsubscribeStageMode = stageModeSignal
    ? stageModeSignal.subscribe((isStage) => {
        floatingTrigger.update({ isHidden: isStage });
        if (isStage && chatState.get().isOpen) {
          chatState.close();
        }
      })
    : () => {};

  // ---- Async turn polling (S6/S7) -------------------------------------------
  // The poll loop lives in this singleton controller, so navigating between
  // screens never stops it. The in-flight turn id is persisted in sessionStorage
  // so a full page reload resumes polling.
  let pollTimer = null;
  let pollFailures = 0;

  function stopPolling() {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    pollFailures = 0;
  }

  function isTurnActive(turnId) {
    const current = chatState.get();
    return current.pending && current.progress && current.progress.turnId === turnId;
  }

  function applyTurnStatus(turn, turnId, status) {
    if (!isTurnActive(turnId)) return;

    chatState.setTurnProgress({
      turnId,
      stages: status && Array.isArray(status.stages) ? status.stages : [],
      stage: status && typeof status.stage === 'string' ? status.stage : null,
      stageLabel: status && typeof status.stage_label === 'string' ? status.stage_label : null,
      elapsedMs: status && typeof status.elapsed_ms === 'number' ? status.elapsed_ms : 0,
    });

    if (!status || typeof status.status !== 'string') return;

    if (status.status === 'done') {
      stopPolling();
      clearPersistedTurnId();
      if (status.response) {
        finishTurnWithResponse(turn, status.response);
      } else {
        chatState.failTurn({
          generationId: turn.generationId,
          error: apiErrorFromBody(0, null),
        });
      }
    } else if (status.status === 'error') {
      stopPolling();
      clearPersistedTurnId();
      const turnError = status.error || {};
      const errorStatus = typeof turnError.status === 'number' ? turnError.status : 0;
      chatState.failTurn({
        generationId: turn.generationId,
        error: apiErrorFromBody(errorStatus, turnError.body),
      });
    }
  }

  async function pollTurn(turn, turnId) {
    if (!isTurnActive(turnId)) return;
    try {
      const status = await getAgentChatTurnFn(turnId, { signal: turn.abortController.signal });
      pollFailures = 0;
      applyTurnStatus(turn, turnId, status);
    } catch (err) {
      if (!isTurnActive(turnId)) return;
      const status = err && typeof err.status === 'number' ? err.status : 0;
      if (status === 404) {
        // turn_not_found: unknown or expired server-side
        stopPolling();
        clearPersistedTurnId();
        chatState.failTurn({ generationId: turn.generationId, error: err });
        return;
      }
      pollFailures += 1;
      if (pollFailures >= maxPollFailures) {
        stopPolling();
        clearPersistedTurnId();
        chatState.failTurn({ generationId: turn.generationId, error: err });
      }
      // transient network errors: keep polling, the turn may still finish
    }
  }

  function beginAsyncTurn(turn, turnId) {
    persistTurnId(turnId);
    chatState.setTurnProgress({
      turnId,
      stages: [],
      stage: null,
      stageLabel: null,
      elapsedMs: 0,
    });
    stopPolling();
    pollTimer = setInterval(() => {
      pollTurn(turn, turnId);
    }, pollIntervalMs);
    // First poll immediately so the first stage appears without waiting a cycle
    pollTurn(turn, turnId);
  }

  // Resume an in-flight async turn persisted before a page reload (S6/S4)
  const persistedTurnId = readPersistedTurnId();
  if (persistedTurnId && !chatState.get().pending) {
    const resumedTurn = chatState.resumeTurn({ turnId: persistedTurnId });
    beginAsyncTurn(resumedTurn, persistedTurnId);
  }

  async function handleSend(userMessage) {
    const priorState = chatState.get();
    if (priorState.pending) return;

    const attachment = priorState.attachment;

    let isVocalIntent = isVocalSeparationIntent(userMessage);
    if (!isVocalIntent && priorState.vocalSeparationPending) {
      if (!isStagedAudioUnrelated(userMessage, attachment)) {
        isVocalIntent = true;
      }
    }

    const turn = chatState.beginTurn({
      message: userMessage,
      attachment,
    });

    if (isVocalIntent) {
      chatState.setPendingLabel('separando voces…');
    }

    const stagedAudioId = chatState.get().stagedAudioId;

    // Prune history for the backend: extract only textual user & assistant messages
    const history = priorState.messages
      .filter((m) => m.role === 'user' || m.role === 'assistant')
      .map((m) => ({ role: m.role, content: m.content }));

    const isEventContext = priorState.activeContext && priorState.activeContext.type === 'event';
    const presentationId =
      priorState.conversationPresentationId ||
      (priorState.activeContext && !isEventContext ? priorState.activeContext.id : null);
    const eventId = isEventContext && !priorState.conversationPresentationId ? priorState.activeContext.id : null;

    const requestOptions = {
      message: userMessage,
      history,
      presentationId,
      eventId,
      stagedAudioId,
      conversationId: priorState.conversationId || null,
      sessionId,
      attachment,
      signal: turn.abortController.signal,
    };

    // S6: try the async turns endpoint first; older servers (404/405) fall back
    // to the synchronous POST /api/agent/chat with the exact same body.
    let turnId = null;
    try {
      const startResult = await startAgentChatTurnFn(requestOptions);
      if (startResult && typeof startResult.turn_id === 'string' && startResult.turn_id) {
        turnId = startResult.turn_id;
      }
    } catch (err) {
      if (!isAsyncUnsupportedError(err)) {
        // Validation and server errors behave exactly like the sync endpoint
        chatState.failTurn({ generationId: turn.generationId, error: err });
        return;
      }
      // Async unsupported/unreachable: fall through to the sync endpoint
    }

    if (turnId) {
      beginAsyncTurn(turn, turnId);
      return;
    }

    try {
      const response = await sendAgentChatMessageFn(requestOptions);
      finishTurnWithResponse(turn, response);
    } catch (err) {
      chatState.failTurn({
        generationId: turn.generationId,
        error: err,
      });
    }
  }

  function finishTurnWithResponse(turn, response) {
    chatState.resolveTurn({
      generationId: turn.generationId,
      response,
    });

    // Emit reactive refresh signals for confirmed actions
    const actions = (response && response.actions_taken) || [];
    let refreshedCatalog = false;
    let refreshedEvents = false;
    const refreshedPresentationIds = new Set();

    for (const act of actions) {
      if (act.status !== 'success') continue;

      if ((act.tool === 'create_presentation' || act.tool === 'renombrar_presentacion') && !refreshedCatalog) {
        emitAgentRefresh({ scope: 'catalog' });
        refreshedCatalog = true;
      }

      if (act.tool === 'eliminar_presentacion') {
        const targetId = act.presentation_id || response.active_presentation_id;
        if (targetId) {
          emitAgentRefresh({ scope: 'presentation', presentationId: targetId, removed: true });
          refreshedPresentationIds.add(targetId);
        }
        if (!refreshedCatalog) {
          emitAgentRefresh({ scope: 'catalog' });
          refreshedCatalog = true;
        }
      } else if (act.tool === 'eliminar_evento') {
        const targetEventId = act.event_id || response.active_event_id;
        if (targetEventId) {
          emitAgentRefresh({ scope: 'event', eventId: targetEventId, removed: true });
        }
        if (!refreshedEvents) {
          emitAgentRefresh({ scope: 'events' });
          refreshedEvents = true;
        }
      } else if (
        act.tool === 'add_lyrics' ||
        act.tool === 'add_note' ||
        act.tool === 'add_track_from_staged' ||
        act.tool === 'renombrar_presentacion' ||
        act.tool === 'reordenar_elemento' ||
        act.tool === 'editar_elemento' ||
        act.tool === 'eliminar_elemento'
      ) {
        const targetId = act.presentation_id || response.active_presentation_id;
        if (targetId) {
          emitAgentRefresh({ scope: 'presentation', presentationId: targetId });
          refreshedPresentationIds.add(targetId);
        }
      } else if (
        act.tool === 'crear_evento' ||
        act.tool === 'editar_evento' ||
        act.tool === 'reabrir_evento' ||
        act.tool === 'finalizar_evento'
      ) {
        if (!refreshedEvents) {
          emitAgentRefresh({ scope: 'events' });
          refreshedEvents = true;
        }
        const targetEventId = act.event_id || response.active_event_id;
        if (targetEventId) {
          emitAgentRefresh({ scope: 'event', eventId: targetEventId });
        }
      } else if (
        act.tool === 'vender_entradas' ||
        act.tool === 'confirmar_pago_entrada' ||
        act.tool === 'registrar_gasto' ||
        act.tool === 'registrar_interesado' ||
        act.tool === 'checkin_entrada' ||
        act.tool === 'editar_gasto' ||
        act.tool === 'editar_interesado' ||
        act.tool === 'confirmar_interesado' ||
        act.tool === 'eliminar_entrada' ||
        act.tool === 'eliminar_gasto' ||
        act.tool === 'eliminar_interesado' ||
        act.tool === 'subir_afiche'
      ) {
        const targetEventId = act.event_id || response.active_event_id;
        if (targetEventId) {
          emitAgentRefresh({ scope: 'event', eventId: targetEventId });
        }
      }
    }

    // A result addressed to a repertoire refreshes its open view even when the
    // user navigated away and the turn produced no explicit item action.
    const destinationPresentationId =
      (response && response.active_presentation_id) || chatState.get().conversationPresentationId;
    if (destinationPresentationId && !refreshedPresentationIds.has(destinationPresentationId)) {
      emitAgentRefresh({ scope: 'presentation', presentationId: destinationPresentationId });
    }
  }

  function handleRetry() {
    const currentState = chatState.get();
    if (currentState.draft || currentState.attachment) {
      handleSend(currentState.draft);
    }
  }

  function open(initialMessage) {
    chatState.open();
    // Refresh the visible model every time the panel opens (S1/T2)
    loadModel();
    if (initialMessage && typeof initialMessage === 'string' && initialMessage.trim()) {
      return handleSend(initialMessage.trim());
    }
  }

  function close() {
    chatState.close();
  }

  function toggle() {
    if (chatState.get().isOpen) {
      close();
    } else {
      open();
    }
  }

  function sendAndOpen(message) {
    return open(message);
  }

  function destroy() {
    destroyed = true;
    if (activeAgentChatController === controller) {
      activeAgentChatController = null;
    }
    unsubscribeContext();
    unsubscribeState();
    unsubscribeStageMode();
    stopPolling();
    chatState.cancelTurn();
    panel.destroy();
    if (typeof floatingTrigger.destroy === 'function') {
      floatingTrigger.destroy();
    }
  }

  const controller = {
    open,
    close,
    toggle,
    sendAndOpen,
    subscribe: (listener) => chatState.subscribe(listener),
    panelEl: panel.el,
    floatingTriggerEl: floatingTrigger.el,
    floatingTrigger,
    sessionId,
    destroy,
  };

  activeAgentChatController = controller;

  return controller;
}
