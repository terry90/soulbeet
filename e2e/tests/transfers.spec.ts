// What the lists of Activity draw, and what they ask of the server. The updates socket is
// answered here, so every state a download can have stands still.

import { type BrowserContext, expect, type Locator, type Page, test, type WebSocketRoute } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { freshSession } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

type Row = Record<string, unknown> & { item: string };

const row = (item: string, state: unknown, over: Record<string, unknown> = {}): Row => ({
  id: item, source: 'peer', item, size: 100, transferred: 50, state, percent: 50, speed: 0, error: null,
  backend: 'slskd', batch_id: null, batch_label: null, index: null, ...over,
});
const album = (name: string, songs: [string, unknown, Record<string, unknown>?][]): Row[] =>
  songs.map(([title, state, over]) =>
    row(`${name}\\${title}.flac`, state, { batch_id: name, batch_label: `Hollow Pines - ${name}`, ...over }));

const undecided = {
  retryable: true, skip: { no_match: { candidates: 3 } }, percent: 100, local_path: '/downloads/kept.flac',
};
const listed = { index: 'listed', percent: 100 };

/** Opens Activity on a list the test sends and changes. */
async function openTransfers(
  context: BrowserContext,
  page: Page,
): Promise<(rows: Row[]) => void> {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    sockets.push(socket);
  });
  await freshSession(context, page, 'transfers');
  sockets.length = 0;
  await page.goto('/activity?tab=transfers');
  await expect.poll(() => sockets.length).toBeGreaterThan(0);
  return (rows) => {
    for (const socket of sockets) {
      socket.send(Buffer.from(JSON.stringify({ Progress: rows })));
    }
  };
}

/** The drawer has the same list, closed. */
const section = (page: Page, name: string) => page.getByRole('main').getByTestId(`transfers-${name}`);

const texts = (locale: string): Record<string, string> =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, 'library.json'), 'utf8'));

for (const locale of ['en', 'de', 'es', 'fr', 'ru']) {
  test.describe(locale, () => {
    test.use({ locale });

    test('no tab of Activity is cut on a small screen', async ({ context, page }) => {
      const names = ['transfers', 'imports', 'upgrades', 'history'].map((tab) => texts(locale)[`activity.tab_${tab}`]!);
      await page.route('**/api/playlists/import/jobs', (route) =>
        route.fulfill({
          json: Array.from({ length: 12 }, (_, i) => (
            { job_id: `j${i}`, batch_id: 'b', artist: 'Mira Vale', title: `Low Water ${i}`, state: 'failed' }
          )),
        }));
      const send = await openTransfers(context, page);
      send(Array.from({ length: 12 }, (_, i) => row(`${i}.flac`, 'ImportSkipped', undecided)));
      const bar = page.getByRole('tablist');
      const tabs = bar.getByRole('tab');
      await expect(tabs.nth(0)).toContainText('12');
      await expect(tabs.nth(1)).toContainText('12');

      for (const width of [320, 360, 390, 640, 767, 1280]) {
        await page.setViewportSize({ width, height: 700 });
        for (const selected of [0, 3]) {
          await tabs.nth(selected).click();
          await expect(tabs.nth(selected)).toHaveAttribute('aria-selected', 'true');
          // A tab is whole when nothing of it, nor of its bar, is wider than the place it has. A
          // finger needs 44 px of it.
          await expect.poll(() => bar.evaluate((bar) => {
            const box = bar.getBoundingClientRect();
            const inside = Array.from(bar.querySelectorAll('[role=tab]')).every((tab) => {
              const { left, right, width } = tab.getBoundingClientRect();
              return left >= box.left && right <= box.right && width >= 44 && tab.scrollWidth <= tab.clientWidth;
            });
            return inside && bar.scrollWidth <= bar.clientWidth && box.right <= window.innerWidth;
          }), `${locale} at ${width}`).toBe(true);
          for (const [nth, name] of names.entries()) {
            // The name is there for a screen reader, and as a tooltip where only the icon is seen.
            await expect(tabs.nth(nth)).toHaveAccessibleName(new RegExp(`^${name}`));
            const isNamed = ((await tabs.nth(nth).getByText(name, { exact: true }).boundingBox())?.width ?? 0) > 1;
            if (nth === selected || width === 1280) {
              expect(isNamed, `${name} at ${width}`).toBe(true);
            }
            if (!isNamed) {
              await expect(tabs.nth(nth)).toHaveAttribute('title', name);
              await expect(tabs.nth(nth).locator('svg')).toBeVisible();
            }
          }
        }
        await tabs.nth(0).click();
      }
    });

    if (locale === 'en' || locale === 'de') {
      test('a phone 360 px wide has room for every name', async ({ context, page }) => {
        await page.setViewportSize({ width: 360, height: 700 });
        await page.route('**/api/playlists/import/jobs', (route) =>
          route.fulfill({ json: [{ job_id: 'j', batch_id: 'b', artist: 'Mira Vale', title: 'Low Water', state: 'failed' }] }));
        (await openTransfers(context, page))([row('Quiet Antenna.flac', 'InProgress')]);
        const tabs = page.getByRole('tablist').getByRole('tab');
        await expect(tabs.nth(0)).toContainText('1');
        await expect(tabs.nth(1)).toContainText('1');
        for (const [nth, tab] of ['transfers', 'imports', 'upgrades', 'history'].entries()) {
          await expect(tabs.nth(nth)).not.toHaveAttribute('title');
          const name = tabs.nth(nth).getByText(texts(locale)[`activity.tab_${tab}`]!, { exact: true });
          expect((await name.boundingBox())!.width).toBeGreaterThan(1);
        }
      });
    }
  });
}

