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
  performSearch,
  registerUser,
  uniqueUser,
} from '../helpers/app.js';
import { glassAtlas } from '../fixtures/dataset.js';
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

/** What `letsPageGoAway` gives a page. */
type Away = { hide: (hidden: boolean) => void; sleepFor: (ms: number) => void };

/** Lets a test hide the page, or put its computer to sleep: the clock goes on, and nothing else does. */
const letsPageGoAway = (page: Page) => page.addInitScript(() => {
  let isHidden = false;
  let slept = 0;
  const now = Date.now.bind(Date);
  Date.now = () => now() + slept;
  Object.defineProperty(document, 'hidden', { get: () => isHidden });
  Object.assign(window, {
    hide: (hidden: boolean) => {
      isHidden = hidden;
      document.dispatchEvent(new Event('visibilitychange'));
    },
    sleepFor: (ms: number) => { slept += ms; },
  });
});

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
    const works = isDetails ? expect(menu.nth(i)).not : expect(menu.nth(i));
    await works.toHaveAttribute('aria-disabled', 'true');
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
  await letsPageGoAway(page);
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
    const { hide } = window as unknown as Away;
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
  await expect(retry(main(page))).toHaveAttribute('aria-disabled', 'true');
  const during = updates.made();
  await retry(main(page)).click({ force: true });
  await page.waitForTimeout(500);
  expect(updates.made()).toBe(during);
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
  // It waits until the list is given up, and then leaves out only what the list would have said.
  const guide = main(page).getByRole('region', { name: 'Your first songs' });
  await expect(guide.getByRole('heading', { name: 'Your first songs', level: 1 })).toBeVisible({ timeout: 20_000 });
  await expect(guide.getByRole('listitem').first()).toBeVisible();
  await expect(main(page).locator('[aria-busy="true"]')).toHaveCount(0);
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

test('a press while an attempt runs that fails is followed by another one at once', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  await lose(updates);
  // Four failures in a row, so that the pause before the next attempt is a long one.
  for (let i = 0; i < 4; i++) {
    await expect.poll(updates.open, { timeout: 30_000 }).toBe(1);
    await page.waitForTimeout(100);
    await updates.drop();
    await page.evaluate(() => window.dispatchEvent(new Event('online')));
  }
  await expect.poll(updates.open).toBe(1);
  await retry(main(page)).click();
  const made = updates.made();
  await updates.drop();
  await expect.poll(updates.made, { timeout: 900 }).toBe(made + 1);
});

test('a computer that slept knows it as soon as it is awake', async ({ context, page }) => {
  await letsPageGoAway(page);
  const updates = await open(context, page, [antenna(41)]);
  await expect(main(page).getByText('Downloading 41%')).toBeVisible();
  const made = updates.made();
  await page.evaluate(() => (window as unknown as Away).sleepFor(3_600_000));
  await expect.poll(updates.made, { timeout: 4_000 }).toBeGreaterThan(made);
});

test('a connection over which nobody greets is given up after ten seconds', async ({ context, page }) => {
  const updates = await open(context, page, null);
  const made = updates.made();
  await page.waitForTimeout(8_000);
  expect(updates.made()).toBe(made);
  await expect.poll(updates.made, { timeout: 6_000 }).toBeGreaterThan(made);
});

/** Whether a press on the middle of `button` would reach it now. */
const isInReach = (button: Locator) => button.evaluate((el) => {
  const { x, y, width, height } = el.getBoundingClientRect();
  return el.contains(document.elementFromPoint(x + width / 2, y + height / 2));
});

