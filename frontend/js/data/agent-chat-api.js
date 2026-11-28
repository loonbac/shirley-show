import { requestJson, ApiError } from './request-json.js';

export const MAX_AUDIO_BYTES = 100 * 1024 * 1024; // 104,857,600 bytes (100 MiB)
export const MAX_POSTER_BYTES = 10 * 1024 * 1024; // 10,485,760 bytes (10 MiB)
export const ALLOWED_AUDIO_EXTENSIONS = ['.mp3', '.wav', '.m4a'];
export const ALLOWED_IMAGE_EXTENSIONS = ['.jpg', '.jpeg', '.png', '.webp'];

/**
 * Validates an attachment against audio or image constraints.
 * 
 * @param {{ name: string, size: number, type?: string }} file
 * @returns {{ valid: true, kind: 'audio' | 'image' | null } | { valid: false, error: { code: string, message: string } }}
 */
export function validateAgentAttachment(file) {
  if (!file) {
    return { valid: true, kind: null };
  }

  const name = (file.name || '').toLowerCase();
  const type = (file.type || '').toLowerCase();

  const isImage =
    ALLOWED_IMAGE_EXTENSIONS.some((ext) => name.endsWith(ext)) ||
    type.startsWith('image/') ||
    type === 'image/jpeg' ||
    type === 'image/png' ||
    type === 'image/webp';

  const isAudio =
    ALLOWED_AUDIO_EXTENSIONS.some((ext) => name.endsWith(ext)) ||
    type.startsWith('audio/') ||
    type === 'audio/mpeg' ||
    type === 'audio/wav' ||
    type === 'audio/x-m4a';

  if (isImage) {
    if (file.size > MAX_POSTER_BYTES) {
      return {
        valid: false,
        error: {
          code: 'file_too_large',
          message: 'El archivo de imagen supera el límite máximo de 10 MiB.',
        },
      };
    }
    return { valid: true, kind: 'image' };
  }

  if (isAudio) {
    if (file.size > MAX_AUDIO_BYTES) {
      return {
        valid: false,
        error: {
          code: 'file_too_large',
          message: 'El archivo de audio supera el límite máximo de 100 MiB.',
        },
      };
    }
    return { valid: true, kind: 'audio' };
  }

  return {
    valid: false,
    error: {
      code: 'unsupported_format',
      message: 'Formato no soportado. Se admiten archivos de audio (.mp3, .wav, .m4a) o imágenes (.jpg, .jpeg, .png, .webp).',
    },
  };
}

/**
 * Validates an audio attachment against size and extension constraints (backward-compatible wrapper).
 * 
 * @param {{ name: string, size: number }} file
 * @returns {{ valid: true } | { valid: false, error: { code: string, message: string } }}
 */
export function validateAudioAttachment(file) {
  const res = validateAgentAttachment(file);
  if (!res.valid) {
    return res;
  }
  if (res.kind === 'image') {
    return {
      valid: false,
      error: {
        code: 'unsupported_format',
        message: 'Formato de audio no soportado. Se permiten únicamente archivos .mp3, .wav y .m4a.',
      },
    };
  }
  return { valid: true };
}

/**
 * Builds the request body for a chat turn, shared by the sync and async endpoints.
 * Uses FormData for turns with an attached file, JSON otherwise.
 * Client-side attachment validation throws the same ApiError the sync endpoint always threw.
 *
 * @param {{
 *   message: string,
 *   history?: Array<{ role: 'user' | 'assistant', content: string }>,
 *   presentationId?: string | null,
 *   eventId?: string | null,
 *   stagedAudioId?: string | null,
 *   conversationId?: string | null,
 *   sessionId?: string | null,
 *   attachment?: File | null,
 * }} options
 * @returns {{ body: FormData | Object }}
 */
function buildChatRequestBody(options) {
  const {
    message,
    history = [],
    presentationId = null,
    eventId = null,
    stagedAudioId = null,
    conversationId = null,
    sessionId = null,
    attachment = null,
  } = options;

  const activeSessionId = sessionId || options.session_id || null;

  if (attachment) {
    const validation = validateAgentAttachment(attachment);
    if (!validation.valid) {
      throw new ApiError(400, validation.error.code, validation.error.message, 'file');
    }

    const formData = new FormData();
    formData.append('message', message || '');
    formData.append('history', JSON.stringify(history));
    if (presentationId) {
      formData.append('presentation_id', presentationId);
    }
    if (eventId) {
      formData.append('event_id', eventId);
    }
    if (stagedAudioId) {
      formData.append('staged_audio_id', stagedAudioId);
    }
    if (conversationId) {
      formData.append('conversation_id', conversationId);
    }
    if (activeSessionId) {
      formData.append('session_id', activeSessionId);
    }
    formData.append('file', attachment);
    return { body: formData };
  }

  const jsonBody = {
    message: message || '',
    history,
    presentation_id: presentationId || null,
    event_id: eventId || null,
    staged_audio_id: stagedAudioId || null,
    ...(conversationId ? { conversation_id: conversationId } : {}),
    ...(activeSessionId ? { session_id: activeSessionId } : {}),
  };
  return { body: jsonBody };
}

/**
 * Dispatches a chat message to Ressy AI Agent backend (synchronous endpoint).
 * Uses JSON for text-only messages, and FormData for turns with an attached audio file.
 *
 * @param {{
 *   message: string,
 *   history?: Array<{ role: 'user' | 'assistant', content: string }>,
 *   presentationId?: string | null,
 *   eventId?: string | null,
 *   stagedAudioId?: string | null,
 *   attachment?: File | null,
 *   signal?: AbortSignal,
 * }} options
 * @returns {Promise<{
 *   message: string,
 *   actions_taken: Array<any>,
 *   active_presentation_id: string | null,
 *   active_event_id: string | null,
 *   notice: { code: string, retryable: boolean } | null,
 * }>}
 */
