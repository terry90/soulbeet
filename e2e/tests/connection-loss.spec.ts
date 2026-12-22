// What the lists of transfers say and still allow while the connection they come over is gone.

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import {
  createFolder,
  disableBackgroundDownloads,
  downloadsPanel,
  freshSession,
  loginViaApi,
  loginViaUi,
  openDownloadsPanel,
  registerUser,
  uniqueUser,
} from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';
import { answerUpdates, type Updates } from '../helpers/updates.js';

const row = (item: string, state: unknown, over: Record<string, unknown> = {}) => ({
  id: item, source: 'peer', item, size: 100, transferred: 41, state, percent: 41, speed: 0, error: null,
  backend: 'slskd', batch_id: null, batch_label: null, index: null, ...over,
});
const antenna = (percent: number) =>
  row('Quiet Antenna.flac', 'InProgress', { percent, transferred: percent, speed: 2_400_000 });
const undecided = row('Glasshouse.flac', 'ImportSkipped', {
  retryable: true, skip: { no_match: { candidates: 3 } }, percent: 100, local_path: '/downloads/kept.flac',
});
const failed = row('Undertow.flac', { Failed: 'timed out' });
const queued = row('Salt Lamp.flac', 'Queued', { percent: 0 });
const added = row('Paper Lanterns.flac', 'Imported', { index: 'listed', percent: 100 });
const mixed = [undecided, failed, antenna(41), queued, added];

const main = (page: Page) => page.getByRole('main');
const status = (within: Locator) => within.getByTestId('transfers-status');
const retry = (within: Locator) => status(within).getByRole('button', { name: /Retry now/ });
const rows = (within: Locator) => within.getByTestId('transfer-row');

/** Opens Activity on a list, over a connection the test can end. */
async function open(
  context: BrowserContext,
  page: Page,
  list: ReturnType<typeof row>[] | null,
  options = { greets: false },
): Promise<Updates> {
  const updates = await answerUpdates(page, options);
  updates.list(list);
  await freshSession(context, page, 'connection');
  const before = updates.made();
  await page.goto('/activity?tab=transfers');
  await expect.poll(updates.made).toBeGreaterThan(before);
  return updates;
}

/** Ends the connection. The ones after it bring no list until the test says so. */
async function lose(updates: Updates): Promise<void> {
  updates.list(null);
  await updates.drop();
}

/** Everything the page asks the server to do with downloads from now on. */
function noteChanges(page: Page): string[] {
  const asked: string[] = [];
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === 'POST' && /^\/api\/(downloads|acquire|auto|search|playlists)/.test(path)) {
      asked.push(path);
    }
  });
  return asked;
}

/** Where the title, the tabs, the sections and all parts of the rows are, without the status. */
const places = (within: Locator) => within.evaluate((root) =>
  Array.from(root.querySelectorAll('h1, h2, h3, [role=tab], [data-testid=transfer-row], [data-testid=transfer-row] *, button'))
    .filter((part) => !part.closest('[data-testid=transfers-status], svg') && part.getClientRects().length > 0)
    .map((part) => {
      const { x, y, width, height } = part.getBoundingClientRect();
      // The words of a share are other ones, and as wide as they are.
      const isShare = /%$/.test(part.textContent ?? '');
      return [part.tagName, x, y, isShare ? '' : width, height].join(' ');
    }));

test('an old share is named as one, a greeting changes nothing, and the next list brings one row back', async ({
  context,
  page,
}) => {
  const updates = await open(context, page, [antenna(41)], { greets: true });
  await openDownloadsPanel(page);
  const lists = [main(page), downloadsPanel(page)];
  for (const list of lists) {
    await expect(rows(list).getByText('Downloading 41%')).toBeVisible();
    await expect(retry(list)).toBeHidden();
  }

  await lose(updates);
  for (const list of lists) {
    await expect(rows(list).getByText('Last update · 41%')).toBeVisible();
    await expect(status(list).getByText('Reconnecting…').last()).toBeVisible();
    await expect(list.getByText(/MB\/s|KB\/s/)).toHaveCount(0);
  }

  // The server greets, and says something about one file or none. That is not a list.
  await expect.poll(updates.open).toBe(1);
  updates.progress([]);
  await page.waitForTimeout(1_500);
  for (const list of lists) {
    await expect(rows(list).getByText('Last update · 41%')).toBeVisible();
    await expect(retry(list)).toBeVisible();
  }

  updates.list([antenna(77)]);
  for (const list of lists) {
    await expect(rows(list)).toHaveCount(1);
    await expect(rows(list).getByText('Downloading 77%')).toBeVisible();
    await expect(retry(list)).toBeHidden();
  }
});