test('a press meant for the message does not reach the list that takes its place', async ({ context, page }) => {
  const updates = await open(context, page, null);
  const first = main(page).getByRole('button', { name: 'Retry now' });
  await expect(first).toBeVisible({ timeout: 8_000 });
  await first.click();
  const asked = noteChanges(page);
  // What is in reach is looked at when the rows come, before anybody could press.
  await page.evaluate(() => {
    const inReach: boolean[] = [];
    Object.assign(window, { inReach });
    const look = () => {
      const button = document.querySelector('main [data-testid=transfer-row] button');
      if (!button || !button.getClientRects().length) return;
      const { x, y, width, height } = button.getBoundingClientRect();
      inReach.push(button.contains(document.elementFromPoint(x + width / 2, y + height / 2)));
    };
    new MutationObserver(look).observe(document.querySelector('main')!, { subtree: true, childList: true, attributes: true });
  });
  updates.list([failed]);
  const again = rows(main(page)).getByRole('button', { name: /^(Remove from list|Try again)/ }).first();
  await expect(again).toBeVisible();
  const seen = await page.evaluate(() => (window as unknown as { inReach: boolean[] }).inReach[0]);
  expect(seen).toBe(false);
  await expect(again).toHaveCSS('opacity', '1');
  // The keyboard was on its way to nothing else.
  await expect(again).toBeEnabled();
  await page.waitForTimeout(600);
  expect(await isInReach(again)).toBe(true);
  expect(asked).toEqual([]);
});

test('the first list takes the keyboard to its title when Retry now goes', async ({ context, page }) => {
  const updates = await open(context, page, null);
  const first = (within: Locator) => within.getByRole('button', { name: 'Retry now' }).last();
  await expect(first(main(page))).toBeVisible({ timeout: 8_000 });
  await first(main(page)).focus();
  updates.list(mixed);
  await expect(rows(main(page))).toHaveCount(5);
  await expect(page.getByRole('heading', { name: 'Activity', exact: true })).toBeFocused();

  updates.list(null);
  await page.reload();
  await openDownloadsPanel(page);
  const drawer = downloadsPanel(page);
  await expect(first(drawer)).toBeVisible({ timeout: 8_000 });
  await first(drawer).focus();
  updates.list([]);
  await expect(drawer.getByText('No active transfers')).toBeVisible();
  await expect(drawer.getByRole('heading', { name: 'Transfers', exact: true })).toBeFocused();
});

test('the drawer over the page is the only one that says something', async ({ context, page }) => {
  await open(context, page, null);
  const message = (within: Locator) => within.getByText('Waiting for the latest transfer list.').locator('xpath=ancestor::*[@aria-live][1]');
  await expect(message(main(page))).toHaveAttribute('aria-live', 'polite', { timeout: 8_000 });
  await openDownloadsPanel(page);
  await expect(message(downloadsPanel(page))).toHaveAttribute('aria-live', 'polite');
  await expect(message(main(page))).toHaveAttribute('aria-live', 'off');
});

const song = glassAtlas.tracks[0]!.title;

/** Asks for a song under Search. What the server says to it is made up. */
async function askForSong(page: Page, answer: { status: number; json: unknown }): Promise<void> {
  await page.route('**/api/acquire-and-play', (route) => route.fulfill(answer));
  await performSearch(page, song, 'TRACK');
  await page.getByRole('button', { name: `Download and play ${song}` }).first().click();
}

const started = {
  status: 200,
  json: { request_id: 'request-1', status: { kind: 'started', batch_id: 'batch-1', job_id: 'job-1', backend_ids: [] } },
};

const toActivity = (page: Page) => page.getByRole('link', { name: /^Activity/ }).first().click();

