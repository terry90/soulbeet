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

/** Imported, but the library did not list it. */
const missed = (check: unknown = { missed: { at: 1_790_000_000 } }) => ({
  percent: 100, job_id: 'j1', library_check: check,
  index: {
    failed: {
      code: 'index_not_found_after_scan', stage: 'index', retry: 'same_source_later', message: 'raw words',
      cause: null, retry_after_seconds: null, user_action: null,
    },
  },
});

/** Opens Activity, or the page at `path`, on a list the test sends and changes. */
async function openTransfers(
  context: BrowserContext,
  page: Page,
  path = '/activity?tab=transfers',
): Promise<(rows: Row[]) => void> {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    sockets.push(socket);
  });
  await freshSession(context, page, 'transfers');
  sockets.length = 0;
  await page.goto(path);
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

    test('the buttons of a wide list start and end on one line', async ({ context, page }) => {
      const send = await openTransfers(context, page);
      send([
        row('Moth Lantern.flac', 'ImportSkipped', undecided),
        row('Harbor Light.flac', 'Imported', missed()),
        row('Low Water.flac', { Failed: 'timed out' }, { retryable: true }),
        row('Undertow.flac', { Failed: 'timed out' }),
      ]);
      const words = ['choose_match', 'check_library', 'try_again', 'dismiss'].map(
        (word) => texts(locale)[`downloads.${word}`]!,
      );
      const buttons = words.map((name) => page.getByRole('main').getByRole('button', { name, exact: true }));
      for (const button of buttons) await expect(button).toBeVisible();
      const places = await Promise.all(buttons.map(async (button) => {
        const { x, width } = (await button.boundingBox())!;
        return `${x} ${width}`;
      }));
      expect(new Set(places).size, places.join(', ')).toBe(1);
    });

    test('no name and no word of a finished song breaks beside empty room on a small phone', async ({ context, page }) => {
      const owned = { skip: 'already_in_library' };
      (await openTransfers(context, page))([
        row('Paper Lanterns.flac', 'ImportSkipped', owned),
        ...album('Night Garden', [['01 Moth Lantern', 'ImportSkipped', owned], ['02 Wisteria', 'InProgress']]),
      ]);
      const words = texts(locale)['downloads.state_already_in_library']!;
      await section(page, 'in-progress').getByRole('button', { expanded: false }).click();
      for (const [list, name] of [['completed', 'Paper Lanterns'], ['in-progress', 'Moth Lantern']] as const) {
        for (const width of [390, 320]) {
          await page.setViewportSize({ width, height: 844 });
          for (const said of [name, words]) {
            const lines = () => section(page, list).getByText(said, { exact: true }).first().evaluate((said) => {
              const range = document.createRange();
              range.selectNodeContents(said);
              return new Set(Array.from(range.getClientRects(), (line) => line.top)).size;
            });
            await expect.poll(lines, `${said} at ${width}`).toBe(1);
          }
        }
      }
    });

    if (locale === 'en' || locale === 'de') {
      test('a song that was there before says so beside its name on a phone', async ({ context, page }) => {
        const send = await openTransfers(context, page);
        const owned = { skip: 'already_in_library' };
        send([
          row('Hollow Coast.flac', 'ImportSkipped', owned),
          ...album('Night Garden', [['01 Cold Frame', 'ImportSkipped', owned], ['02 Wisteria', 'InProgress']]),
        ]);
        const words = texts(locale)['downloads.state_already_in_library']!;
        await section(page, 'in-progress').getByRole('button', { expanded: false }).click();
        for (const [list, name] of [['completed', 'Hollow Coast'], ['in-progress', 'Cold Frame']] as const) {
          for (const width of [390, 320]) {
            await page.setViewportSize({ width, height: 844 });
            const title = section(page, list).getByText(name, { exact: true });
            const said = section(page, list).getByText(words, { exact: true }).first();
            const isBeside = async () => {
              const [from, at] = [(await title.boundingBox())!, (await said.boundingBox())!];
              return at.x > from.x + from.width - 1 && at.y < from.y + from.height;
            };
            await expect.poll(isBeside, `${name} at ${width}`).toBe(width === 390);
          }
        }
      });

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
    // The lines between rows, and the one above the songs, are as wide as these.
    for (const lined of Array.from(card.querySelectorAll('[data-testid="transfer-row"], ul'))) {
      const { left: from, right: to } = lined.getBoundingClientRect();
      left.push(from - box.left);
      right.push(box.right - to);
    }
    for (const song of Array.from(card.querySelectorAll('ul li'))) {
      left.push(text(song.querySelector('span')!).left - box.left);
      const end = song.querySelector('[title]');
      if (end && !song.querySelector('button')) {
        right.push(box.right - text(end).right);
      }
    }
    const hidden = card.scrollWidth - card.clientWidth;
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
      // Nothing in it, not even a target, is wider than the card.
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
    const failure = {
      code: 'unknown_handle', stage: 'input', retry: 'not_retryable', message: 'Download not found',
      cause: null, retry_after_seconds: null, user_action: null,
    };
    await stops.answer(409, {
      message: 'error running server function: Download not found (details: Some(Object {}))',
      code: 409,
      data: { ServerError: { message: 'Download not found', code: 409, details: failure } },
    });
    await expect(card.getByText(texts('de')['downloads.refused_moved_on']!)).toBeVisible();
    await expect(page.getByText('Download not found')).toHaveCount(0);
  });

  test('a song says by its sign alone where it is in Search on a phone, and its name has the room', async ({
    context,
    page,
  }) => {
    await page.setViewportSize({ width: 320, height: 640 });
    const send = await openTransfers(context, page, '/search');
    const over = { batch_label: 'Static Harbor - Glass Atlas' };
    send(album('Glass Atlas', [
      ['01 - Northern Line', 'Imported', { ...missed(), ...over }],
      ['02 - Paper Lanterns', 'Imported', { ...listed, ...over }],
    ]));
    const main = page.getByRole('main');
    const [attention, inLibrary] = [texts('de')['activity.badge_attention']!, texts('de')['downloads.state_in_library']!];
    // Every sign has its words for a screen reader and as a tooltip, and shows them from 640 px on.
    const showsSigns = async (sign: Locator, words: string) => {
      for (const width of [320, 390, 639, 640]) {
        await page.setViewportSize({ width, height: 640 });
        const text = sign.getByText(words, { exact: true });
        if (width === 640) {
          await expect(text).toBeVisible();
        } else {
          await expect(text).toBeHidden();
          await expect(sign.locator('svg')).toBeVisible();
          expect((await sign.boundingBox())!.width, `${words} at ${width}`).toBe(36);
        }
        await expect(sign).toHaveAttribute('title', words);
      }
      await page.setViewportSize({ width: 320, height: 640 });
    };
    const search = async (words: string) => {
      await page.locator('#search-query').fill(words);
      await page.keyboard.press('Enter');
      const found = main.locator('li, div.group').filter({ hasText: words })
        .filter({ has: page.getByRole('button', { name: attention }) }).last();
      await expect(found).toBeVisible({ timeout: 45_000 });
      await showsSigns(found.getByRole('button', { name: attention }), attention);
      return found.getByText(words, { exact: true }).first();
    };
    const width = async (name: Locator) => (await name.boundingBox())?.width ?? 0;
    expect(await width(await search('Northern Line'))).toBeGreaterThan(80);
    const name = await search('Glass Atlas');
    expect(await width(name)).toBeGreaterThan(40);
    await name.click();
    const song = main.getByText('Paper Lanterns', { exact: true });
    await expect(song).toBeVisible({ timeout: 45_000 });
    expect(await width(song)).toBeGreaterThan(60);
    await showsSigns(main.getByRole('img', { name: inLibrary }), inLibrary);
  });
});

