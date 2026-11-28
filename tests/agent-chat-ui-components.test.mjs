import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { resolve } from 'node:path';
import { setupDomEnvironment } from './fake-dom.mjs';

setupDomEnvironment();

const iconModulePath = resolve(process.cwd(), 'frontend/js/components/atoms/icon.js');
const { createIcon } = await import(pathToFileURL(iconModulePath).href);

const triggerModulePath = resolve(process.cwd(), 'frontend/js/components/molecules/agent-chat-trigger.js');
const { createAgentChatTrigger } = await import(pathToFileURL(triggerModulePath).href);

const bubbleModulePath = resolve(process.cwd(), 'frontend/js/components/molecules/agent-message-bubble.js');
const { createAgentMessageBubble } = await import(pathToFileURL(bubbleModulePath).href);

const typingModulePath = resolve(process.cwd(), 'frontend/js/components/molecules/agent-typing-indicator.js');
const { createAgentTypingIndicator } = await import(pathToFileURL(typingModulePath).href);

const chipModulePath = resolve(process.cwd(), 'frontend/js/components/molecules/agent-attachment-chip.js');
const { createAgentAttachmentChip } = await import(pathToFileURL(chipModulePath).href);

const toolCardModulePath = resolve(process.cwd(), 'frontend/js/components/molecules/agent-tool-card.js');
const { createAgentToolCard } = await import(pathToFileURL(toolCardModulePath).href);

const modelSelectorModulePath = resolve(process.cwd(), 'frontend/js/components/molecules/agent-model-selector.js');
const { createAgentModelSelector } = await import(pathToFileURL(modelSelectorModulePath).href);

const composerModulePath = resolve(process.cwd(), 'frontend/js/components/organisms/agent-chat-composer.js');
const { createAgentChatComposer } = await import(pathToFileURL(composerModulePath).href);

const panelModulePath = resolve(process.cwd(), 'frontend/js/components/organisms/agent-chat-panel.js');
const { createAgentChatPanel } = await import(pathToFileURL(panelModulePath).href);

const shortcutsModulePath = resolve(process.cwd(), 'frontend/js/behaviors/bind-agent-chat-shortcuts.js');
const { bindAgentChatShortcuts } = await import(pathToFileURL(shortcutsModulePath).href);

const focusTrapModulePath = resolve(process.cwd(), 'frontend/js/behaviors/use-focus-trap.js');
const { useFocusTrap } = await import(pathToFileURL(focusTrapModulePath).href);

const stickToBottomModulePath = resolve(process.cwd(), 'frontend/js/behaviors/use-stick-to-bottom.js');
const { useStickToBottom } = await import(pathToFileURL(stickToBottomModulePath).href);

console.log('Running Agent Chat UI Components and Behaviors Test Harness...');

// 1. New SVG icons in icon.js
{
  const sparkles = createIcon({ name: 'sparkles' });
  assert.ok(sparkles.getAttribute('class').includes('icon'));
  assert.ok(sparkles.innerHTML.length > 0);

  const send = createIcon({ name: 'send' });
  assert.ok(send.getAttribute('class').includes('icon'));
  assert.ok(send.innerHTML.length > 0);

  const paperclip = createIcon({ name: 'paperclip' });
  assert.ok(paperclip.getAttribute('class').includes('icon'));
  assert.ok(paperclip.innerHTML.length > 0);

  const bot = createIcon({ name: 'bot' });
  assert.ok(bot.getAttribute('class').includes('icon'));
  assert.ok(bot.innerHTML.length > 0);

  console.log('✓ 1. Required SVG icons (sparkles, send, paperclip, bot) present and valid');
}

// 2. Molecule: Agent Chat Trigger (touch target >= 48px, label, shortcut)
{
  let clicked = false;
  const trigger = createAgentChatTrigger({
    onClick: () => { clicked = true; },
  });

  assert.ok(trigger.el.classList.contains('agent-chat-trigger'));
  assert.equal(trigger.el.getAttribute('type'), 'button');
  assert.ok(trigger.el.textContent.includes('Ressy'));
  assert.ok(trigger.el.textContent.includes('K')); // Keyboard shortcut hint

  trigger.el.dispatchEvent(new Event('click'));
  assert.equal(clicked, true);

  console.log('✓ 2. Agent chat trigger molecule has accessible label, shortcut hint, and handles click');
}