test('rows the server does not list any more are gone, and history stays', async ({ context, page }) => {
  const kept = row('Cold Harbor.flac', 'ImportSkipped', {
    retryable: true, skip: { no_match: { candidates: 2 } }, percent: 100, job_id: 'discarded',
  });
  const updates = await open(context, page, [...mixed, kept]);
  await expect(rows(main(page))).toHaveCount(6);
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  await expect(rows(main(page))).toHaveCount(6);

  // Another window discarded one of the kept downloads in between.
  updates.list([undecided, failed]);
  await expect(retry(main(page))).toBeHidden();
  await expect(main(page).getByText('Cold Harbor')).toHaveCount(0);
  await expect(main(page).getByText('Quiet Antenna')).toHaveCount(0);
  await expect(main(page).getByText('Salt Lamp')).toHaveCount(0);
  await expect(main(page).getByText('Glasshouse')).toBeVisible();
  await expect(main(page).getByText('Paper Lanterns')).toBeVisible();
});

for (const locale of ['en', 'de', 'ru']) {
  test.describe(`in ${locale}`, () => {
    test.use({ locale });

    test('nothing moves when the connection goes and when it is back', async ({ context, page }) => {
      const updates = await open(context, page, mixed);
      const button = main(page).getByTestId('transfers-status').locator('button');
      for (const width of [320, 360, 390, 430, 640, 768, 892, 1024, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await expect(rows(main(page))).toHaveCount(5);
        await page.waitForTimeout(300);
        const before = await places(main(page));
        expect(before.length).toBeGreaterThan(20);

        await lose(updates);
        await expect(button).toBeVisible();
        await page.waitForTimeout(300);
        expect(await places(main(page)), `gone at ${width}`).toEqual(before);

        const seen = await main(page).evaluate((root) => {
          const box = root.querySelector('[data-testid=transfers-status]')!;
          const title = document.createRange();
          title.selectNodeContents(root.querySelector('h1')!);
          const button = box.querySelector('button')!;
          const shown = button.parentElement!;
          const around = getComputedStyle(button, '::before');
          const { top, bottom, right } = button.getBoundingClientRect();
          const rows = root.querySelector('[data-testid=transfer-row]')!.closest('.rounded-\\[12px\\]')!;
          return {
            gap: shown.getBoundingClientRect().left - title.getBoundingClientRect().right,
            height: bottom - top - parseFloat(around.top) - parseFloat(around.bottom),
            edge: rows.getBoundingClientRect().right - right,
            wide: document.documentElement.scrollWidth - window.innerWidth,
          };
        });
        expect(seen.gap, `${width}`).toBeGreaterThanOrEqual(11.5);
        expect(seen.height, `${width}`).toBeGreaterThanOrEqual(44);
        expect(Math.abs(seen.edge), `${width}`).toBeLessThanOrEqual(0.5);
        expect(seen.wide, `${width}`).toBeLessThanOrEqual(0);

        updates.list(mixed);
        await expect(button).toBeHidden();
        await page.waitForTimeout(300);
        expect(await places(main(page)), `back at ${width}`).toEqual(before);
      }
    });

    test('nothing moves in the drawer either, and its Close stays', async ({ context, page }) => {
      const updates = await open(context, page, mixed);
      const names = JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, 'nav.json'), 'utf8')) as Record<string, string>;
      await page.getByRole('button', { name: names['nav.active_transfers_drawer']! }).click();
      const drawer = downloadsPanel(page);
      const button = status(drawer).locator('button');
      for (const width of [320, 390, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await expect(rows(drawer)).toHaveCount(5);
        await page.waitForTimeout(400);
        const before = await places(drawer);
        await lose(updates);
        await expect(button).toBeVisible();
        await page.waitForTimeout(300);
        expect(await places(drawer), `gone at ${width}`).toEqual(before);
        updates.list(mixed);
        await expect(button).toBeHidden();
        await page.waitForTimeout(300);
        expect(await places(drawer), `back at ${width}`).toEqual(before);
      }
    });
  });
}