test('a request that failed here can be tried again where no connection for updates comes about', async ({
  context,
  page,
}) => {
  // As behind a proxy that lets no WebSocket through.
  let refused = 0;
  await page.routeWebSocket(/\/api\/downloads\/updates/, async (socket) => {
    refused += 1;
    await socket.close();
  });
  await freshSession(context, page, 'connection');
  await expect.poll(() => refused).toBeGreaterThan(0);
  await askForSong(page, { status: 500, json: { message: 'busy', code: 500, details: null } });
  await toActivity(page);
  const row = rows(main(page));
  await expect(row).toHaveCount(1);
  // The page says so as soon as there is something the connection would tell about.
  await expect(retry(main(page))).toBeVisible();
  await openDownloadsPanel(page);
  await expect(retry(downloadsPanel(page))).toBeVisible();
  await page.keyboard.press('Escape');

  const asked = noteChanges(page);
  const again = row.getByRole('button', { name: /^Try again/ });
  await expect(again).not.toHaveAttribute('aria-disabled', 'true');
  await again.click();
  await expect.poll(() => asked).toContain('/api/acquire-and-play');
  await expect(row.getByRole('button', { name: /^Try again/ })).toBeVisible();
  await row.getByRole('button', { name: /^Actions for/ }).click();
  const remove = page.getByRole('menuitem', { name: 'Remove from list' });
  await expect(remove).not.toHaveAttribute('aria-disabled', 'true');
  await remove.click();
  await expect(row).toHaveCount(0);
});

for (const [end, diagnostics, told] of [
  ['is in the library', { status: 200, json: { job_id: 'job-1', state: 'done', attempts: [
    { slot: 0, attempt: 1, source: 'peer', backend: 'slskd', item: `Static Harbor/01 ${song}.flac`, outcome: 'done' },
  ] } }, 'In library'],
  ['failed', { status: 200, json: { job_id: 'job-1', state: 'failed', failure: {
    code: 'peer_offline', stage: 'transfer', message: 'raw words', cause: null, retry: 'same_source_later',
    retry_after_seconds: null, user_action: null,
  } } }, 'Failed'],
  ['needs a source', { status: 200, json: { job_id: 'job-1', state: 'needs_source_choice' } }, 'Needs a source'],
  ['is not known', { status: 404, json: { message: 'gone', code: 404, details: null } }, 'Couldn’t confirm'],
] as const) {
  test(`a song whose end was missed ${end}, and is not played any more`, async ({ context, page }) => {
    const updates = await answerUpdates(page);
    updates.list([]);
    await freshSession(context, page, 'connection');
    await askForSong(page, started);
    await toActivity(page);
    const row = rows(main(page));
    await expect(row).toHaveCount(1);
    await expect(row.getByText('Downloading')).toBeVisible();

    let asked = 0;
    await page.route('**/api/downloads/diagnostics', async (route) => {
      asked += 1;
      await route.fulfill(diagnostics);
    });
    await lose(updates);
    await expect(retry(main(page))).toBeVisible();
    updates.list([]);
    await expect(main(page).getByTestId('transfer-row')).toHaveCount(1);
    await expect(main(page).getByText(told, { exact: end !== 'is not known' }).first()).toBeVisible();
    await expect(row.getByText('Downloading')).toHaveCount(0);
    expect(asked).toBe(1);
    await expect(page.getByText(`Playing ${song}`, { exact: true })).toHaveCount(0);
    await expect(main(page).getByText('raw words')).toHaveCount(0);

    if (end === 'is in the library') {
      await main(page).getByRole('button', { name: 'Clear history' }).click();
    } else {
      await row.getByRole('button', { name: /^Actions for/ }).click();
      await page.getByRole('menuitem', { name: 'Remove from list' }).click();
    }
    await expect(row).toHaveCount(0);
  });
}

test('a question whose line broke says nothing, and the next list asks it again', async ({ context, page }) => {
  const updates = await answerUpdates(page);
  updates.list([]);
  await freshSession(context, page, 'connection');
  await askForSong(page, started);
  await toActivity(page);
  const row = rows(main(page));
  await expect(row.getByText('Downloading')).toBeVisible();
  let isBroken = true;
  let asked = 0;
  await page.route('**/api/downloads/diagnostics', async (route) => {
    asked += 1;
    await (isBroken ? route.abort('internetdisconnected') : route.fulfill({ json: { job_id: 'job-1', state: 'done' } }));
  });

  const broke = page.waitForEvent('requestfailed', (request) => request.url().endsWith('/api/downloads/diagnostics'));
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  updates.list([]);
  await broke;
  await page.waitForTimeout(300);
  await expect(row.getByText('Downloading')).toBeVisible();
  await expect(main(page).getByText('Couldn’t confirm')).toHaveCount(0);

  isBroken = false;
  await updates.drop();
  await expect(row.getByText('In library')).toBeVisible();
  expect(asked, 'once for each list').toBe(2);
});