// 3. Molecule: Agent Message Bubble (role distinction, safe text escaping, tool cards)
{
  // User bubble
  const userBubble = createAgentMessageBubble({
    message: {
      id: 'm1',
      role: 'user',
      content: 'Hola Ressy',
      timestamp: Date.now(),
    },
  });
  assert.ok(userBubble.el.classList.contains('agent-message-bubble'));
  assert.ok(userBubble.el.classList.contains('agent-message-bubble--user'));
  assert.ok(userBubble.el.textContent.includes('Hola Ressy'));

  // Assistant bubble with potentially malicious HTML / script
  const maliciousContent = `<script>alert('xss')</script><img src=x onerror=alert(1)>Verso 1\nVerso 2`;
  const assistantBubble = createAgentMessageBubble({
    message: {
      id: 'm2',
      role: 'assistant',
      content: maliciousContent,
      actions: [
        {
          tool: 'create_presentation',
          presentation_id: 'pres-1',
          summary: 'Presentación creada',
          status: 'success',
        },
      ],
      timestamp: Date.now(),
    },
  });

  assert.ok(assistantBubble.el.classList.contains('agent-message-bubble--assistant'));
  // Safe escaping verification: script and img tags must NOT exist as element nodes!
  assert.equal(assistantBubble.el.querySelectorAll('script').length, 0, 'No active script tags allowed');
  assert.equal(assistantBubble.el.querySelectorAll('img').length, 0, 'No active img tags allowed');
  // Text content must preserve the literal characters, escaped.
  assert.ok(assistantBubble.el.textContent.includes("<script>alert('xss')</script>"));

  // Newlines become paragraph structure, not a literal "\n" in `textContent`.
  //
  // This assertion used to demand `"Verso 1\nVerso 2"`, which was true while the
  // bubble set `textContent` directly. `a0a87ca` (PR #38, "render assistant
  // replies as Markdown") made the assistant bubble go through the Markdown
  // renderer, and that turns each line into its own paragraph -- correct for a
  // chat surface, and the reason the old assertion started failing.
  //
  // The product is not broken: the three safety assertions above still hold. The
  // assertion was pinned to the old producer. What matters is that both lines are
  // present and that they are separate blocks.
  const texto = assistantBubble.el.textContent;
  assert.ok(texto.includes("Verso 1"), "the first line must survive rendering");
  assert.ok(texto.includes("Verso 2"), "the second line must survive rendering");
  assert.ok(
    !texto.includes("Verso 1\nVerso 2"),
    "newlines must become block structure, not stay literal inside one text node"
  );
  // Tool card rendered
  assert.ok(assistantBubble.el.querySelector('.agent-tool-card') !== null);

  console.log('✓ 3. Agent message bubble renders roles cleanly, safely escapes malicious strings, and displays tool receipts');
}

// 4. Molecule: Agent Typing Indicator (golden dots + accessible live region)
{
  const indicator = createAgentTypingIndicator();
  assert.ok(indicator.el.classList.contains('agent-typing-indicator'));
  assert.equal(indicator.el.getAttribute('aria-live'), 'polite');
  assert.ok(indicator.el.textContent.includes('Ressy está pensando...'));
  assert.ok(indicator.el.querySelector('.agent-typing-dots') !== null);

  console.log('✓ 4. Agent typing indicator has aria-live="polite" and pulsing dots container');
}

// 5. Molecule: Agent Attachment Chip
{
  let removed = false;
  const chip = createAgentAttachmentChip({
    file: { name: 'audio_grabacion.mp3', size: 5.4 * 1024 * 1024 },
    onRemove: () => { removed = true; },
  });

  assert.ok(chip.el.classList.contains('agent-attachment-chip'));
  assert.ok(chip.el.textContent.includes('audio_grabacion.mp3'));
  assert.ok(chip.el.textContent.includes('5.4 MB'));

  const removeBtn = chip.el.querySelector('.agent-attachment-chip-remove');
  assert.ok(removeBtn !== null);
  assert.ok(removeBtn.getAttribute('aria-label') !== null);

  removeBtn.dispatchEvent(new Event('click'));
  assert.equal(removed, true);

  console.log('✓ 5. Agent attachment chip displays file name, formatted size, and accessible remove button');
}

