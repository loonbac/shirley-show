import { createElement } from '../../utils/dom/create-element.js';

let selectorCounter = 0;

/**
 * Compact chat-model selector for the Ressy panel header (S1/T2).
 * Shows the active model in a text input backed by a datalist of curated
 * suggestions plus a Save button; loading/saving/saved/error feedback is
 * rendered in an aria-live status element.
 *
 * @param {{
 *   model?: string,
 *   suggestions?: string[],
 *   status?: 'idle' | 'loading' | 'saving' | 'saved' | 'error',
 *   statusMessage?: string,
 *   onSave?: (model: string) => void,
 * }} [props]
 * @returns {{
 *   el: HTMLElement,
 *   inputEl: HTMLInputElement,
 *   datalistEl: HTMLElement,
 *   saveBtnEl: HTMLButtonElement,
 *   statusEl: HTMLElement,
 *   update: (props: Partial<typeof props>) => void,
 * }}
 */
export function createAgentModelSelector(props = {}) {
  let {
    model = '',
    suggestions = [],
    status = 'idle',
    statusMessage = '',
    onSave,
  } = props;

  selectorCounter += 1;
  const inputId = `agent-model-selector-input-${selectorCounter}`;
  const datalistId = `agent-model-selector-options-${selectorCounter}`;

  const labelEl = createElement('label', { class: 'agent-model-selector-label', for: inputId }, [
    'Model',
  ]);

  const inputEl = createElement('input', {
    type: 'text',
    id: inputId,
    class: 'agent-model-selector-input',
    list: datalistId,
    placeholder: 'Model id',
    autocomplete: 'off',
    spellcheck: 'false',
    'aria-label': 'Chat model',
  });
  inputEl.value = model;

  const datalistEl = createElement('datalist', { id: datalistId });

  const saveBtnEl = createElement(
    'button',
    {
      type: 'button',
      class: 'agent-model-selector-save',
      onClick: () => {
        if (status === 'saving' || status === 'loading') return;
        if (typeof onSave === 'function') {
          onSave(String(inputEl.value || ''));
        }
      },
    },
    ['Save']
  );

  const statusEl = createElement(
    'span',
    {
      class: 'agent-model-selector-status',
      role: 'status',
      'aria-live': 'polite',
    },
    [statusMessage]
  );

  const controlsEl = createElement('div', { class: 'agent-model-selector-controls' }, [
    inputEl,
    datalistEl,
    saveBtnEl,
  ]);

  const el = createElement(
    'div',
    {
      class: `agent-model-selector is-${status}`,
      role: 'group',
      'aria-label': 'Chat model',
    },
    [labelEl, controlsEl, statusEl]
  );

  function renderSuggestions() {
    datalistEl.innerHTML = '';
    for (const suggestion of suggestions) {
      if (typeof suggestion !== 'string' || !suggestion) continue;
      datalistEl.appendChild(createElement('option', { value: suggestion }));
    }
  }

  function renderStatus() {
    el.classList.remove('is-idle', 'is-loading', 'is-saving', 'is-saved', 'is-error');
    el.classList.add(`is-${status}`);
    statusEl.textContent = statusMessage || '';
    const busy = status === 'saving' || status === 'loading';
    if (busy) {
      saveBtnEl.setAttribute('disabled', '');
    } else {
      saveBtnEl.removeAttribute('disabled');
    }
  }

  renderSuggestions();
  renderStatus();

  function update(nextProps = {}) {
    if (nextProps.onSave !== undefined) onSave = nextProps.onSave;
    if (nextProps.status !== undefined) status = nextProps.status;
    if (nextProps.statusMessage !== undefined) statusMessage = String(nextProps.statusMessage);
    if (nextProps.suggestions !== undefined) {
      suggestions = Array.isArray(nextProps.suggestions) ? nextProps.suggestions : [];
      renderSuggestions();
    }
    if (nextProps.model !== undefined) {
      model = String(nextProps.model);
      // While a request is in flight the input keeps the user's typed text;
      // otherwise the input mirrors the last known active model.
      if (status !== 'saving' && status !== 'loading') {
        inputEl.value = model;
      }
    }
    renderStatus();
  }

  return { el, inputEl, datalistEl, saveBtnEl, statusEl, update };
}