for (const hasOwnNews of [false, true]) {
  test(`a question without an answer is asked again over the same connection, ${
    hasOwnNews ? 'and the news of the song comes first' : 'and then says how it ended'
  }`, async ({ context, page }) => {
    await page.clock.install();
    const updates = await answerUpdates(page);
    updates.list([]);
    await freshSession(context, page, 'connection');
    await askForSong(page, started);
    await toActivity(page);
    const row = rows(main(page));
    await expect(row.getByText('Downloading')).toBeVisible();
    const answers = [{ status: 502, body: 'Bad Gateway' }, { json: { job_id: 'job-1', state: 'done' } }];
    let asked = 0;
    await page.route('**/api/downloads/diagnostics', (route) => route.fulfill(answers[asked++]!));
    const made = updates.made();

    const refused = page.waitForResponse('**/api/downloads/diagnostics');
    updates.list([]);
    await refused;
    await page.waitForTimeout(200);
    await page.clock.runFor(3_000);
    expect(asked, 'not at once').toBe(1);
    await page.clock.runFor(2_000);
    await expect.poll(() => asked).toBe(2);
    await page.waitForTimeout(200);
    await expect(row.getByText('Downloading')).toBeVisible();

    if (hasOwnNews) {
      updates.send({ AcquireAndPlay: {
        request_id: 'request-1', artist: glassAtlas.artist, title: song, recording_mbid: null,
        stage: { stage: 'ready', navidrome_song_id: 'song-1', codec: null, is_lossy: false, already_owned: false, backend_id: null },
      } });
      await expect(page.getByText(`Playing ${song}`, { exact: true }).first()).toBeVisible();
      await page.clock.runFor(3_000);
      await expect(row).toHaveCount(0);
      await expect(page.getByText(`Added ${song} to your library`, { exact: true })).toHaveCount(0);
    } else {
      await page.clock.runFor(3_000);
      await expect(row.getByText('In library')).toBeVisible();
      await expect(page.getByText(`Playing ${song}`, { exact: true })).toHaveCount(0);
    }
    expect(updates.made()).toBe(made);
  });
}

test('a song that went on under a second job ended as that one did', async ({ context, page }) => {
  const updates = await answerUpdates(page);
  updates.list([]);
  await freshSession(context, page, 'connection');
  await askForSong(page, started);
  await toActivity(page);
  const row = rows(main(page));
  await expect(row.getByText('Downloading')).toBeVisible();
  const asked: string[] = [];
  await page.route('**/api/downloads/diagnostics', async (route) => {
    const { job_id } = route.request().postDataJSON() as { job_id: string };
    asked.push(job_id);
    const isFirst = job_id === 'job-1';
    await route.fulfill({ json: isFirst ? { job_id, state: 'failed', continued_by: 'job-2' } : { job_id, state: 'done' } });
  });

  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  updates.list([]);
  await expect(row.getByText('In library')).toBeVisible();
  await expect(row).toHaveCount(1);
  await expect(main(page).getByRole('button', { name: /^Try again/ })).toHaveCount(0);
  expect(asked).toEqual(['job-1', 'job-2']);
});

