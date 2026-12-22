// The list of shared music on Activity > History while it has nothing to show: loading, failed,
// tried again and empty. Nothing below it moves, and Retry keeps the keyboard.

import type { Route } from '@playwright/test';
import { expect, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';

const timedOut = { status: 500, json: { message: 'The music server did not answer in time', code: 500 } };
const nothing = { json: { entries: [], next_cursor: null } };

test.use({ viewport: { width: 390, height: 844 } });

test('the shared music list says what happened in one place and tries again', async ({ context, page }) => {
  const asked: Route[] = [];
  await page.route('**/api/shares/history*', (route) => {
    asked.push(route);
  });
  const reply = async (response: Parameters<Route['fulfill']>[0]) => {
    await expect.poll(() => asked.length).toBeGreaterThan(0);
    for (const route of asked.splice(0)) await route.fulfill(response);
  };

  await freshSession(context, page, 'shares');
  await page.goto('/activity?tab=history');
  const heading = page.getByRole('heading', { name: 'Shared Music' });
  const next = page.getByRole('heading', { name: 'Deletion History' });
  const distance = async () => (await next.boundingBox())!.y - (await heading.boundingBox())!.y;
  const retry = page.getByRole('main').getByRole('button', { name: 'Retry', exact: true });
  const said = (text: string) => page.getByRole('main').locator('[aria-live="polite"]').getByText(text);

  await expect(said('Loading share history...')).toBeVisible();
  const loading = await distance();

  await reply(timedOut);
  await expect(said('Could not load shared music history')).toBeVisible();
  expect(await distance()).toBe(loading);
  // Retry is the one button for it.
  await expect(page.getByRole('main').getByRole('button', { name: 'Refresh' })).toBeHidden();

  const tryAgain = async () => {
    await retry.press('Enter');
    await expect(retry).toHaveAttribute('aria-busy', 'true');
    await expect(retry).toBeFocused();
    await expect(said('Could not load shared music history')).toBeVisible();
    expect(await distance()).toBe(loading);
    await retry.press('Enter');
    await expect.poll(() => asked.length).toBe(1);
  };

  await tryAgain();
  await reply(timedOut);
  await expect(retry).not.toHaveAttribute('aria-busy', 'true');
  await expect(retry).toBeFocused();

  await tryAgain();
  await reply(nothing);
  await expect(retry).toBeHidden();
  await expect(page.locator(':focus')).toContainText('No shared tracks yet');
  expect(await distance()).toBe(loading);
});