test('a song that the library does not show is looked for once and changes nothing else', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const changes: string[] = [];
  const looks: { body: unknown; answer: (rows: Row[]) => Promise<void> }[] = [];
  page.on('request', (request) => {
    if (request.method() === 'POST' && /\/api\/(downloads|acquire|library)/.test(request.url())) {
      changes.push(new URL(request.url()).pathname);
    }
  });
  await page.route('**/api/downloads/check-library', (route) => {
    looks.push({
      body: route.request().postDataJSON(),
      answer: (rows) => route.fulfill({ json: { rows, gone: [] } }),
    });
  });
  const send = await openTransfers(context, page);
  const song = (over: Record<string, unknown>) => row('Harbor Light.flac', 'Imported', over);
  const other = row('Pale Signal.flac', 'Imported', { ...missed(), job_id: 'j2' });
  send([song(missed()), other]);
  changes.length = 0;

  const needs = section(page, 'needs-attention');
  await expect(needs.getByRole('button', { name: /Discard/ })).toHaveCount(0);
  const button = needs.getByRole('button', { name: 'Check library again' }).first();
  const rest = await button.boundingBox();
  await button.focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  const busy = needs.getByRole('button', { name: 'Checking library…' });
  await expect(busy).toHaveAttribute('aria-busy', 'true');
  await expect(busy).toBeFocused();
  const looking = await busy.boundingBox();
  expect({ width: looking!.width, height: looking!.height }).toEqual({ width: rest!.width, height: rest!.height });

  // The server looks for it, and the row stays where it is until it knows.
  await looks[0]!.answer([song(missed({ again: { last: 1_790_000_000 } }))]);
  await expect(busy).toBeFocused();
  send([song(missed({ missed: { at: 1_790_000_600 } }))]);
  await expect(needs.getByText('Checked again. Not there yet.')).toBeVisible();
  await expect(needs.getByRole('button', { name: 'Check library again' }).first()).toBeFocused();

  // Another look finds it. The focus stays with the song that still misses, then goes with the last one.
  await page.keyboard.press('Enter');
  await expect.poll(() => looks.length).toBe(2);
  await looks[1]!.answer([song(listed)]);
  await expect(section(page, 'completed').getByText('In library')).toBeVisible();
  await expect(needs.getByRole('heading', { name: 'Needs attention' })).toBeFocused();
  await needs.getByRole('button', { name: 'Check library again' }).focus();
  send([row('Pale Signal.flac', 'Imported', listed)]);
  await expect(section(page, 'completed').getByRole('heading', { name: 'Completed' })).toBeFocused();

  const [path] = [{ looks: [{ job_id: 'j1', item: 'Harbor Light.flac' }] }];
  expect(looks.map((look) => look.body)).toEqual([path, path]);
  expect(changes).toEqual(['/api/downloads/check-library', '/api/downloads/check-library']);
});