test('a song that still downloads is waited for', async ({ context, page }) => {
  const updates = await answerUpdates(page);
  updates.list([]);
  await freshSession(context, page, 'connection');
  await askForSong(page, started);
  await toActivity(page);
  const answered = page.waitForRequest('**/api/downloads/diagnostics');
  await page.route('**/api/downloads/diagnostics', (route) =>
    route.fulfill({ json: { job_id: 'job-1', state: 'downloading' } }));
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  updates.list([]);
  await answered;
  await page.waitForTimeout(500);
  await expect(rows(main(page)).getByText('Downloading')).toBeVisible();
  updates.send({ AcquireAndPlay: {
    request_id: 'request-1', artist: glassAtlas.artist, title: song, recording_mbid: null,
    stage: { stage: 'failed', failure: {
      code: 'peer_offline', stage: 'transfer', message: 'late', cause: null, retry: 'same_source_later',
      retry_after_seconds: null, user_action: null,
    } },
  } });
  await expect(rows(main(page)).getByRole('button', { name: /^Try again/ })).toBeVisible();
});

test('a page that is older than the server asks to be loaded again, and for nothing else', async ({ context, page }) => {
  const updates = await open(context, page, mixed);
  await expect(rows(main(page))).toHaveCount(5);
  updates.list(null);
  await updates.drop();
  await expect.poll(updates.open).toBe(1);
  updates.send({ Hello: { build_id: 'a newer one', server_epoch: 'epoch-2', revisions: {} } });
  const banner = 'Soulbeet was updated. Reload this page.';
  await expect(page.getByText(banner).first()).toBeVisible();
  updates.send({ Snapshot: mixed });
  await page.waitForTimeout(1_500);
  await expect(retry(main(page))).toBeHidden();
  await expect(status(main(page)).getByRole('status')).toHaveText('');
  const held = main(page).getByRole('button', { name: /^Choose match/ });
  await expect(held).toHaveAttribute('aria-disabled', 'true');
  await expect(held).toHaveAttribute('title', banner);
  // Its connection brought all it can, and is not given up for the list.
  const made = updates.made();
  await page.waitForTimeout(17_000);
  expect(updates.made()).toBe(made);
});

test('a page that is older than the server says so in place of its first list', async ({ context, page }) => {
  const updates = await open(context, page, null);
  updates.send({ Hello: { build_id: 'a newer one', server_epoch: 'epoch-2', revisions: {} } });
  await page.waitForTimeout(6_000);
  await expect(main(page).getByText('Soulbeet was updated. Reload this page.')).toBeVisible();
  await expect(main(page).getByRole('button', { name: 'Retry now' })).toHaveCount(0);
  await expect(main(page).getByText('Reconnecting…').filter({ visible: true })).toHaveCount(0);
});

const importJob = (over: Record<string, unknown> = {}) => ({
  job_id: 'import-1', batch_id: 'batch-1', artist: glassAtlas.artist, title: song, state: 'needs_source_choice',
  candidates: [{ candidate_index: 0, source: 'peer-north', label: 'Static Harbor', quality: 'FLAC 16/44.1', is_lossy: false }],
  ...over,
});

test('the sources of a playlist import wait too, until its list is loaded again', async ({ context, page }) => {
  let jobs = [importJob()];
  let hold: Promise<void> | null = null;
  const loaded = { jobs: 0, batches: 0 };
  await page.route('**/api/playlists/import/jobs', async (route) => {
    loaded.jobs += 1;
    await hold;
    await route.fulfill({ json: jobs });
  });
  page.on('request', (request) => {
    loaded.batches += Number(new URL(request.url()).pathname === '/api/library-import/batches');
  });
  const updates = await open(context, page, [], { greets: true });
  await main(page).getByRole('tab', { name: /^Imports/ }).click();
  await main(page).getByRole('button', { name: /^Pick source/ }).click();
  const source = main(page).getByRole('button', { name: /^peer-north/ });
  const skip = main(page).getByRole('button', { name: 'Skip', exact: true });
  for (const button of [source, skip]) {
    await expect(button).toBeEnabled();
  }

  const asked = noteChanges(page);
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  for (const button of [source, skip]) {
    await expect(button).toHaveAttribute('aria-disabled', 'true');
    await expect(button).toHaveAttribute('title', 'Reconnecting…');
    await button.click({ force: true });
  }

  // What changed in between came over the connection that was gone.
  const before = { ...loaded };
  let answer = () => {};
  hold = new Promise((resolve) => { answer = resolve; });
  updates.list([]);
  await expect(retry(main(page))).toBeHidden();
  await expect.poll(() => loaded.jobs).toBe(before.jobs + 1);
  await expect.poll(() => loaded.batches).toBe(before.batches + 1);
  await expect(source).toHaveAttribute('aria-disabled', 'true');
  await expect(source).toHaveAttribute('title', 'Checking transfers…');
  jobs = [importJob({ state: 'failed', candidates: [] })];
  hold = null;
  answer();
  await expect(source).toHaveCount(0);
  await expect(main(page).getByRole('button', { name: /^Try again/ })).not.toHaveAttribute('aria-disabled', 'true');
  expect(asked).toEqual([]);
});

