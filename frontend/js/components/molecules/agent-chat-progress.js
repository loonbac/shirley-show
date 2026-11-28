import { createElement } from '../../utils/dom/create-element.js';
import { createIcon } from '../atoms/icon.js';

/**
 * Formats milliseconds as mm:ss for the elapsed-time readout.
 * @param {number} ms
 * @returns {string}
 */
export function formatElapsedMs(ms) {
  const totalSeconds = Math.max(0, Math.floor((ms || 0) / 1000));
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
}

function prefersReducedMotion() {
  try {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  } catch {
    return false;
  }
}

/**
 * Progress card shown in the chat panel while an async agent turn runs (S7).
 * Ordered list of the stages received from the server: done stages get a check,
 * the current one a subtle spinner (disabled under prefers-reduced-motion), the
 * current stage label prominent, elapsed time mm:ss ticking every second, and an
 * aria-live polite status for screen readers.
 *
 * @param {{
 *   stages?: Array<{ stage: string, label: string, at_ms?: number }>,
 *   stage?: string | null,
 *   stageLabel?: string | null,
 *   elapsedMs?: number,
 *   tickMs?: number,
 * }} [options]
 * @returns {{
 *   el: HTMLElement,
 *   update: (props: { stages?: Array<any>, stage?: string | null, stageLabel?: string | null, elapsedMs?: number }) => void,
 *   destroy: () => void,
 * }}
 */
export function createAgentChatProgress(options = {}) {
  const tickMs = typeof options.tickMs === 'number' && options.tickMs > 0 ? options.tickMs : 1000;

  let stages = Array.isArray(options.stages) ? options.stages : [];
  let currentStage = typeof options.stage === 'string' ? options.stage : null;
  let stageLabel = typeof options.stageLabel === 'string' ? options.stageLabel : null;
  let elapsedMs = typeof options.elapsedMs === 'number' ? options.elapsedMs : 0;
  let baseAt = Date.now();
  let timer = null;

  const reducedMotion = prefersReducedMotion();

  const labelEl = createElement('div', { class: 'agent-chat-progress-label' }, [
    stageLabel || 'Ressy está trabajando…',
  ]);
  const elapsedEl = createElement('div', { class: 'agent-chat-progress-elapsed' }, [formatElapsedMs(elapsedMs)]);
  const headerEl = createElement('div', { class: 'agent-chat-progress-header' }, [labelEl, elapsedEl]);

  // Visually hidden live region announcing stage changes to screen readers
  const statusEl = createElement('span', { class: 'agent-chat-progress-status', 'aria-live': 'polite' }, [
    `${stageLabel || 'Ressy está trabajando…'} ${formatElapsedMs(elapsedMs)}`,
  ]);

  const listEl = createElement('ol', { class: 'agent-chat-progress-stages' });

  const el = createElement(
    'div',
    {
      class: `agent-chat-progress${reducedMotion ? ' reduced-motion' : ''}`,
      role: 'status',
    },
    [headerEl, statusEl, listEl]
  );

  function currentStageIndex() {
    if (!currentStage) return -1;
    const idx = stages.findIndex((s) => s && s.stage === currentStage);
    return idx === -1 ? stages.length - 1 : idx;
  }

  function renderStages() {
    listEl.innerHTML = '';
    const currentIdx = currentStageIndex();
    stages.forEach((stageEntry, idx) => {
      if (!stageEntry || typeof stageEntry.stage !== 'string') return;
      const isDone = currentIdx === -1 ? false : idx < currentIdx;
      const isCurrent = idx === currentIdx;
      const label = typeof stageEntry.label === 'string' && stageEntry.label ? stageEntry.label : stageEntry.stage;

      let indicator;
      if (isDone) {
        indicator = createIcon({ name: 'check', size: 'sm', className: 'agent-chat-progress-check' });
      } else if (isCurrent) {
        indicator = createElement('span', { class: 'agent-chat-progress-spinner', 'aria-hidden': 'true' });
      } else {
        indicator = createElement('span', { class: 'agent-chat-progress-dot', 'aria-hidden': 'true' });
      }

      const labelEl2 = createElement('span', { class: 'agent-chat-progress-stage-label' }, [label]);
      const li = createElement(
        'li',
        {
          class: `agent-chat-progress-stage${isDone ? ' is-done' : ''}${isCurrent ? ' is-current' : ''}`,
          'data-stage': stageEntry.stage,
        },
        [indicator, labelEl2]
      );
      listEl.appendChild(li);
    });
  }

  function renderElapsed() {
    elapsedEl.textContent = formatElapsedMs(elapsedMs + (Date.now() - baseAt));
  }

  function renderStatus() {
    statusEl.textContent = `${stageLabel || 'Ressy está trabajando…'} ${elapsedEl.textContent}`;
  }

  renderStages();
  renderElapsed();
  renderStatus();

  function startTimer() {
    if (timer !== null) return;
    timer = setInterval(() => {
      renderElapsed();
      renderStatus();
    }, tickMs);
  }

  function stopTimer() {
    if (timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  }

  function update(nextProps = {}) {
    if (nextProps.stages !== undefined) {
      stages = Array.isArray(nextProps.stages) ? nextProps.stages : [];
    }
    if (nextProps.stage !== undefined) {
      currentStage = typeof nextProps.stage === 'string' ? nextProps.stage : null;
    }
    if (nextProps.stageLabel !== undefined) {
      stageLabel = typeof nextProps.stageLabel === 'string' ? nextProps.stageLabel : null;
    }
    if (nextProps.elapsedMs !== undefined && typeof nextProps.elapsedMs === 'number') {
      elapsedMs = nextProps.elapsedMs;
      baseAt = Date.now();
    }

    labelEl.textContent = stageLabel || 'Ressy está trabajando…';
    renderStages();
    renderElapsed();
    renderStatus();
    // The elapsed ticker only runs while the card is actually shown
    startTimer();
  }

  function destroy() {
    stopTimer();
  }

  return { el, update, destroy };
}