test('the page stays where it is when the focus goes to a song or a heading', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 600 });
  const send = await openTransfers(context, page);
  // Without this the browser itself moves the page when a card gets another line.
  await page.addStyleTag({ content: '* { overflow-anchor: none !important; }' });
  const rest = Array.from({ length: 14 }, (_, i) => row(`Quiet Antenna ${i}.flac`, 'InProgress'));
  const songs = (second: Record<string, unknown>, state: unknown) =>
    album('Night Garden', [['01 Cold Frame', 'Imported', missed()], ['02 Moth Lantern', state, second]]);
  const rowTop = async () => (await page.getByRole('main').getByTestId('transfer-row').first().boundingBox())!.y;
  send([...songs({ retryable: true }, { Failed: 'timed out' }), ...rest]);
  const needs = section(page, 'needs-attention');
  await needs.getByRole('button', { expanded: false, name: /Hollow Pines/ }).click();
  await needs.getByRole('button', { name: /Moth Lantern/ }).focus();
  const top = await rowTop();
  send(songs(listed, 'Imported'));
  await expect(needs.getByRole('listitem').filter({ hasText: 'Moth Lantern' })).toBeFocused();
  expect(await rowTop()).toBe(top);

  // The heading it goes to stands below what is seen.
  await needs.getByRole('button', { name: 'Check library again' }).focus();
  send(songs(listed, 'Imported').map((song) => ({ ...song, state: 'Imported', ...listed })));
  const completed = section(page, 'completed').getByRole('heading', { name: 'Completed' });
  await expect(completed).toBeFocused();
  await expect(completed).not.toBeInViewport();
});

test('what moves up under the pointer cannot be pressed for half a second', async ({ context, page }) => {
  const stops = await holdStops(page);
  const send = await openTransfers(context, page);
  send([row('Harbor Light.flac', 'Imported', missed()), row('Low Water.flac', 'InProgress')]);
  const ring = section(page, 'in-progress').getByRole('button', { name: 'Cancel download' });
  await expect(ring).toBeVisible();
  await page.waitForTimeout(700);

  const watched = await ring.evaluateHandle((button) => {
    const top = button.getBoundingClientRect().top;
    const seen: { reached?: boolean } = {};
    const look = () => {
      const now = button.getBoundingClientRect();
      if (button.isConnected && now.top === top) {
        requestAnimationFrame(look);
        return;
      }
      const under = document.elementFromPoint(now.x + now.width / 2, now.y + now.height / 2);
      seen.reached = !button.isConnected || button.contains(under);
    };
    look();
    return seen;
  });
  send([row('Harbor Light.flac', 'Imported', listed)]);
  await expect.poll(() => watched.evaluate((seen) => seen.reached)).toBe(false);

  await ring.click();
  await expect.poll(() => stops.asked.length).toBe(1);
});