// 6. Molecule: Agent Tool Card
{
  const card = createAgentToolCard({
    action: {
      tool: 'add_lyrics',
      summary: 'Letra "Estribillo" añadida al show',
      status: 'success',
    },
  });

  assert.ok(card.el.classList.contains('agent-tool-card'));
  assert.ok(card.el.textContent.includes('Letra "Estribillo" añadida al show'));
  assert.ok(card.el.querySelector('.agent-tool-card-icon') !== null);

  console.log('✓ 6. Agent tool card renders action receipt badge');
}

// 7. Organism: Agent Chat Composer (keyboard handlers, disabled state)
{
  let sentMessage = null;
  let draftChanged = null;
  let attachClicked = false;

  const composer = createAgentChatComposer({
    draft: 'Letra de canción',
    attachment: null,
    pending: false,
    onSend: (msg) => { sentMessage = msg; },
    onChangeDraft: (val) => { draftChanged = val; },
    onAttachClick: () => { attachClicked = true; },
    onRemoveAttachment: () => {},
  });

  assert.ok(composer.el.classList.contains('agent-chat-composer'));
  const textarea = composer.textareaEl;
  assert.equal(textarea.value, 'Letra de canción');

  const attachBtn = composer.attachBtnEl;
  attachBtn.dispatchEvent(new Event('click'));
  assert.equal(attachClicked, true);

  // Shift+Enter does NOT submit
  const shiftEnterEv = new Event('keydown');
  shiftEnterEv.key = 'Enter';
  shiftEnterEv.shiftKey = true;
  shiftEnterEv.preventDefault = () => {};
  textarea.dispatchEvent(shiftEnterEv);
  assert.equal(sentMessage, null, 'Shift+Enter must not submit');

  // Enter submits
  const enterEv = new Event('keydown');
  enterEv.key = 'Enter';
  enterEv.shiftKey = false;
  let defaultPrevented = false;
  enterEv.preventDefault = () => { defaultPrevented = true; };
  textarea.dispatchEvent(enterEv);
  assert.equal(defaultPrevented, true);
  assert.equal(sentMessage, 'Letra de canción');

  // When pending: controls disabled
  composer.update({ pending: true });
  assert.equal(textarea.hasAttribute('disabled'), true);
  assert.equal(attachBtn.hasAttribute('disabled'), true);
  assert.equal(composer.sendBtnEl.hasAttribute('disabled'), true);

  console.log('✓ 7. Agent chat composer handles Enter, Shift+Enter, and pending disablement');
}

// 8. Organism: Agent Chat Panel (dialog accessibility, context badge, backdrop)
{
  let closed = false;
  const panel = createAgentChatPanel({
    isOpen: true,
    activeContext: { id: 'show-1', title: 'Concierto Acústico' },
    messages: [],
    pending: false,
    draft: '',
    attachment: null,
    onClose: () => { closed = true; },
    onSend: () => {},
    onChangeDraft: () => {},
    onAttachClick: () => {},
    onRemoveAttachment: () => {},
  });

  const dialogEl = panel.dialogEl;
  assert.equal(dialogEl.getAttribute('role'), 'dialog');
  assert.equal(dialogEl.getAttribute('aria-modal'), 'true');

  // Context badge displays show title
  const badgeEl = panel.contextBadgeEl;
  assert.ok(badgeEl.textContent.includes('Concierto Acústico'));

  // Updating to catalog mode
  panel.update({ activeContext: null });
  assert.ok(badgeEl.textContent.includes('Modo catálogo'));

  // Close button
  const closeBtn = panel.closeBtnEl;
  closeBtn.dispatchEvent(new Event('click'));
  assert.equal(closed, true);

  console.log('✓ 8. Agent chat panel dialog attributes, context badge, and close action');
}

