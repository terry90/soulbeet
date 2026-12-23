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

// German has the longest word for a song that failed.
for (const [locale, width] of [['en', 320], ['en', 390], ['en', 1280], ['de', 320]] as const) {
  test.describe(`rows in ${locale}`, () => {
    test.use({ locale });

    test(`rows start and end on the same lines at ${width} px`, async ({ context, page }) => {
      await page.setViewportSize({ width, height: 900 });
      const send = await openTransfers(context, page);
      send([
        ...album('Night Garden', [
          ['01 Cold Frame', 'ImportSkipped', undecided],
          ['02 Moth Lantern', 'Imported', listed],
          ['03 Wisteria', 'InProgress'],
          ['04 Last Frost', { Failed: 'gone' }],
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
      const clear = await page.getByRole('button', { name: texts(locale)['downloads.clear_history']! }).boundingBox();
      expect(clear!.height).toBeGreaterThanOrEqual(44);
    });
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

const editions = {
  kind: 'Album', missing_tags: false, job: 'night-garden', files: 5,
  candidates: [['a1', 'Night Garden', 4], ['a2', 'Night Garden (Live)', 5]].map(([id, title, matched]) => ({
    data_source: 'MusicBrainz', id, artist: 'Hollow Pines', title, album: null, year: 2021, country: 'US',
    disambig: 'Studio edition', per_mille: 845, differs: ['album', 'missing tracks'], length_secs: null,
    tracks: { matched, total: 5, extra_files: 1 },
  })),
};

/** As long as a listener needs to read what a button says now. A press before that does not count. */
const read = (page: Page) => page.waitForTimeout(600);

/** Notes what is asked about the matches, and answers with what the test says at that moment. */
async function answerMatches(page: Page): Promise<{ found: unknown; refuses: boolean; sent: unknown[] }> {
  const server = { found: editions as unknown, refuses: false, sent: [] as unknown[] };
  await page.route('**/api/downloads/import-choices', (route) => (server.refuses
    ? route.fulfill({ status: 500, json: { message: 'beets timed out', code: 500, data: null } })
    : route.fulfill({ json: server.found })));
  await page.route('**/api/downloads/retry-import', (route) => {
    server.sent.push(JSON.parse(route.request().postData() ?? '{}'));
    return route.fulfill({ json: null });
  });
  return server;
}

const waiting = album('Night Garden', [
  ['01 Cold Frame', 'ImportSkipped', undecided], ['02 Moth Lantern', 'ImportSkipped', undecided],
]);

// The sixth match lies where the line to press was, and has its focus.
for (const second of ['pointer', 'Space', 'ArrowDown']) {
  test(`a second press on Show all keeps the match that was chosen (${second})`, async ({ context, page }) => {
    const server = await answerMatches(page);
    server.found = {
      ...editions,
      candidates: Array.from({ length: 8 }, (_, i) => ({ ...editions.candidates[0]!, id: `m${i}`, title: `Night Garden ${i}` })),
    };
    (await openTransfers(context, page))(waiting);
    const card = section(page, 'needs-match');
    await card.getByRole('button', { name: 'Choose match' }).click();
    const radios = card.getByRole('radio');
    await expect(radios).toHaveCount(5);
    await card.locator('[role=radiogroup] label').first().click();
    await expect(radios.first()).toBeChecked();
    await read(page);
    const all = card.getByRole('button', { name: 'Show all 8 matches' });
    if (second === 'pointer') {
      await all.dblclick();
    } else {
      await all.focus();
      await page.keyboard.press('Enter');
      await expect(radios.nth(5)).toBeFocused();
      await page.keyboard.press(second);
    }
    await expect(radios).toHaveCount(8);
    await page.waitForTimeout(100);
    await expect(radios.first()).toBeChecked();
    // Once they were read, they can be chosen.
    await read(page);
    await card.locator('[role=radiogroup] label').nth(5).click();
    await expect(radios.nth(5)).toBeChecked();
  });
}

test('a second press on Hide matches imports nothing', async ({ context, page }) => {
  const server = await answerMatches(page);
  (await openTransfers(context, page))([
    row('Low Water.flac', { Failed: 'beets exited' }, { retryable: true, percent: 100, local_path: '/downloads/kept.flac' }),
  ]);
  const card = section(page, 'failed');
  await card.locator('button[aria-haspopup="menu"]').click();
  await page.getByRole('menuitem', { name: 'Choose match' }).click();
  await expect(card.getByRole('radiogroup')).toBeVisible();
  await read(page);
  await card.getByRole('button', { name: 'Hide matches' }).dblclick();
  await expect(card.getByRole('radiogroup')).toHaveCount(0);
  const again = card.getByRole('button', { name: 'Try again' });
  await expect(again).toBeVisible();
  await page.waitForTimeout(100);
  expect(server.sent).toEqual([]);
  await read(page);
  await again.click();
  await expect.poll(() => server.sent.length).toBe(1);
  // It is about whatever is kept, not about the matches that were in front of the listener.
  expect(JSON.stringify(server.sent)).not.toContain('night-garden');
});

test('matches that load again by keyboard take the focus', async ({ context, page }) => {
  const server = await answerMatches(page);
  (await openTransfers(context, page))(waiting);
  const card = section(page, 'needs-match');
  await card.getByRole('button', { name: 'Choose match' }).click();
  await card.locator('[role=radiogroup] label').nth(1).click();
  await read(page);
  await card.getByRole('button', { name: 'Hide matches' }).click();
  server.refuses = true;
  await read(page);
  await card.getByRole('button', { name: 'Choose match' }).click();
  const again = card.getByRole('button', { name: 'Try again' });
  await again.focus();
  server.refuses = false;
  await page.keyboard.press('Enter');
  await expect(again).toHaveCount(0);
  await expect(card.getByRole('radio').nth(1)).toBeFocused();
  await expect(card.getByRole('radio').nth(1)).toBeChecked();
});

for (const [without, found, field] of [
  ['a match', { ...editions, candidates: [] }, 'MusicBrainz release link or ID'],
  ['a match and tags', { ...editions, candidates: [], missing_tags: true }, 'Artist / Album Artist (required)'],
] as const) {
  test(`trying again by keyboard gives the focus to the field that stands there without ${without}`, async ({
    context, page,
  }) => {
    const server = await answerMatches(page);
    server.found = found;
    (await openTransfers(context, page))(waiting);
    const card = section(page, 'needs-match');
    await card.getByRole('button', { name: 'Choose match' }).click();
    await read(page);
    await card.getByRole('button', { name: 'Hide matches' }).click();
    server.refuses = true;
    await read(page);
    await card.getByRole('button', { name: 'Choose match' }).click();
    const again = card.getByRole('button', { name: 'Try again' });
    await again.focus();
    server.refuses = false;
    await page.keyboard.press('Enter');
    await expect(again).toHaveCount(0);
    await expect(card.getByRole('textbox', { name: field })).toBeFocused();
  });
}

test('an import from the drawer over Activity is read out once, and so is why it was refused', async ({
  context, page,
}) => {
  let answer = () => {};
  const waits = new Promise<void>((done) => { answer = done; });
  await page.route('**/api/downloads/retry-import', async (route) => {
    await waits;
    await route.fulfill({ status: 500, json: { message: 'beets timed out', code: 500, data: null } });
  });
  (await openTransfers(context, page))(waiting);
  await page.getByRole('button', { name: 'Active transfers drawer' }).click();
  const drawer = page.getByTestId('downloads-drawer-panel');
  await drawer.locator('button[aria-haspopup="menu"]').first().click();
  await page.getByRole('menuitem', { name: /^Import with current tags/ }).click();
  const said = (words: string) => page.locator('[role=status], [aria-live=polite]').filter({ hasText: words });
  await expect(said('Importing…')).toHaveCount(1);
  await expect(drawer.getByRole('status').filter({ hasText: 'Importing…' })).toHaveCount(1);
  answer();
  await expect(said('Importing…')).toHaveCount(0);
  await expect(said('Try again.')).toHaveCount(1);
  await expect(drawer.getByRole('status').filter({ hasText: 'Try again.' })).toHaveCount(1);
});

test('an import that comes back closes its matches and leaves the focus on the button', async ({ context, page }) => {
  const server = await answerMatches(page);
  const send = await openTransfers(context, page);
  send(waiting);
  const card = section(page, 'needs-match');
  await card.getByRole('button', { name: 'Choose match' }).click();
  await card.locator('[role=radiogroup] label').first().click();
  await read(page);
  await card.getByRole('button', { name: 'Import selected edition' }).press('Enter');
  await expect.poll(() => server.sent.length).toBe(1);
  // The connection was lost over what became of it.
  send(waiting);
  await expect(card.getByRole('radiogroup')).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Choose match' })).toBeFocused();
});

for (const width of [390, 1280]) {
  test(`the other ways to import stand as far apart as on the other clients at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 1000 });
    await answerMatches(page);
    (await openTransfers(context, page))(waiting);
    const list = section(page, 'needs-match');
    const card = list.locator('.rounded-\\[12px\\]').first();
    await card.getByRole('button', { name: 'Choose match' }).click();
    await card.getByRole('button', { name: 'Other ways to import' }).click();
    const names = [/^Use a MusicBrainz link/, /^Edit tags/, /^Import tracks separately/];
    const boxes = () => Promise.all(
      [...names.map((name) => card.getByRole('button', { name })), card].map(async (part) => (await part.boundingBox())!),
    );
    const [link, tags, separately, whole] = await boxes();
    const under = (box: { y: number; height: number }) => box.y + box.height;
    expect(tags!.y - under(link!)).toBeCloseTo(4, 0);
    expect(separately!.y - under(tags!)).toBeCloseTo(4, 0);
    // The card has a border of 1 px.
    expect(under(whole!) - 1 - under(separately!)).toBeCloseTo(8, 0);

    await card.getByRole('button', { name: names[0] }).click();
    const field = card.getByRole('textbox', { name: 'MusicBrainz release link or ID' });
    const [row, next] = await boxes();
    const label = (await card.locator('label').filter({ has: page.getByRole('textbox') }).boundingBox())!;
    const send = (await card.getByRole('button', { name: 'Import with this link' }).boundingBox())!;
    expect(label.y - under(row!)).toBeCloseTo(4, 0);
    expect(next!.y - under(send)).toBeCloseTo(16, 0);

    // The border of the field alone says where the keyboard is.
    await field.focus();
    const frame = await field.evaluate((field) => {
      const { boxShadow, outlineStyle, borderTopWidth } = getComputedStyle(field);
      const drawn = boxShadow.replace(/\w+\([^)]*\)/g, '').match(/[1-9]\d*px/g);
      return { drawn, outlineStyle, borderTopWidth };
    });
    expect(frame).toEqual({ drawn: null, outlineStyle: 'none', borderTopWidth: '1px' });
  });

  test(`a song that goes on to its next state moves nothing at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 1000 });
    const send = await openTransfers(context, page);
    const songs = (state: unknown, over: Record<string, unknown> = {}) => album('Night Garden', [
      ['01 Cold Frame', 'ImportSkipped', undecided], ['02 Moth Lantern', state, over], ['03 Wisteria', 'Queued'],
      ['04 Undertow', { Failed: 'timed out' }], ['05 Last Frost', 'Imported', listed],
    ]);
    send(songs('Queued'));
    const card = section(page, 'needs-match').locator('.rounded-\\[12px\\]').first();
    await card.getByRole('button', { expanded: false }).first().click();
    const rows = card.locator('ul li');
    await expect(rows).toHaveCount(5);
    const places = () => rows.evaluateAll((rows) => rows.map((row) => {
      const { top, height } = row.getBoundingClientRect();
      return [top - rows[0]!.getBoundingClientRect().top, height];
    }));
    const before = await places();
    expect(before.map(([, height]) => Math.round(height!))).toEqual([52, 52, 52, 52, 52]);
    for (const [state, over] of [['InProgress', {}], ['Importing', {}], ['Imported', listed]] as const) {
      const old = await rows.nth(1).textContent();
      send(songs(state, over));
      await expect.poll(() => rows.nth(1).textContent()).not.toBe(old);
      expect(await places(), JSON.stringify(state)).toEqual(before);
    }
  });
}

/** Where the button of the card, its choices and the button below them are, from the top of the card. */
function places(card: Locator) {
  return card.evaluate((card) => {
    const top = card.getBoundingClientRect().top;
    const place = (el: Element) => {
      const box = el.getBoundingClientRect();
      return [box.left, box.top - top, box.width, box.height].map((n) => Math.round(n * 2) / 2);
    };
    const buttons = Array.from(card.querySelectorAll('button.font-semibold'));
    return {
      main: place(buttons[0]!),
      choices: Array.from(card.querySelectorAll('[role=radiogroup] label')).map(place),
      send: buttons[1] && place(buttons[1]),
      wide: card.scrollWidth - card.clientWidth,
    };
  });
}

for (const [locale, width] of [['en', 1280], ['de', 320], ['ru', 390]] as const) {
  test.describe(`matches in ${locale}`, () => {
    test.use({ locale });

    test(`nothing in a card moves while its album is matched at ${width} px`, async ({ context, page }) => {
      const words = texts(locale);
      const held: ((status: number, json: unknown) => Promise<void>)[] = [];
      const asked: unknown[] = [];
      for (const path of ['import-choices', 'retry-import']) {
        await page.route(`**/api/downloads/${path}`, (route) => {
          if (path === 'retry-import') asked.push(JSON.parse(route.request().postData() ?? '{}'));
          held.push((status, json) => route.fulfill({ status, json }));
        });
      }
      const answer = async (status: number, json: unknown) => {
        await expect.poll(() => held.length).toBe(1);
        await held.shift()!(status, json);
      };
      await page.setViewportSize({ width, height: 900 });
      const send = await openTransfers(context, page);
      send(album('Night Garden', [['01 Cold Frame', 'ImportSkipped', undecided], ['02 Moth Lantern', 'ImportSkipped', undecided]]));
      const card = section(page, 'needs-match').locator('.rounded-\\[12px\\]').first();
      const button = (key: string) => card.getByRole('button', { name: words[`downloads.${key}`]!, exact: true });

      await expect(button('choose_match')).toBeVisible();
      const closed = await places(card);
      await button('choose_match').click();
      await expect(button('finding_matches')).toBeVisible();
      expect((await places(card)).main).toEqual(closed.main);
      await answer(200, editions);
      await expect(button('hide_matches')).toBeVisible();
      const open = await places(card);
      expect(open.main).toEqual(closed.main);
      expect(open.choices).toHaveLength(2);
      expect(open.wide).toBe(0);

      const choice = card.getByRole('radio').nth(1);
      await card.locator('[role=radiogroup] label').nth(1).click();
      await expect(choice).toBeChecked();
      expect(await places(card)).toEqual(open);
      await read(page);
      await button('picker_import_edition').dblclick();
      await expect(button('importing')).toBeVisible();
      expect(await places(card)).toEqual(open);

      const failure = {
        code: 'import_choice_invalid', stage: 'input', retry: 'needs_decision', message: 'a2 does not fit',
        cause: null, retry_after_seconds: null, user_action: null,
      };
      await answer(409, {
        message: 'error running server function: a2 does not fit', code: 409,
        data: { ServerError: { message: 'a2 does not fit', code: 409, details: failure } },
      });
      // The reason stands below the button that was pressed, and the choice is still there.
      const reason = card.getByText(words['downloads.refused_match']!);
      await expect(reason).toBeVisible();
      await expect(choice).toBeChecked();
      expect(await places(card)).toEqual(open);
      const sendBox = await button('picker_import_edition').boundingBox();
      expect((await reason.boundingBox())!.y).toBeGreaterThanOrEqual(sendBox!.y + sendBox!.height);
      await expect(card.getByText('a2 does not fit')).toHaveCount(0);
      expect(asked).toHaveLength(1);
      expect(JSON.stringify(asked)).toContain('"a2"');
      // It names the import the matches are of, for the server to check.
      expect(JSON.stringify(asked)).toContain('"job":"night-garden"');
    });
  });
}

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
});