const folderImport = (over: Record<string, unknown> = {}) => ({
  id: 'import-1', user_id: 'listener', target_folder_id: 'folder', target_path: '/music', source_path: '/old music',
  mode: 'tag_in_place', status: 'running', total_units: 100, total_files: 100, completed_units: 57, imported_units: 57,
  needs_decision_units: 0, skipped_units: 0, failed_units: 0, already_indexed_files: 0, origin: 'ui', error: null,
  created_at: '2026-12-22T00:00:00Z', updated_at: '2026-12-22T00:00:00Z', finished_at: null, ...over,
});

for (const how of ['the computer slept', 'the page was out of sight'] as const) {
  test(`an import that ended while ${how} is not shown as running`, async ({ context, page }) => {
    await letsPageGoAway(page);
    let batch = folderImport();
    let loaded = 0;
    await page.route('**/api/library-import/batches', async (route) => {
      loaded += 1;
      await route.fulfill({ json: [batch] });
    });
    const updates = await open(context, page, [], { greets: true });
    await main(page).getByRole('tab', { name: /^Imports/ }).click();
    const pause = main(page).getByRole('button', { name: /^Pause/ });
    await expect(pause).toBeEnabled();
    expect(loaded, 'the first list says nothing new').toBe(1);

    const made = updates.made();
    batch = folderImport({
      status: 'completed', completed_units: 100, imported_units: 100, finished_at: '2026-12-22T00:30:00Z',
    });
    await page.evaluate((isHidden) => {
      const { hide, sleepFor } = window as unknown as Away;
      hide(isHidden);
      sleepFor(3_600_000);
      hide(false);
    }, how === 'the page was out of sight');
    await expect.poll(updates.made, { timeout: 4_000 }).toBe(made + 1);
    await expect(pause).toHaveCount(0);
    const card = main(page).getByRole('article', { name: 'old music' });
    await expect(card.getByText('Completed · 100 of 100 processed', { exact: true })).toBeVisible();
    await expect(card.getByRole('progressbar')).toHaveCount(0);
    expect(loaded, 'once for each list').toBe(2);
  });
}

test('an answer for a page that was left changes nothing on the next one', async ({ context, page }) => {
  let hold: Promise<void> | null = null;
  let waiting = 0;
  await page.route(/\/api\/(playlists\/import\/jobs|library-import\/batches)$/, async (route) => {
    waiting += Number(hold !== null);
    await hold;
    await route.fulfill({ json: [] }).catch(() => {});
  });
  const updates = await open(context, page, [], { greets: true });
  await main(page).getByRole('tab', { name: /^Imports/ }).click();
  await lose(updates);
  await expect(retry(main(page))).toBeVisible();
  let answer = () => {};
  hold = new Promise((resolve) => { answer = resolve; });
  updates.list([]);
  await expect.poll(() => waiting).toBe(2);
  await page.getByRole('link', { name: 'Search', exact: true }).click();
  await expect(page.locator('#search-query')).toBeVisible();
  hold = null;
  answer();
  await page.waitForTimeout(500);
  // The page still answers.
  await toActivity(page);
  await expect(main(page).getByText('No active transfers')).toBeVisible();
});