// 9. Behavior: Shortcuts and Stage Mode suppression
{
  let toggledCount = 0;
  let isStage = false;

  const cleanup = bindAgentChatShortcuts({
    onToggleChat: () => { toggledCount += 1; },
    isStageModeActive: () => isStage,
  });

  // Ctrl+K when Stage Mode is inactive -> toggles chat
  const ctrlKEv = new Event('keydown');
  ctrlKEv.key = 'k';
  ctrlKEv.ctrlKey = true;
  ctrlKEv.preventDefault = () => {};
  window.dispatchEvent(ctrlKEv);
  assert.equal(toggledCount, 1, 'Ctrl+K should toggle chat when not in Stage Mode');

  // Cmd+K (metaKey) on Mac
  const cmdKEv = new Event('keydown');
  cmdKEv.key = 'k';
  cmdKEv.metaKey = true;
  cmdKEv.preventDefault = () => {};
  window.dispatchEvent(cmdKEv);
  assert.equal(toggledCount, 2, 'Cmd+K should toggle chat when not in Stage Mode');

  // In Stage Mode: Ctrl+K is suppressed!
  isStage = true;
  window.dispatchEvent(ctrlKEv);
  assert.equal(toggledCount, 2, 'Ctrl+K must be suppressed during Stage Mode');

  cleanup();
  console.log('✓ 9. Global Ctrl+K / Cmd+K shortcut listener with Stage Mode suppression');
}

// 10. TRIANGULATE: Edge cases in UI rendering
{
  // A. Extremely long filenames without overflowing composer
  const longName = 'grabacion_ensayo_acustico_en_vivo_con_guitarra_y_arreglos_de_cuerdas_final_v2_completa_2026.mp3';
  const chipLong = createAgentAttachmentChip({
    file: { name: longName, size: 25 * 1024 * 1024 },
    onRemove: () => {},
  });
  assert.ok(chipLong.el.querySelector('.agent-attachment-chip-name').textContent === longName);
  assert.ok(chipLong.el.classList.contains('agent-attachment-chip'));

  // B. Multiline lyrics formatting preserved with line breaks
  const stanzas = 'Estrofa 1:\nBajo la luz dorada del escenario\n\nEstrofa 2:\nShirley canta su melodía';
  const lyricBubble = createAgentMessageBubble({
    message: {
      id: 'lyr-1',
      role: 'assistant',
      content: stanzas,
      timestamp: Date.now(),
    },
  });
  // Lyrics must keep every line, as separate blocks.
  //
  // This used to compare `textContent` against the raw string, which held while
  // the bubble set `textContent` directly. Since `a0a87ca` (PR #38) the assistant
  // bubble renders Markdown, and a blank line between stanzas becomes a paragraph
  // break: the words survive, the literal "\n" does not. Asserting the structure
  // is what the reader actually receives; asserting the raw bytes was testing the
  // old producer.
  const textEl = lyricBubble.el.querySelector('.agent-message-text');
  const textContent = textEl.textContent;
  for (const linea of ['Estrofa 1:', 'Bajo la luz dorada del escenario', 'Estrofa 2:', 'Shirley canta su melodía']) {
    assert.ok(textContent.includes(linea), `lyric line must survive rendering: ${linea}`);
  }
  assert.ok(
    textEl.querySelectorAll('p').length >= 2,
    'the blank line between stanzas must become separate blocks, not one run of text'
  );

  // C. Disabled state during pending prevents duplicate submits
  let sendCount = 0;
  const pendingComposer = createAgentChatComposer({
    draft: 'Mensaje pendiente',
    attachment: null,
    pending: true,
    onSend: () => { sendCount += 1; },
  });

  // Try Enter keydown while pending
  const enterEv = new Event('keydown');
  enterEv.key = 'Enter';
  enterEv.preventDefault = () => {};
  pendingComposer.textareaEl.dispatchEvent(enterEv);
  assert.equal(sendCount, 0, 'Enter key must NOT trigger send while pending');

  // Try clicking send button while pending
  pendingComposer.sendBtnEl.dispatchEvent(new Event('click'));
  assert.equal(sendCount, 0, 'Send button click must NOT trigger send while pending');

  // D. prefers-reduced-motion respected in useStickToBottom
  let scrollToCall = null;
  const mockContainer = {
    scrollHeight: 1000,
    scrollTop: 900,
    clientHeight: 100,
    scrollTo: (opts) => { scrollToCall = opts; },
  };

  // Mock window.matchMedia for reduced motion = true
  window.matchMedia = (query) => {
    if (query === '(prefers-reduced-motion: reduce)') {
      return { matches: true };
    }
    return { matches: false };
  };

  const stickAuto = useStickToBottom(mockContainer);
  stickAuto.scrollToBottom(true);
  assert.equal(scrollToCall.behavior, 'auto', 'Behavior must be "auto" when prefers-reduced-motion is true');

  // Mock window.matchMedia for reduced motion = false
  window.matchMedia = () => ({ matches: false });
  const stickSmooth = useStickToBottom(mockContainer);
  stickSmooth.scrollToBottom(true);
  assert.equal(scrollToCall.behavior, 'smooth', 'Behavior must be "smooth" when prefers-reduced-motion is false');

  console.log('✓ 10. Triangulation edge cases (long filenames, lyrics multiline, pending lock, reduced motion)');
}