test('what changes something waits, says why, and is not done later by itself', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  const asked = noteChanges(page);

  const held = [
    main(page).getByRole('button', { name: /^Choose match/ }),
    main(page).getByRole('button', { name: /^(Remove from list|Try again)/ }),
    main(page).getByRole('button', { name: /^Cancel download/ }).first(),
    main(page).getByRole('button', { name: 'Clear history' }),
  ];
  for (const button of held) {
    await expect(button).toHaveAttribute('aria-disabled', 'true');
    await expect(button).toHaveAttribute('title', 'Reconnecting…');
    // Playwright itself would wait until the button is enabled again.
    await button.click({ force: true });
    await button.press('Enter');
  }
  await main(page).getByRole('button', { name: /^Actions for Glasshouse/ }).click();
  const menu = page.getByRole('menuitem');
  const count = await menu.count();
  expect(count).toBeGreaterThan(2);
  for (let i = 0; i < count; i++) {
    const isDetails = (await menu.nth(i).textContent())?.startsWith('Details');
    await expect(menu.nth(i)).toHaveAttribute('aria-disabled', isDetails ? 'false' : 'true');
  }
  // What only shows something works.
  await menu.filter({ hasText: 'Details' }).click();
  await expect(page.getByRole('dialog').getByText('Glasshouse').first()).toBeVisible();
  await page.keyboard.press('Escape');

  updates.list(mixed);
  await expect(retry(main(page))).toBeHidden();
  await page.waitForTimeout(500);
  expect(asked).toEqual([]);
  for (const button of held) {
    await expect(button).not.toHaveAttribute('aria-disabled', 'true');
  }
});

test('presses, the network and a page that comes back make one connection between them', async ({ context, page }) => {
  await page.addInitScript(() => {
    let isHidden = false;
    Object.defineProperty(document, 'hidden', { get: () => isHidden });
    Object.assign(window, {
      hide: (hidden: boolean) => {
        isHidden = hidden;
        document.dispatchEvent(new Event('visibilitychange'));
      },
    });
  });
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  const asked = noteChanges(page);
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  await expect.poll(updates.open).toBe(1);

  // Twice, so that the pause before the next attempt is a long one.
  await updates.drop();
  await expect.poll(updates.open).toBe(1);
  await updates.drop();
  const before = updates.made();
  await page.evaluate(() => {
    const button = document.querySelector<HTMLElement>('main [data-testid=transfers-status] button')!;
    const { hide } = window as unknown as { hide: (hidden: boolean) => void };
    for (let i = 0; i < 5; i++) {
      button.click();
      hide(true);
      hide(false);
      window.dispatchEvent(new Event('online'));
    }
  });
  await expect.poll(updates.made).toBeGreaterThan(before);
  await page.waitForTimeout(1_500);
  expect(updates.open()).toBe(1);

  // The press is seen while its attempt runs, and one more of it does nothing.
  await expect(retry(main(page))).toBeVisible();
  updates.list(mixed);
  await expect(retry(main(page))).toBeHidden();
  const made = updates.made();
  await page.waitForTimeout(3_000);
  expect(updates.made()).toBe(made);
  expect(updates.open()).toBe(1);
  expect(asked).toEqual([]);
});

test('a short break is not worth a word', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  await page.evaluate(() => {
    const said: string[] = [];
    Object.assign(window, { said });
    const heard = () => said.push(document.querySelector('main [data-testid=transfers-status] [role=status]')!.textContent ?? '');
    new MutationObserver(heard).observe(document.querySelector('main')!, { subtree: true, childList: true, characterData: true });
  });
  const made = updates.made();
  await updates.drop();
  await page.evaluate(() => window.dispatchEvent(new Event('online')));
  await expect.poll(updates.made).toBe(made + 1);
  await page.waitForTimeout(1_500);
  expect(await page.evaluate(() => (window as unknown as { said: string[] }).said.filter(Boolean))).toEqual([]);
});

test('a list that is late is waited for, and an empty one is an answer', async ({ context, page }) => {
  const updates = await open(context, page, null);
  const list = main(page);
  await expect(list.getByText('Checking transfers…')).toBeVisible();
  await expect(list.getByRole('button', { name: 'Retry now' })).toHaveCount(0);
  updates.progress([]);
  await expect(list.getByText('Waiting for the latest transfer list.')).toBeVisible({ timeout: 8_000 });
  await expect(list.getByRole('button', { name: 'Retry now' })).toBeVisible();
  await expect(list.getByText('No active transfers')).toHaveCount(0);
  updates.progress([]);
  await page.waitForTimeout(500);
  await expect(list.getByText('No active transfers')).toHaveCount(0);

  updates.list([]);
  await expect(list.getByText('No active transfers')).toBeVisible();
});