export async function sendAgentChatMessage(options) {
  const { signal } = options;
  const { body } = buildChatRequestBody(options);

  try {
    return await requestJson('/api/agent/chat', {
      method: 'POST',
      body,
      signal,
    });
  } catch (err) {
    throw classifyChatError(err);
  }
}

/**
 * Starts an asynchronous agent turn (POST /api/agent/chat/turns).
 * Same request body/parsing and same validation errors as the sync endpoint;
 * on success the server answers 202 {"turn_id": "...", "status": "running"} and
 * the turn keeps running server-side. A 404/405 means the server predates this
 * endpoint and the caller should fall back to sendAgentChatMessage.
 *
 * @param {Parameters<typeof sendAgentChatMessage>[0]} options
 * @returns {Promise<{ turn_id: string, status: string }>}
 */
export async function startAgentChatTurn(options) {
  const { signal } = options;
  const { body } = buildChatRequestBody(options);

  try {
    return await requestJson('/api/agent/chat/turns', {
      method: 'POST',
      body,
      signal,
    });
  } catch (err) {
    throw classifyChatError(err);
  }
}

/**
 * Polls an asynchronous agent turn (GET /api/agent/chat/turns/{turn_id}).
 *
 * @param {string} turnId
 * @param {{ signal?: AbortSignal }} [options={}]
 * @returns {Promise<{
 *   turn_id: string,
 *   status: 'running' | 'done' | 'error',
 *   elapsed_ms: number,
 *   stage: string | null,
 *   stage_label: string | null,
 *   stages: Array<{ stage: string, label: string, at_ms: number }>,
 *   response: Object | null,
 *   error: { status: number, body: Object } | null,
 * }>}
 */
export async function getAgentChatTurn(turnId, options = {}) {
  const { signal } = options;
  return await requestJson(`/api/agent/chat/turns/${encodeURIComponent(turnId)}`, {
    method: 'GET',
    signal,
  });
}

/**
 * Rebuilds the exact ApiError the sync endpoint would have thrown for a given
 * HTTP status and error body, so async turn errors render identically.
 *
 * @param {number} status
 * @param {any} body
 * @returns {ApiError & { retryable?: boolean }}
 */
export function apiErrorFromBody(status, body) {
  const errorObj = body && body.error ? body.error : {};
  const code = errorObj.code || `http_${status}`;
  const message = errorObj.message || `Error ${status}`;
  return classifyChatError(new ApiError(status, code, message, errorObj.field));
}

/**
 * Loads the active chat model and the curated suggestion list (panel model switch).
 * GET /api/agent/model -> 200 {"model": string, "suggestions": string[]}
 *
 * @param {{ signal?: AbortSignal }} [options={}]
 * @returns {Promise<{ model: string, suggestions: string[] }>}
 */
export async function getAgentModel(options = {}) {
  const { signal } = options;
  return await requestJson('/api/agent/model', {
    method: 'GET',
    signal,
  });
}

/**
 * Stores a new chat model; it applies to the next turn (panel model switch).
 * PATCH /api/agent/model with {"model": string} -> 200 same shape as GET;
 * invalid values -> 400 {"error":"invalid_model"} and the active model is unchanged.
 * The 400 body carries the code as a plain string, so it is normalized here into
 * the usual ApiError code shape.
 *
 * @param {string} model
 * @param {{ signal?: AbortSignal }} [options={}]
 * @returns {Promise<{ model: string, suggestions: string[] }>}
 */
export async function updateAgentModel(model, options = {}) {
  const { signal } = options;
  try {
    return await requestJson('/api/agent/model', {
      method: 'PATCH',
      body: { model },
      signal,
    });
  } catch (err) {
    if (err instanceof ApiError && err.status === 400 && err.code !== 'invalid_model') {
      throw new ApiError(400, 'invalid_model', err.message, err.field);
    }
    throw err;
  }
}

/**
 * Probes the GPU processor presence state.
 * Cheap, read-only 3-second probe without side effects.
 *
 * @param {{ signal?: AbortSignal }} [options={}]
 * @returns {Promise<{ mode: 'local' | 'colab', pc_online: boolean }>}
 */
export async function getGpuStatus(options = {}) {
  const { signal } = options;
  return await requestJson('/api/agent/gpu-status', {
    method: 'GET',
    signal,
  });
}

/**
 * Resolves the appropriate pending typing indicator label for a vocal separation
 * intent based on genuine GPU presence status.
 *
 * @param {{ mode?: string, pc_online?: boolean } | null} [gpuStatus=null]
 * @returns {'separando voces…'}
 */
export function resolveVocalPendingLabel(gpuStatus) {
  return 'separando voces…';
}

/**
 * Classifies network and HTTP errors into standardized error descriptors.
 * @param {any} err
 * @returns {ApiError & { retryable?: boolean }}
 */
function classifyChatError(err) {
  if (err instanceof ApiError) {
    let retryable = true;
    if (err.code === 'provider_auth' || err.code === 'agent_unconfigured' || err.code === 'invalid_request') {
      retryable = false;
    }
    err.retryable = retryable;
    return err;
  }

  return new ApiError(0, 'network_error', 'No se pudo conectar con el servidor.');
}