// 11. Escape key dismissal and focus restoration
{
  let closeTriggered = false;
  const triggerBtn = document.createElement('button');
  triggerBtn.setAttribute('id', 'origin-trigger');
  document.body.appendChild(triggerBtn);
  triggerBtn.focus();
  assert.equal(document.activeElement, triggerBtn);

  const panel = createAgentChatPanel({
    isOpen: true,
    activeContext: null,
    messages: [],
    pending: false,
    draft: '',
    attachment: null,
    onClose: () => {
      closeTriggered = true;
    },
    onSend: () => {},
    onChangeDraft: () => {},
    onAttachClick: () => {},
    onRemoveAttachment: () => {},
  });
  document.body.appendChild(panel.el);

  // Focus was moved to composer textarea
  assert.equal(document.activeElement.tagName.toLowerCase(), 'textarea');

  // Dispatch Escape keydown event on window
  const escapeEv = new Event('keydown');
  escapeEv.key = 'Escape';
  escapeEv.preventDefault = () => {};
  window.dispatchEvent(escapeEv);
  assert.equal(closeTriggered, true, 'Escape key on window must invoke onClose callback');

  // Closing panel deactivates trap and restores focus
  panel.update({ isOpen: false });
  assert.equal(document.activeElement, triggerBtn, 'Focus must be restored to previous active element on panel close');

  panel.destroy();
  console.log('✓ 11. Escape key closes panel and restores focus to previous active element');
}

// 12. Layout constraints: 580px desktop, 100vw x 100dvh mobile, safe-area insets
{
  const cssPath = resolve(process.cwd(), 'frontend/styles/organisms/agent-chat-panel.css');
  const cssContent = readFileSync(cssPath, 'utf-8');

  // Desktop 580px constraint
  assert.ok(
    cssContent.includes('@media (min-width: 769px)') && cssContent.includes('width: 580px'),
    'Desktop CSS must enforce exactly 580px panel width'
  );

  // Mobile 100vw x 100dvh constraint
  assert.ok(
    cssContent.includes('@media (max-width: 768px)') &&
      cssContent.includes('width: 100vw') &&
      cssContent.includes('height: 100dvh'),
    'Mobile CSS must enforce 100vw and 100dvh fullscreen overlay'
  );

  // Safe area insets
  assert.ok(
    cssContent.includes('safe-area-inset-top') && cssContent.includes('safe-area-inset-bottom'),
    'Mobile CSS must account for safe-area insets'
  );

  console.log('✓ 12. Responsive layout verified (580px desktop, 100vw x 100dvh mobile, safe-area insets)');
}

// 13. Notice rendering with code fallback and retry button
{
  let retryClicked = false;
  const panel = createAgentChatPanel({
    isOpen: true,
    activeContext: null,
    messages: [
      {
        id: 'msg-u1',
        role: 'user',
        content: 'Crear show acústico',
      },
    ],
    pending: false,
    draft: 'Crear show acústico',
    attachment: null,
    notice: {
      code: 'provider_unavailable',
      retryable: true,
      // note: notice.message is missing!
    },
    onClose: () => {},
    onSend: () => {},
    onChangeDraft: () => {},
    onAttachClick: () => {},
    onRemoveAttachment: () => {},
    onRetry: () => {
      retryClicked = true;
    },
  });

  const noticeBanner = panel.el.querySelector('.agent-chat-notice-banner');
  assert.ok(noticeBanner !== null);
  assert.equal(noticeBanner.style.display, 'flex');

  const noticeText = panel.el.querySelector('.agent-chat-notice-text');
  assert.ok(noticeText !== null);
  assert.ok(
    noticeText.textContent.includes('proveedor de IA no está disponible'),
    'Notice text must be derived from notice.code when notice.message is absent'
  );

  const retryBtn = panel.el.querySelector('.agent-chat-retry-btn');
  assert.ok(retryBtn !== null, 'Actionable retry button must be rendered');
  retryBtn.dispatchEvent(new Event('click'));
  assert.equal(retryClicked, true, 'Clicking retry button must trigger onRetry callback');

  console.log('✓ 13. Notice rendered from notice.code fallback with actionable retry button');
}