test('a quiet connection is a good one as long as the server answers', async ({ context, page }) => {
  await page.clock.install();
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  const made = updates.made();
  for (let i = 0; i < 3; i++) {
    const answered = page.waitForResponse('**/api/auth/me');
    await page.clock.runFor(31_000);
    await answered;
    await page.waitForTimeout(200);
  }
  await expect(retry(main(page))).toBeHidden();
  expect(updates.made()).toBe(made);

  // The way to the server is gone, and nothing told the browser.
  await page.route('**/api/auth/me', (route) => route.abort());
  updates.list(null);
  await page.clock.runFor(31_000);
  await expect(retry(main(page))).toBeVisible();
  await expect(main(page).getByText('Last update · 41%')).toBeVisible();
  await page.clock.runFor(3_000);
  await expect.poll(updates.made).toBeGreaterThan(made);
});

test('a computer that slept asks for the list again', async ({ context, page }) => {
  await page.clock.install();
  const updates = await open(context, page, [antenna(41)]);
  await expect(main(page).getByText('Downloading 41%')).toBeVisible();
  const made = updates.made();
  updates.list(null);
  // Hours pass for the clock, and none of them for the page.
  await page.clock.fastForward('08:00:00');
  await expect.poll(updates.made).toBeGreaterThan(made);
  updates.list([antenna(77)]);
  await expect(main(page).getByText('Downloading 77%')).toBeVisible();
  await expect(rows(main(page))).toHaveCount(1);
  expect(updates.open()).toBe(1);
});

test('Home does not wait for a list that does not come', async ({ context, page }) => {
  const updates = await answerUpdates(page);
  await freshSession(context, page, 'connection');
  await expect(page.getByRole('heading', { name: 'Welcome to Soulbeet Studio' })).toBeVisible({ timeout: 20_000 });
  expect(updates.open()).toBe(1);
});

test('a screen reader hears of the break and of the return once, and keeps its place', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  const said = status(main(page)).getByRole('status');
  await expect(said).toHaveText('');
  await lose(updates);
  await expect(said).toHaveText('Reconnecting…');
  await expect(said).toHaveAttribute('aria-live', 'polite');
  await retry(main(page)).focus();
  updates.list(mixed);
  await expect(said).toHaveText('Connected');
  await expect(page.getByRole('heading', { name: 'Activity', exact: true })).toBeFocused();
});

test('whoever signs out asks for nothing, and the next account sees nothing of the list', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();

  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  await expect.poll(updates.open).toBe(0);
  const made = updates.made();
  await page.waitForTimeout(3_000);
  expect(updates.made()).toBe(made);
  await expect(page.getByText('Reconnecting…')).toHaveCount(0);

  const next = uniqueUser('next');
  await registerUser(context.request, next);
  await loginViaUi(page, next);
  await disableBackgroundDownloads(context);
  await createFolder(context, 'next');
  await page.getByRole('link', { name: /^Activity/ }).click();
  await expect(main(page).getByText('Checking transfers…').or(main(page).getByText('Waiting for the latest transfer list.'))).toBeVisible();
  await expect(rows(main(page))).toHaveCount(0);
  expect(updates.open()).toBe(1);
});

test('a session that ended is not called a lost connection', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  await context.clearCookies();
  // The server refuses the next connection: it closes without a word.
  updates.list(null);
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => socket.close());
  await updates.drop();
  await expect(page).toHaveURL(/\/login$/, { timeout: 15_000 });
  await expect(page.getByText('Reconnecting…')).toHaveCount(0);
});

test('without a network the list is old at once, and new when it is back', async ({ context, page }) => {
  const user = uniqueUser('network');
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  await disableBackgroundDownloads(context);
  await page.goto('/activity?tab=transfers');
  await expect(main(page).getByText('No active transfers')).toBeVisible();
  await context.setOffline(true);
  // A computer that had no network before tells nobody that it is gone.
  await page.evaluate(() => window.dispatchEvent(new Event('offline')));
  await expect(retry(main(page))).toBeVisible();
  await retry(main(page)).click();
  await expect(retry(main(page))).toHaveAttribute('aria-disabled', 'true');
  await expect(main(page).getByText('No active transfers')).toBeVisible();
  await context.setOffline(false);
  await expect(retry(main(page))).toBeHidden();
});
