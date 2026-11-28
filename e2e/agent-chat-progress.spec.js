import { test, expect } from '@playwright/test';

// S6/S7: async turns with progress. The browser sends turns to
// POST /api/agent/chat/turns (202 + turn_id), polls GET .../turns/{id} from the
// controller singleton, and renders the stage progress card while it runs.
// A 404/405 on the async endpoint falls back to the sync POST /api/agent/chat.

const TURN_ID = 'turn-e2e-progress';

const STAGES = [
  { stage: 'gpu_search', label: 'Buscando GPU', at_ms: 0 },
  { stage: 'uploading', label: 'Subiendo el audio', at_ms: 800 },
  { stage: 'separating', label: 'Separando las voces', at_ms: 2500 },
];

function turnResponse(status, overrides = {}) {
  return {
    turn_id: TURN_ID,
    status,
    elapsed_ms: 3200,
    stage: status === 'running' ? 'separating' : null,
    stage_label: status === 'running' ? 'Separando las voces' : null,
    stages: STAGES,
    response: null,
    error: null,
    ...overrides,
  };
}

test('S6/S7: el turno asíncrono muestra progreso por etapas y termina con la respuesta', async ({ page }) => {
  const postTurns = [];
  const getTurns = [];

  await page.route('**/api/agent/chat/turns', async (route) => {
    postTurns.push(route);
  });
  await page.route(`**/api/agent/chat/turns/${TURN_ID}`, async (route) => {
    getTurns.push(route);
    if (getTurns.length <= 2) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(turnResponse('running')),
      });
    } else {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(
          turnResponse('done', {
            elapsed_ms: 65000,
            response: {
              message: 'Pista separada y guardada en Peña del Viernes',
              actions_taken: [
                { tool: 'add_track_from_staged', status: 'success', presentation_id: 'pres-elegido' },
              ],
              active_presentation_id: 'pres-elegido',
              active_presentation_title: 'Peña del Viernes',
              conversation_id: 'conv-e2e-progress',
              notice: null,
            },
          })
        ),
      });
    }
  });
  await page.route('**/api/agent/chat', async (route) => {
    await route.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"not found"}' });
  });

  await page.goto('/panel');
  await page.keyboard.press('Control+k');
  await expect(page.locator('.agent-chat-panel')).toBeVisible();

  await page.locator('.agent-composer-textarea').fill('Separa los coros y guárdalos en Peña del Viernes');
  await page.locator('.agent-composer-textarea').press('Enter');

  // 202 on the async endpoint, never the sync one
  await expect.poll(() => postTurns.length).toBe(1);
  const accepted = await postTurns[0].fetch();
  expect(accepted.status()).toBe(202);
  expect((await accepted.json()).turn_id).toBe(TURN_ID);
  await postTurns[0].fulfill({
    status: 202,
    contentType: 'application/json',
    body: JSON.stringify({ turn_id: TURN_ID, status: 'running' }),
  });

  // Progress card appears with the stages in order and the current one marked
  await expect(page.locator('.agent-chat-progress')).toBeVisible();
  await expect(page.locator('.agent-chat-progress-stage')).toHaveCount(3);
  await expect(page.locator('.agent-chat-progress-stage[data-stage="gpu_search"]')).toHaveClass(/is-done/);
  await expect(page.locator('.agent-chat-progress-stage[data-stage="uploading"]')).toHaveClass(/is-done/);
  await expect(page.locator('.agent-chat-progress-stage[data-stage="separating"]')).toHaveClass(/is-current/);
  await expect(page.locator('.agent-chat-progress-label')).toContainText('Separando las voces');
  await expect(page.locator('.agent-chat-progress-elapsed')).toHaveText(/^\d{2}:\d{2}$/);
  await expect(page.locator('.agent-chat-progress-status')).toHaveAttribute('aria-live', 'polite');

  // Polling continues from the controller singleton
  await expect.poll(() => getTurns.length).toBeGreaterThanOrEqual(3);

  // The response is handled exactly like the sync one: assistant message + refresh
  await expect(page.locator('.agent-message-text').last()).toContainText('Pista separada y guardada');
  await expect(page.locator('.agent-chat-context-badge')).toContainText('Peña del Viernes');
  await expect(page.locator('.agent-chat-progress')).toHaveCount(0);
  await expect(page.locator('.agent-typing-indicator')).toHaveCount(0);
});

test('S6/S7: con el panel cerrado el bubble muestra que hay trabajo en curso', async ({ page }) => {
  let polls = 0;
  await page.route('**/api/agent/chat/turns', async (route) => {
    await route.fulfill({
      status: 202,
      contentType: 'application/json',
      body: JSON.stringify({ turn_id: TURN_ID, status: 'running' }),
    });
  });
  await page.route(`**/api/agent/chat/turns/${TURN_ID}`, async (route) => {
    polls += 1;
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify(turnResponse('running')),
    });
  });

  await page.goto('/panel');
  await page.keyboard.press('Control+k');
  await page.locator('.agent-composer-textarea').fill('Separa la pista');
  await page.locator('.agent-composer-textarea').press('Enter');
  await expect(page.locator('.agent-chat-progress')).toBeVisible();

  // Close the panel while the turn runs: polling must continue and the bubble shows busy
  await page.keyboard.press('Escape');
  await expect(page.locator('.agent-chat-panel')).not.toHaveClass(/is-open/);
  await expect(page.locator('.agent-chat-floating-trigger')).toHaveClass(/is-busy/);
  await expect(page.locator('.agent-chat-floating-trigger')).toHaveAttribute('aria-busy', 'true');
  await expect(page.locator('.agent-chat-floating-busy')).toBeVisible();
  await expect.poll(() => polls).toBeGreaterThanOrEqual(2);
});

test('S6: 404 en el endpoint asíncrono cae al POST síncrono /api/agent/chat', async ({ page }) => {
  const syncRequests = [];
  await page.route('**/api/agent/chat/turns', async (route) => {
    await route.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"not found"}' });
  });
  await page.route('**/api/agent/chat', async (route) => {
    syncRequests.push(route);
  });

  await page.goto('/panel');
  await page.keyboard.press('Control+k');
  await page.locator('.agent-composer-textarea').fill('Hola Ressy');
  await page.locator('.agent-composer-textarea').press('Enter');

  await expect.poll(() => syncRequests.length).toBe(1);
  await syncRequests[0].fulfill({
    status: 200,
    contentType: 'application/json',
    body: JSON.stringify({
      message: 'Hola! En qué te ayudo',
      actions_taken: [],
      active_presentation_id: null,
      conversation_id: 'conv-e2e-fallback',
      notice: null,
    }),
  });

  await expect(page.locator('.agent-message-text').last()).toContainText('Hola! En qué te ayudo');
  await expect(page.locator('.agent-chat-progress')).toHaveCount(0);
});