// 14. Typing indicator dynamic label and setLabel method
{
  const customIndicator = createAgentTypingIndicator({ label: 'Ressy está descargando el audio…' });
  assert.equal(customIndicator.el.getAttribute('aria-live'), 'polite');
  assert.equal(customIndicator.el.getAttribute('aria-label'), 'Ressy está descargando el audio…');
  assert.ok(customIndicator.el.textContent.includes('Ressy está descargando el audio…'));

  // Test setLabel method
  assert.equal(typeof customIndicator.setLabel, 'function', 'createAgentTypingIndicator must expose setLabel');
  customIndicator.setLabel('Ressy está pensando...');
  assert.equal(customIndicator.el.getAttribute('aria-label'), 'Ressy está pensando...');
  assert.ok(customIndicator.el.textContent.includes('Ressy está pensando...'));

  // Test panel rendering dynamic label
  const panel = createAgentChatPanel({
    isOpen: true,
    activeContext: null,
    messages: [],
    pending: true,
    pendingLabel: 'Ressy está descargando el audio…',
    onClose: () => {},
    onSend: () => {},
  });

  const typingEl = panel.transcriptEl.querySelector('.agent-typing-indicator');
  assert.ok(typingEl !== null);
  assert.equal(typingEl.getAttribute('aria-live'), 'polite');
  assert.equal(typingEl.getAttribute('aria-label'), 'Ressy está descargando el audio…');
  assert.ok(typingEl.textContent.includes('Ressy está descargando el audio…'));

  // Panel update to dismiss indicator
  panel.update({ pending: false });
  assert.equal(panel.transcriptEl.querySelector('.agent-typing-indicator'), null, 'Typing indicator must be removed when pending is false');

  panel.destroy();
  console.log('✓ 14. Typing indicator supports dynamic label, setLabel, and panel propagation');
}

// 15. Molecule: Agent Model Selector (input + datalist + save + aria-live feedback)
{
  let savedValue = null;
  const selector = createAgentModelSelector({
    model: 'gpt-4o-mini',
    suggestions: ['gpt-4o-mini', 'gpt-4o'],
    status: 'idle',
    statusMessage: '',
    onSave: (value) => { savedValue = value; },
  });

  assert.ok(selector.el.classList.contains('agent-model-selector'));
  assert.equal(selector.el.getAttribute('role'), 'group');
  assert.equal(selector.el.getAttribute('aria-label'), 'Chat model');

  const inputEl = selector.inputEl;
  assert.ok(inputEl.classList.contains('agent-model-selector-input'));
  assert.equal(inputEl.value, 'gpt-4o-mini', 'Current model must be visible in the input');
  const datalistId = inputEl.getAttribute('list');
  assert.ok(datalistId, 'Input must reference a datalist via the list attribute');
  assert.equal(selector.datalistEl.getAttribute('id'), datalistId);
  const options = selector.el.querySelectorAll('option');
  assert.equal(options.length, 2, 'One datalist option per suggestion');
  assert.equal(options[0].getAttribute('value'), 'gpt-4o-mini');
  assert.equal(options[1].getAttribute('value'), 'gpt-4o');

  // Accessible label is wired to the input
  const labelEl = selector.el.querySelector('.agent-model-selector-label');
  assert.ok(labelEl !== null);
  assert.equal(labelEl.getAttribute('for'), inputEl.getAttribute('id'));

  // Status live region
  assert.equal(selector.statusEl.getAttribute('aria-live'), 'polite');
  assert.equal(selector.statusEl.getAttribute('role'), 'status');

  // Save dispatches the typed value
  inputEl.value = 'gpt-4o';
  selector.saveBtnEl.dispatchEvent(new Event('click'));
  assert.equal(savedValue, 'gpt-4o', 'Save button must emit the input value');

  // update() re-renders suggestions and the visible model
  selector.update({ suggestions: ['a', 'b', 'c'], model: 'm-new', status: 'saved', statusMessage: 'Saved' });
  assert.equal(selector.el.querySelectorAll('option').length, 3);
  assert.equal(selector.inputEl.value, 'm-new');
  assert.ok(selector.el.classList.contains('is-saved'));
  assert.equal(selector.statusEl.textContent, 'Saved');
  assert.equal(selector.saveBtnEl.hasAttribute('disabled'), false);

  // saving state disables the save button and shows feedback
  selector.update({ status: 'saving', statusMessage: 'Saving…', model: 'm-keep' });
  assert.ok(selector.el.classList.contains('is-saving'));
  assert.equal(selector.saveBtnEl.hasAttribute('disabled'), true, 'Save must be disabled while saving');
  assert.equal(selector.statusEl.textContent, 'Saving…');
  assert.equal(selector.inputEl.value, 'm-new', 'Input keeps the typed text while saving');

  // error state re-enables save and flags the error
  selector.update({ status: 'error', statusMessage: 'Invalid model', model: 'm-active' });
  assert.ok(selector.el.classList.contains('is-error'));
  assert.equal(selector.saveBtnEl.hasAttribute('disabled'), false);
  assert.equal(selector.statusEl.textContent, 'Invalid model');
  assert.equal(selector.inputEl.value, 'm-active', 'After an error the input reverts to the active model');

  // save click while saving must not dispatch
  selector.update({ status: 'saving', statusMessage: 'Saving…' });
  savedValue = null;
  selector.saveBtnEl.dispatchEvent(new Event('click'));
  assert.equal(savedValue, null, 'Save must not dispatch while a save is in flight');

  console.log('✓ 15. Agent model selector renders input+datalist+save and reflects status feedback');
}