test('the arrow keys go through all tabs of Activity', async ({ context, page }) => {
  await openTransfers(context, page);
  const tab = (name: string) => page.getByRole('tab', { name });
  await tab('Transfers').focus();
  for (const [key, name] of [
    ['ArrowRight', 'Imports'], ['ArrowRight', 'Upgrades'], ['ArrowRight', 'History'], ['ArrowRight', 'Transfers'],
    ['End', 'History'], ['ArrowLeft', 'Upgrades'], ['Home', 'Transfers'],
  ] as const) {
    await page.keyboard.press(key);
    await expect(tab(name)).toBeFocused();
    await expect(tab(name)).toHaveAttribute('aria-selected', 'true');
  }
});

/** Where what is seen of a row starts and ends, from the edges of its card. */
async function lines(
  card: Locator,
): Promise<{ left: number[]; right: number[]; targets: number[]; tile: number; hidden: number }> {
  return card.evaluate((card) => {
    const box = card.getBoundingClientRect();
    const main = card.querySelector('[data-testid="transfer-row"]')!;
    const tile = main.querySelector('svg')!.parentElement!.getBoundingClientRect();
    const left = [tile.left - box.left];
    const right: number[] = [];
    const targets: number[] = [];
    const text = (of: Element) => {
      const range = document.createRange();
      range.selectNodeContents(of);
      return range.getBoundingClientRect();
    };
    for (const button of Array.from(card.querySelectorAll('button'))) {
      const { width, height } = button.getBoundingClientRect();
      const [ring, dots] = [button.querySelector('svg[width="36"]'), button.querySelector('svg[width="18"]')];
      if (ring) {
        right.push(box.right - ring.getBoundingClientRect().right);
        targets.push(width, height);
      } else if (button.getAttribute('aria-haspopup') === 'menu' && dots) {
        // The last dot ends 3 of 24 inside its icon.
        const icon = dots.getBoundingClientRect();
        right.push(box.right - icon.right + icon.width / 8);
        targets.push(width, height);
      }
    }
    for (const song of Array.from(card.querySelectorAll('ul li'))) {
      left.push(text(song.firstElementChild!).left - box.left);
      if (!song.querySelector('button')) {
        right.push(box.right - text(song.lastElementChild!).right);
      }
    }
    const hidden = Math.max(
      ...Array.from(card.querySelectorAll('[role="group"]')).map((row) => row.scrollWidth - row.clientWidth),
    );
    return { left, right, targets, tile: tile.width, hidden };
  });
}