for (const [opens, height] of [['down', 1200], ['up', 600]] as const) {
  for (const path of ['/activity?tab=transfers', '/search']) {
    test(`an open menu that goes ${opens} takes every press while its row is held at ${path}`, async ({ context, page }) => {
      await page.setViewportSize({ width: 1280, height });
      const asked: string[] = [];
      page.on('request', (request) => {
        if (request.method() === 'POST' && /\/api\/(downloads|acquire|library)/.test(request.url())) {
          asked.push(new URL(request.url()).pathname);
        }
      });
      const send = await openTransfers(context, page, path);
      const timedOut = { Failed: 'timed out' };
      const rows = (cedar: unknown) => [
        row('Amber.flac', timedOut), row('Cedar.flac', cedar), row('Fern.flac', timedOut),
        ...album('Night Garden', [
          ['01 Cold Frame', timedOut, { retryable: true }], ['02 Wisteria', timedOut, { retryable: true }],
        ]),
      ];
      send(rows(timedOut));
      if (path === '/search') await page.getByRole('button', { name: 'Active transfers drawer' }).click();
      const list = page.getByTestId('transfers-failed').filter({ visible: true });
      const dots = list.getByRole('button', { name: /Night Garden/ }).and(page.locator('[aria-haspopup=menu]'));
      const menu = page.locator('[data-menu-surface]');

      for (const place of ['entry', 'beside'] as const) {
        send(rows(timedOut));
        await expect(list.getByText('Cedar')).toBeVisible();
        await expect(list.getByTestId('transfer-row').first()).toContainText('Amber');
        await dots.click();
        const entry = menu.getByRole('menuitem', { name: 'Details' });
        await expect(entry).toBeVisible();
        const [box, from] = [(await menu.boundingBox())!, (await dots.boundingBox())!];
        expect(box.y > from.y, `${opens}: ${JSON.stringify({ box, from })}`).toBe(opens === 'down');
        asked.length = 0;

        // Cedar goes, and what stands under it moves. Pressed in that frame, on an entry or at the
        // first button that the menu does not cover.
        const pressed = await entry.evaluateHandle((entry, place) => {
          const menu = entry.closest('[data-menu-surface]')!;
          const middle = (element: Element) => {
            const { x, y, width, height } = element.getBoundingClientRect();
            return [x + width / 2, y + height / 2] as const;
          };
          const isCovered = ([x, y]: readonly [number, number]) => {
            const { left, right, top, bottom } = menu.getBoundingClientRect();
            return x > left && x < right && y > top && y < bottom;
          };
          const top = menu.getBoundingClientRect().top;
          const seen: { hit?: string } = {};
          const look = () => {
            if (menu.isConnected && menu.getBoundingClientRect().top === top) {
              requestAnimationFrame(look);
              return;
            }
            const buttons = menu.closest('[data-testid=transfers-failed]')!.querySelectorAll('[data-testid=transfer-row] button');
            const free = Array.from(buttons, middle).find((at) => !isCovered(at))!;
            const hit = document.elementFromPoint(...(place === 'entry' ? middle(entry) : free)) as HTMLElement;
            seen.hit = hit.closest('[role=menuitem]') ? 'entry'
              : hit.closest('[data-menu-surface]') ? 'menu'
              : hit === menu.previousElementSibling ? 'layer' : hit.outerHTML;
            hit.click();
          };
          look();
          return seen;
        }, place);
        send(rows('InProgress'));
        await expect.poll(() => pressed.evaluate((seen) => seen.hit)).toBe(place === 'entry' ? 'menu' : 'layer');
        if (place === 'entry') {
          await expect(menu).toBeVisible();
          await expect(page.getByRole('dialog', { name: 'Details' })).toHaveCount(0);
          // Once the hold has ended, it does what it says.
          await entry.click({ trial: true });
          await page.keyboard.press('Escape');
        }
        await expect(menu).toHaveCount(0);
        await expect(list.getByText('Amber')).toBeVisible();
        expect(asked).toEqual([]);
      }
    });
  }
}

test('a server that is older than the open page is named once it was asked', async ({ context, page }) => {
  await page.route('**/api/downloads/check-library', (route) => route.fulfill({ status: 404, body: 'Not Found' }));
  const send = await openTransfers(context, page);
  send([row('Harbor Light.flac', 'Imported', missed())]);
  const needs = section(page, 'needs-attention');
  await needs.getByRole('button', { name: 'Check library again' }).click();
  await expect(needs.getByText(texts('en')['downloads.check_needs_update']!)).toBeVisible();
  await expect(needs.getByRole('button', { name: 'Check library again' })).toHaveCount(0);
});

test('a server that cannot look again is named, without a button that does nothing', async ({ context, page }) => {
  const send = await openTransfers(context, page);
  send([row('Harbor Light.flac', 'Imported', missed(null))]);
  const needs = section(page, 'needs-attention');
  await expect(needs.getByText(texts('en')['downloads.check_needs_update']!)).toBeVisible();
  await expect(needs.getByRole('button', { name: 'Check library again' })).toHaveCount(0);
});

test('nobody looks through the library without signing in', async ({ request }) => {
  const answer = await request.post('/api/downloads/check-library', { data: { looks: [{ job_id: 'j1', item: 'a.flac' }] } });
  expect(answer.status()).toBe(401);
});