// 16. Organism: Agent Chat Panel header hosts the model selector (reachable from every screen)
{
  let savedModel = null;
  const panel = createAgentChatPanel({
    isOpen: true,
    activeContext: null,
    messages: [],
    pending: false,
    draft: '',
    attachment: null,
    model: 'gpt-4o-mini',
    modelSuggestions: ['gpt-4o-mini', 'gpt-4o'],
    modelStatus: 'idle',
    modelStatusMessage: '',
    onClose: () => {},
    onSend: () => {},
    onChangeDraft: () => {},
    onAttachClick: () => {},
    onRemoveAttachment: () => {},
    onSaveModel: (value) => { savedModel = value; },
  });

  const headerEl = panel.dialogEl.querySelector('.agent-chat-header');
  const selectorEl = headerEl.querySelector('.agent-model-selector');
  assert.ok(selectorEl !== null, 'Model selector must live inside the panel header');
  const inputEl = selectorEl.querySelector('.agent-model-selector-input');
  assert.equal(inputEl.value, 'gpt-4o-mini');
  assert.equal(selectorEl.querySelectorAll('option').length, 2);

  // Panel update propagates model state to the selector
  panel.update({ model: 'gpt-4o', modelStatus: 'saved', modelStatusMessage: 'Saved', modelSuggestions: ['gpt-4o'] });
  assert.equal(inputEl.value, 'gpt-4o', 'Panel update must refresh the visible model');
  assert.ok(selectorEl.classList.contains('is-saved'));
  assert.equal(selectorEl.querySelector('.agent-model-selector-status').textContent, 'Saved');
  assert.equal(selectorEl.querySelectorAll('option').length, 1);

  // Save button in the header dispatches onSaveModel with the typed value
  inputEl.value = 'gpt-4o-mini';
  selectorEl.querySelector('.agent-model-selector-save').dispatchEvent(new Event('click'));
  assert.equal(savedModel, 'gpt-4o-mini');

  // Unrelated panel updates must not clobber the selector state
  panel.update({ pending: true });
  assert.equal(inputEl.value, 'gpt-4o-mini');
  assert.ok(selectorEl.classList.contains('is-saved'), 'Status must survive unrelated updates');

  panel.destroy();
  console.log('✓ 16. Agent chat panel header hosts the model selector and propagates updates');
}

console.log('All Agent Chat UI Components and Behaviors tests passed!');