for (const width of [320, 390, 1280]) {
  test(`rows start and end on the same lines at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 900 });
    const send = await openTransfers(context, page);
    send([
      ...album('Night Garden', [
        ['01 Cold Frame', 'ImportSkipped', undecided],
        ['02 Moth Lantern', 'Imported', listed],
        ['03 Wisteria', 'InProgress'],
      ]),
      ...album('Copper Season', [['01 Brass Orchard', 'InProgress'], ['02 Kiln Weather', 'Queued']]),
      row('Paper Lanterns.flac', 'Imported', listed),
      row('Undertow.flac', 'Cancelled'),
    ]);
    const margin = width === 1280 ? 16 : 14;
    // The card has a border of 1 px.
    const line = margin + 1;
    for (const name of ['needs-match', 'in-progress']) {
      const card = section(page, name).locator('.rounded-\\[12px\\]').first();
      await card.getByRole('button', { expanded: false }).first().click();
      await expect(card.locator('ul li').first()).toBeVisible();
      const seen = await lines(card);
      expect(seen.tile).toBe(44);
      // Nothing of a row, not even a target, is wider than its card.
      expect(seen.hidden).toBe(0);
      for (const edge of [...seen.left, ...seen.right]) {
        expect(Math.abs(edge - line), `${name}: ${JSON.stringify(seen)}`).toBeLessThanOrEqual(0.5);
      }
      expect(Math.min(...seen.targets)).toBeGreaterThanOrEqual(44);
    }
    const clear = await page.getByRole('button', { name: 'Clear history' }).boundingBox();
    expect(clear!.height).toBeGreaterThanOrEqual(44);
  });
}

test('the menu of the last download opens above it and shows every entry', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const send = await openTransfers(context, page);
  send(['Amber', 'Low Water'].map((name) => row(`${name}.flac`, 'ImportSkipped', undecided)));
  const last = section(page, 'needs-match').getByRole('group', { name: 'Low Water', exact: true });
  const dots = last.getByRole('button', { name: /^Actions for / });
  await dots.click();
  const entries = last.getByRole('menuitem');
  await expect(entries).toHaveCount(4);
  await expect(entries.first()).toBeFocused();
  // Nothing lies over an entry, such as the player at the bottom.
  const seen = await entries.evaluateAll((entries) => entries.every((entry) => {
    const { left, top, width, height } = entry.getBoundingClientRect();
    return entry.contains(document.elementFromPoint(left + width / 2, top + height / 2));
  }));
  expect(seen).toBe(true);
  const [menu, target] = await Promise.all([last.getByRole('menu').boundingBox(), dots.boundingBox()]);
  expect(menu!.y + menu!.height).toBeLessThanOrEqual(target!.y);
});

test('the list takes the focus of a download that moves to another section or leaves', async ({
  context,
  page,
}) => {
  const send = await openTransfers(context, page);
  const low = (state: unknown, over = {}) => row('Low Water.flac', state, over);
  send([row('Amber.flac', 'InProgress'), low('ImportSkipped', undecided)]);
  const choose = section(page, 'needs-match').getByRole('button', { name: /^Choose match/ });
  await choose.focus();
  send([row('Amber.flac', 'InProgress'), low({ Failed: 'beets' }, { ...undecided, skip: null })]);
  await expect(section(page, 'failed')).toBeVisible();
  const list = page.getByRole('main').locator('[data-focus-list]');
  await expect(list).toBeFocused();

  send([low({ Failed: 'peer offline' }, { retryable: false, skip: null })]);
  await section(page, 'failed').getByRole('button', { name: /^Remove from list/ }).click();
  await expect(section(page, 'failed')).toBeHidden();
  await expect(list).toBeFocused();
});

test('an import is sent once, whatever is pressed before the server answers', async ({ context, page }) => {
  const asked: string[] = [];
  const held: (() => Promise<void>)[] = [];
  await page.route('**/api/downloads/retry-import', (route) => {
    asked.push(route.request().postData() ?? '');
    held.push(() => route.fulfill({ json: null }));
  });
  const send = await openTransfers(context, page);
  send([row('Low Water.flac', 'ImportSkipped', undecided), row('Amber.flac', 'ImportSkipped', undecided)]);
  const card = (name: string) => section(page, 'needs-match').getByRole('group', { name, exact: true });
  const pick = async (name: string, entry: string) => {
    await card(name).getByRole('button', { name: /^Actions for / }).click();
    await card(name).getByRole('menuitem', { name: entry }).click();
  };
  await pick('Low Water', 'Import with current tags');
  await expect(card('Low Water').getByRole('button', { name: /Importing/ })).toHaveAttribute('aria-disabled', 'true');
  await pick('Amber', 'Import with current tags');
  await expect.poll(() => asked.length).toBe(2);
  await card('Low Water').getByRole('button', { name: /Importing/ }).click({ force: true });
  for (const answer of held) await answer();
  // The answer is not the end: until the server sends the song again there is nothing to ask.
  await expect(card('Low Water').getByRole('button', { name: /Importing/ })).toBeVisible();
  expect(asked.length).toBe(2);
});

/** What the server sends when it refuses a request. */
const refusal = (code: string, message: string) => {
  const details = {
    code, stage: 'input', retry: 'not_retryable', message, cause: null, retry_after_seconds: null, user_action: null,
  };
  return {
    message: `error running server function: ${message} (details: Some(Object {}))`,
    code: 409,
    data: { ServerError: { message, code: 409, details } },
  };
};

test('why an import was refused comes into view under its button', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 640 });
  await page.route('**/api/downloads/import-choices', (route) =>
    route.fulfill({ json: { kind: 'Album', candidates: [], missing_tags: false } }));
  await page.route('**/api/downloads/retry-import', (route) =>
    route.fulfill({ status: 409, json: refusal('import_choice_invalid', 'candidate a1 does not fit') }));
  const send = await openTransfers(context, page);
  send(album('Night Garden', [['Cold Frame', 'ImportSkipped', undecided], ['Moth Lantern', 'ImportSkipped', undecided]]));
  const card = section(page, 'needs-match');
  await card.getByRole('button', { name: texts('en')['downloads.choose_match']! }).click();
  const button = card.getByRole('button', { name: texts('en')['downloads.picker_import_singletons']! });
  await expect(button).toBeVisible();
  // As far down as it goes: what comes under it is behind the player.
  await button.evaluate((button) => button.scrollIntoView({ block: 'end' }));
  await button.click();
  await expect(card.getByText(texts('en')['downloads.refused_match']!)).toBeInViewport({ ratio: 1 });
});

test('a reason from before does not move the page', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 640 });
  await page.route('**/api/downloads/retry-import', (route) =>
    route.fulfill({ status: 409, json: refusal('import_choice_invalid', 'candidate a1 does not fit') }));
  const send = await openTransfers(context, page);
  send(['Low Water', 'Amber', 'Fen Lights'].map((name) => row(`${name}.flac`, 'ImportSkipped', undecided)));
  const last = section(page, 'needs-match').getByRole('group').last();
  const reason = last.getByText(texts('en')['downloads.refused_match']!);
  await last.getByRole('button', { name: /^Actions for / }).click();
  await last.getByRole('menuitem', { name: 'Import with current tags' }).click();
  await expect(reason).toBeInViewport({ ratio: 1 });
  await page.getByRole('tab', { name: 'History' }).click();
  await expect(reason).toHaveCount(0);
  await page.getByRole('main').evaluate((main) => {
    for (let box: Element | null = main; box; box = box.parentElement) box.scrollTop = 0;
  });
  await page.getByRole('tab', { name: 'Transfers' }).click();
  await expect(reason).toBeAttached();
  await expect(reason).not.toBeInViewport();
  await expect(page.getByRole('heading', { name: 'Activity', exact: true }).first()).toBeInViewport();
});

/** Holds the answers to the requests that stop a download, and notes what they name. */
async function holdStops(page: Page): Promise<{ asked: string[]; answer: (status?: number, json?: unknown) => Promise<void> }> {
  const asked: string[] = [];
  const held: ((status: number, json: unknown) => Promise<void>)[] = [];
  await page.route('**/api/downloads/cancel', (route) => {
    asked.push(JSON.parse(route.request().postData() ?? '{}').req.id);
    held.push((status, json) => route.fulfill({ status, json }));
  });
  return {
    asked,
    answer: async (status = 200, json = null) => {
      await expect.poll(() => held.length).toBeGreaterThan(0);
      await held.shift()!(status, json);
    },
  };
}

test('an album is stopped to its end while it moves to Failed, without the songs that ended', async ({
  context,
  page,
}) => {
  const stops = await holdStops(page);
  const send = await openTransfers(context, page);
  const songs = (first: unknown, third: unknown) => album('Night Garden', [
    ['01 Cold Frame', first], ['02 Moth Lantern', 'InProgress'], ['03 Wisteria', third], ['04 Undertow', 'Queued'],
  ]);
  send(songs('InProgress', 'InProgress'));
  await section(page, 'in-progress').getByRole('button', { name: 'Cancel album downloads' }).click();
  await expect.poll(() => stops.asked.length).toBe(1);

  send(songs({ Failed: 'timed out' }, 'Imported'));
  const failed = section(page, 'failed');
  await expect(failed.getByText('2 still downloading')).toBeVisible();
  await stops.answer();
  await stops.answer();
  await stops.answer();
  expect(stops.asked.map((id) => id.split('\\')[1])).toEqual([
    '01 Cold Frame.flac', '02 Moth Lantern.flac', '04 Undertow.flac',
  ]);
  await expect(failed.getByText('still downloading')).toHaveCount(0);
});

test.describe('in German', () => {
  test.use({ locale: 'de' });

  test('a refused stop is told in the language of the listener', async ({ context, page }) => {
    const stops = await holdStops(page);
    const send = await openTransfers(context, page);
    send([row('Low Water.flac', 'InProgress')]);
    const card = section(page, 'in-progress');
    await card.getByRole('button', { name: texts('de')['downloads.cancel_download']! }).click();
    await stops.answer(409, refusal('unknown_handle', 'Download not found'));
    await expect(card.getByText(texts('de')['downloads.refused_moved_on']!)).toBeVisible();
    await expect(page.getByText('Download not found')).toHaveCount(0);
  });

  test('the button of a row keeps its size through everything it says', async ({ context, page }) => {
    const answers: (() => Promise<void>)[] = [];
    await page.route('**/api/downloads/import-choices', (route) => {
      answers.push(() => route.fulfill({ json: { kind: 'Track', candidates: [], missing_tags: false } }));
    });
    await page.route('**/api/downloads/retry-import', () => {});
    const send = await openTransfers(context, page);
    send([row('Low Water.flac', 'ImportSkipped', undecided)]);
    const card = section(page, 'needs-match');
    const says = async (key: string) => {
      const button = card.getByRole('button', { name: texts('de')[key]!, exact: true });
      await expect(button).toBeVisible();
      const { x, width, height } = (await button.boundingBox())!;
      return { x, width, height };
    };
    const rest = await says('downloads.choose_match');
    await card.getByRole('button', { name: texts('de')['downloads.choose_match']!, exact: true }).click();
    expect(await says('downloads.finding_matches')).toEqual(rest);
    await answers[0]!();
    expect(await says('downloads.hide_matches')).toEqual(rest);
    await card.getByRole('button', { name: /^Aktionen/ }).click();
    await card.getByRole('menuitem', { name: texts('de')['downloads.current_tags']! }).click();
    expect(await says('downloads.importing')).toEqual(rest);
  });
});
