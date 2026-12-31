// What the lists of Activity draw, and what they ask of the server. The updates socket is
// answered here, so every state a download can have stands still.

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { freshSession, performSearch, registerUser, uniqueUser } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';
import { answerUpdates } from '../helpers/updates.js';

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

type Send = ((rows: Row[]) => void) & {
  /** A song that moved to another source. */
  replace: (item: string, entry: Row) => void;
};

/** Opens Activity, or the page at `path`, on a list the test sends and changes. */
async function openTransfers(
  context: BrowserContext,
  page: Page,
  path = '/activity?tab=transfers',
): Promise<Send> {
  const updates = await answerUpdates(page);
  const sent = new Map<string, Row>();
  // The page can connect again at any time, and the server sends the list to every new socket.
  updates.list([]);
  await freshSession(context, page, 'transfers');
  const before = updates.made();
  await page.goto(path);
  await expect.poll(updates.made, { timeout: 30_000 }).toBeGreaterThan(before);
  const send = (rows: Row[]) => {
    for (const row of rows) sent.set(row.item, row);
    updates.keep([...sent.values()]);
    updates.progress(rows);
  };
  return Object.assign(send, {
    replace: (item: string, entry: Row) => {
      sent.delete(item);
      sent.set(entry.item, entry);
      updates.keep([...sent.values()]);
      updates.send({ Replaced: { previous_item: item, entry } });
    },
  });
}

/** The drawer has the same list, closed. */
const section = (page: Page, name: string) => page.getByRole('main').getByTestId(`transfers-${name}`);

const texts = (locale: string, file = 'library'): Record<string, string> =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, `${file}.json`), 'utf8'));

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
              const [from, at] = [await title.boundingBox(), await said.boundingBox()];
              // Neither has a place while the card changes to its other width.
              return from && at && at.x > from.x + from.width - 1 && at.y < from.y + from.height;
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
      left.push(text(song.querySelector('span > span')!).left - box.left);
      const end = song.querySelector('[title]');
      if (end && !song.querySelector('button')) {
        right.push(box.right - text(end).right);
      }
    }
    const hidden = card.scrollWidth - card.clientWidth;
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
  await card.getByRole('button', { name: texts('en')['downloads.picker_other_ways']! }).click();
  const button = card.getByRole('button', { name: texts('en')['downloads.picker_import_singletons']! });
  await expect(button).toBeVisible();
  await read(page);
  // As far down as it goes: what comes under it is behind the player.
  await button.evaluate((button) => button.scrollIntoView({ block: 'end' }));
  // A press right after the button moved does not count.
  await page.waitForTimeout(600);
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
  await expect(reason).toBeHidden();
  await page.getByRole('main').evaluate((main) => {
    for (let box: Element | null = main; box; box = box.parentElement) box.scrollTop = 0;
  });
  await page.getByRole('tab', { name: 'Transfers' }).click();
  await expect(reason).toBeAttached();
  await expect(reason).not.toBeInViewport();
  await expect(page.getByRole('heading', { name: 'Activity', exact: true }).first()).toBeInViewport();
});

test('what is open on Transfers is open after a look at another tab', async ({ context, page }) => {
  await page.route('**/api/downloads/import-choices', (route) =>
    route.fulfill({ json: { kind: 'Album', candidates: [], missing_tags: false } }));
  const send = await openTransfers(context, page);
  send([
    ...album('Night Garden', [['Cold Frame', 'ImportSkipped', undecided], ['Moth Lantern', 'ImportSkipped', undecided]]),
    ...album('Copper Season', [['Brass Orchard', 'InProgress'], ['Kiln Weather', 'Queued']]),
  ]);
  await section(page, 'in-progress').getByRole('button', { expanded: false }).first().click();
  await section(page, 'needs-match').getByRole('button', { name: texts('en')['downloads.choose_match']! }).click();
  const song = section(page, 'in-progress').getByText('Kiln Weather');
  const picker = section(page, 'needs-match').getByRole('button', { name: texts('en')['downloads.hide_matches']! });
  await expect(song).toBeVisible();
  await expect(picker).toBeVisible();
  for (const tab of ['History', 'Imports']) {
    await page.getByRole('tab', { name: tab }).click();
    await expect(song).toBeHidden();
    await page.getByRole('tab', { name: 'Transfers' }).click();
    await expect(song).toBeVisible();
    await expect(picker).toBeVisible();
  }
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
  await section(page, 'in-progress').getByRole('button', { name: /^Cancel album downloads/ }).click();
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

test('an album is stopped with the song that moves to another source meanwhile', async ({ context, page }) => {
  const stops = await holdStops(page);
  const send = await openTransfers(context, page);
  send(album('Night Garden', [['01 Cold Frame', 'InProgress'], ['02 Moth Lantern', 'InProgress'], ['03 Wisteria', 'Queued']]));
  await section(page, 'in-progress').getByRole('button', { name: /^Cancel album downloads/ }).click();
  await expect.poll(() => stops.asked.length).toBe(1);
  send.replace('Night Garden\\02 Moth Lantern.flac', {
    ...album('Night Garden', [['02 Moth Lantern', 'Queued']])[0]!, item: 'other\\02 Moth Lantern.flac', id: 'moved',
  });
  for (let i = 0; i < 3; i++) await stops.answer();
  await expect.poll(() => stops.asked).toEqual([
    'Night Garden\\01 Cold Frame.flac', 'moved', 'Night Garden\\03 Wisteria.flac',
  ]);
  await expect(section(page, 'in-progress')).toBeHidden();
});

test.describe('a song that ends while it is being stopped', () => {
  async function endsMeanwhile(context: BrowserContext, page: Page) {
    const stops = await holdStops(page);
    const send = await openTransfers(context, page);
    send([row('Low Water.flac', 'InProgress')]);
    await section(page, 'in-progress').getByRole('button', { name: /^Cancel download/ }).click();
    await expect.poll(() => stops.asked.length).toBe(1);
    send([row('Low Water.flac', 'Imported', listed)]);
    const ended = section(page, 'completed');
    await expect(ended.getByTitle('In library')).toBeVisible();
    return { stops, send, ended };
  }

  test('is in the library and not cancelled', async ({ context, page }) => {
    const { stops, ended } = await endsMeanwhile(context, page);
    const answered = page.waitForResponse('**/api/downloads/cancel');
    await stops.answer();
    await answered;
    await page.waitForTimeout(500);
    await expect(ended.getByTitle('In library')).toBeVisible();
    await expect(page.getByRole('main').getByText(texts('en')['downloads.state_cancelled']!)).toHaveCount(0);
  });

  test('starts again without the reason of the last time', async ({ context, page }) => {
    const { stops, send } = await endsMeanwhile(context, page);
    const reason = texts('en')['downloads.refused_moved_on']!;
    await stops.answer(409, refusal('unknown_handle', 'Download not found'));
    await expect(page.getByRole('status').getByText(reason)).toBeVisible();
    send([row('Low Water.flac', 'InProgress', { percent: 80 })]);
    await expect(section(page, 'in-progress').getByText('80%')).toBeVisible();
    await expect(page.getByRole('main').getByTestId('transfers-in-progress').getByText(reason)).toHaveCount(0);
  });
});

test('a ring names what it stops', async ({ context, page }) => {
  const send = await openTransfers(context, page);
  send([
    ...album('Copper Season', [['Brass Orchard', 'InProgress'], ['Kiln Weather', 'Queued']]),
    row('Low Water.flac', 'InProgress'),
  ]);
  const card = section(page, 'in-progress');
  await card.getByRole('button', { expanded: false }).first().click();
  const names = [
    'Cancel album downloads: Copper Season', 'Cancel download: Brass Orchard', 'Cancel download: Kiln Weather',
    'Cancel download: Low Water',
  ];
  for (const name of names) await expect(card.getByRole('button', { name, exact: true })).toBeVisible();
});

test('why a song could not be asked for is read on its row, with the words of the server in its details', async ({
  context,
  page,
}) => {
  const track = {
    id: 't1', title: 'Low Water', artist: 'Mira Vale', provider: 'musicbrainz', duration_secs: 214, album_title: 'Harbor',
  };
  await page.route('**/api/metadata/search/unified', (route) =>
    route.fulfill({ json: { query: 'low water', provider: 'musicbrainz', fallback_used: false, tracks: [track] } }));
  await page.route('**/api/acquire-and-play', (route) =>
    route.fulfill({ status: 409, json: refusal('backend_not_configured', 'No download backend is set up') }));
  await freshSession(context, page, 'refused-play');
  await performSearch(page, 'low water');
  await page.getByRole('button', { name: 'Download and play Low Water' }).first().click();
  await page.getByRole('link', { name: /^Activity/ }).first().click();
  const failed = section(page, 'failed');
  const reason = texts('en', 'errors')['errors.code.backend_not_configured']!;
  await expect(failed.getByText(reason, { exact: true })).toBeVisible();
  await expect(page.getByText('No download backend is set up', { exact: true })).toHaveCount(0);
  await failed.getByRole('button', { name: /^Actions for / }).click();
  await page.getByRole('menuitem', { name: 'Details' }).click();
  const details = page.getByRole('dialog');
  await expect(details.getByText(reason, { exact: true })).toBeVisible();
  await expect(details.getByText('No download backend is set up', { exact: true })).toBeVisible();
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
  const taken = page.waitForResponse('**/api/downloads/retry-import');
  await card.getByRole('button', { name: 'Import selected edition' }).press('Enter');
  await (await taken).finished();
  expect(server.sent.length).toBe(1);
  await page.waitForTimeout(100);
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
    await card.getByRole('button', { name: new RegExp(`^${texts('de')['downloads.cancel_download']!}`) }).click();
    await stops.answer(409, refusal('unknown_handle', 'Download not found'));
    await expect(card.getByText(texts('de')['downloads.refused_moved_on']!)).toBeVisible();
    await expect(page.getByText('Download not found')).toHaveCount(0);
  });

  test('a song says where it is in Search on a phone by its sign alone, its name has the room and nothing moves', async ({
    context,
    page,
  }) => {
    await page.setViewportSize({ width: 320, height: 640 });
    const say = texts('de');
    const asked: string[] = [];
    page.on('request', (request) => {
      if (/\/api\/(acquire-and-play|auto-download)/.test(request.url())) asked.push(request.url());
    });
    const send = await openTransfers(context, page, '/search');
    const over = { batch_label: 'Static Harbor - Glass Atlas' };
    const songs = (first: unknown, more: object = {}) => album('Glass Atlas', [
      ['01 - Northern Line', first, { ...more, ...over }],
      ['02 - Paper Lanterns', 'Imported', { ...listed, ...over }],
    ]);
    const main = page.getByRole('main');
    const rowOf = async (words: string) => {
      await page.locator('#search-query').fill(words);
      await page.keyboard.press('Enter');
      const found = main.getByRole('listitem').filter({ has: page.getByText(words, { exact: true }) }).first();
      await expect(found).toBeVisible({ timeout: 45_000 });
      return found;
    };
    send(songs('InProgress'));
    const song = await rowOf('Northern Line');
    const name = song.getByText('Northern Line', { exact: true });
    const coming = song.locator('button[aria-busy=true]');
    await expect(coming).toBeVisible();
    const before = [await name.boundingBox(), await coming.boundingBox()];
    send(songs('Imported', missed()));
    const signOf = (title: string) => page.getByRole('button', { name: `${say['search.view_transfer']!}: ${title}` });
    const sign = song.locator(signOf('Northern Line'));
    await expect(sign).toBeVisible();
    expect([await name.boundingBox(), await sign.boundingBox()]).toEqual(before);
    expect(before[0]!.width).toBeGreaterThan(80);

    for (const width of [320, 390, 639, 640]) {
      await page.setViewportSize({ width, height: 640 });
      await expect(sign.locator('svg')).toBeVisible();
      await expect(sign).toHaveText('');
      expect((await sign.boundingBox())!.width, `${width}`).toBe(44);
      const words = song.getByText(say['activity.badge_attention']!, { exact: true });
      await expect(words).toBeVisible();
      // Not cut off by the end of its line.
      expect(await words.evaluate((el) =>
        el.getBoundingClientRect().right <= el.parentElement!.getBoundingClientRect().right), `${width}`).toBe(true);
    }
    await page.setViewportSize({ width: 320, height: 640 });
    // The reason stands behind the dots, in the words of Transfers.
    await song.locator('button[aria-haspopup="menu"]').click();
    await expect(song.getByText(say['downloads.song_not_listed_hint']!)).toBeVisible();
    await page.keyboard.press('Escape');
    await sign.click();
    const drawer = page.getByTestId('downloads-drawer-panel');
    await expect(drawer.getByText(say['downloads.song_not_listed_hint']!)).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(drawer).toBeHidden();

    // Its album misses a song, so it leads there as well.
    const record = await rowOf('Glass Atlas');
    await expect(record.locator(signOf('Glass Atlas'))).toBeVisible();
    expect((await record.getByText('Glass Atlas', { exact: true }).boundingBox())!.width).toBeGreaterThan(40);
    expect(asked).toEqual([]);
  });

  test('a refused deletion is told in the language of the listener', async ({ context, page }) => {
    const say = (key: string) => texts('de')[key]!;
    await page.route('**/api/downloads/discard-preview', (route) =>
      route.fulfill({ json: { scope: 's1', items: ['Low Water.flac'], files: ['Low Water.flac'] } }));
    await page.route('**/api/downloads/discard-files', (route) =>
      route.fulfill({ status: 400, json: { message: 'no', code: 400, data: { ServerError: { message: 'no', code: 400 } } } }));
    const send = await openTransfers(context, page);
    send([row('Low Water.flac', 'ImportSkipped', undecided)]);
    await section(page, 'needs-match').getByRole('button', { name: /^Aktionen/ }).click();
    await page.getByRole('menuitem', { name: say('downloads.discard_files') }).click();
    const review = page.getByRole('dialog').filter({ has: page.getByRole('heading', { level: 2 }) });
    await expect(review.getByText('Low Water.flac', { exact: true })).toBeVisible();
    // The press that opened the review can be a double one, so the first moment takes none.
    await page.waitForTimeout(600);
    await review.getByRole('button').last().click();
    const reason = texts('de', 'errors')['errors.server_status']!.replace('{code}', '400');
    await expect(review.getByText(reason)).toBeVisible();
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
    // Open matches say themselves that they are imported, and can be hidden meanwhile.
    await expect(card.getByRole('button', { name: texts('de')['downloads.importing']!, exact: true })).toBeVisible();
    expect(await says('downloads.hide_matches')).toEqual(rest);
    await page.waitForTimeout(600);
    await card.getByRole('button', { name: texts('de')['downloads.hide_matches']!, exact: true }).click();
    expect(await says('downloads.importing')).toEqual(rest);
  });
});

const windows = [
  ['en', 320, 800], ['en', 390, 800], ['en', 1280, 800],
  ['de', 320, 800], ['de', 390, 800], ['de', 1280, 800], ['ru', 320, 640],
  // A phone on its side.
  ['en', 844, 390], ['de', 568, 320], ['ru', 568, 320],
] as const;
for (const [locale, width, height] of windows) {
  test.describe(`the review of a deletion, ${locale}, ${width} x ${height} px`, () => {
    test.use({ locale, viewport: { width, height } });

    const files = (count: number) => ({
      json: { scope: `s${count}`, items: ['Low Water.flac'], files: Array.from({ length: count }, (_, i) => `${i + 1} Low Water.flac`) },
    });
    const refused = (status: number) => ({ status, json: { message: 'no', code: status, data: { ServerError: { message: 'no', code: status } } } });
    const says = texts(locale);

    /** Where a red button that takes the place comes up. */
    const lowRight = (place: string): [number, number] => {
      const [x, y, w, h] = place.split(' ').map(Number) as [number, number, number, number];
      return [x + w * 0.75, y + h * 0.95];
    };

    // The app takes the second press of a double one for no other.
    const afterADoublePress = 600;

    /** Opens the review, whose answers the test gives. A deletion is only noted. */
    async function openReview(context: BrowserContext, page: Page) {
      const answers: ((answer: object) => Promise<void>)[] = [];
      const deleted: string[] = [];
      let reply: object | null = { json: { Discarded: { items: ['Low Water.flac'], deleted: 1, left: [] } } };
      await page.route('**/api/downloads/discard-preview', (route) => {
        answers.push((answer) => route.fulfill(answer));
      });
      await page.route('**/api/downloads/discard-files', async (route) => {
        deleted.push(JSON.parse(route.request().postData() ?? '{}').scope);
        if (reply) await route.fulfill(reply);
      });
      const send = await openTransfers(context, page);
      let opened = 0;
      const dialog = page.getByRole('dialog').filter({ has: page.getByRole('heading', { level: 2 }) });
      const keep = dialog.locator('button[autofocus]');
      return {
        dialog,
        keep,
        footer: keep.locator('xpath=..').getByRole('button'),
        confirm: dialog.getByRole('button').last(),
        press: (place: string) => page.mouse.click(...lowRight(place)),
        discard: async () => {
          await page.waitForTimeout(afterADoublePress);
          await dialog.getByRole('button').last().click();
        },
        /** The answer to a deletion. None comes while it is null. */
        replyToDeletion: (answer: object | null) => { reply = answer; },
        open: async () => {
          // A download that was deleted or is gone does not come back.
          const title = `Low Water ${'ABCDEFGHIJ'[opened++]}`;
          send([row(`${title}.flac`, 'ImportSkipped', undecided)]);
          await section(page, 'needs-match').locator(`button[aria-haspopup="menu"][aria-label*="${title}"]`).click();
          await page.getByRole('menuitem', { name: says['downloads.discard_files']! }).click();
          await expect(keep).toHaveAccessibleName(says['downloads.discard_keep']!);
        },
        answer: async (answer: object) => {
          await expect.poll(() => answers.length).toBeGreaterThan(0);
          await answers.shift()!(answer);
          await expect(dialog.getByText(says['downloads.discard_checking']!)).toHaveCount(0);
        },
        place: async (button = keep) => {
          const box = (await button.boundingBox())!;
          return [box.x, box.y, box.width, box.height].map((n) => Math.round(n * 10) / 10).join(' ');
        },
        /** What became of the files and the review since the last time it was asked. */
        outcome: async () => {
          const closed = await dialog.waitFor({ state: 'detached', timeout: 500 }).then(() => true, () => false);
          if (deleted.splice(0).length > 0) return 'deleted';
          return closed ? 'kept' : 'nothing';
        },
        leave: async () => {
          if (await dialog.count()) await page.keyboard.press('Escape');
          await expect(dialog).toHaveCount(0);
        },
      };
    }

    test('Keep files stands still, and a press on it deletes nothing', async ({ context, page }) => {
      const review = await openReview(context, page);
      const seen: Record<string, string> = {};
      let checking = '';
      const answers = {
        'no file': files(0), '1 file': files(1), '4 files': files(4), '120 files': files(120),
        refused: refused(502),
      };
      for (const [name, answer] of Object.entries(answers)) {
        await review.open();
        checking = await review.place();
        await review.answer(answer);
        if (name.includes('file')) await expect(review.confirm).toBeInViewport({ ratio: 1 });
        if (name === '120 files') {
          const last = review.dialog.getByText('120 Low Water.flac');
          await last.scrollIntoViewIfNeeded();
          await expect(last).toBeInViewport();
        }
        const place = await review.place();
        await review.press(checking);
        seen[name] = `${place}, ${await review.outcome()}`;
        await review.leave();
      }
      expect(seen).toEqual(Object.fromEntries(Object.keys(answers).map((name) => [name, `${checking}, kept`])));

      const pressedTwice: Record<string, string> = {};
      for (const count of [0, 1, 4]) {
        await review.open();
        await page.mouse.move(...lowRight(checking));
        // The answer comes while the button is held.
        await page.mouse.down();
        await review.answer(files(count));
        await page.mouse.up();
        pressedTwice[count] = await review.outcome();
        if (await review.dialog.count()) {
          await review.press(checking);
          pressedTwice[count] = await review.outcome();
        }
        await review.leave();
      }
      expect(pressedTwice).toEqual({ 0: 'kept', 1: 'kept', 4: 'kept' });
    });

    test('Check again, pressed twice, deletes nothing, and Keep files stands still', async ({ context, page }) => {
      const review = await openReview(context, page);
      const again = review.dialog.getByRole('button', { name: says['downloads.discard_check_again']! });
      const places: Record<string, string> = {};
      const secondPress: Record<string, string> = {};
      let checking = '';
      for (const cause of ['refused', 'no answer']) {
        for (const count of [0, 1, 4]) {
          await review.open();
          checking = await review.place();
          if (cause === 'refused') {
            await review.answer(refused(502));
          } else {
            await review.answer(files(1));
            review.replyToDeletion({ status: 502, body: 'Bad Gateway' });
            await review.discard();
            await expect(review.dialog.getByText(says['downloads.discard_unconfirmed']!)).toBeVisible();
            expect(await review.outcome()).toBe('deleted');
          }
          places[cause] = await review.place();
          await again.scrollIntoViewIfNeeded();
          const at = await review.place(again);
          await review.press(at);
          await expect(review.dialog.getByText(says['downloads.discard_checking']!)).toBeVisible();
          places['checking again'] = await review.place();
          await review.answer(files(count));
          await review.press(at);
          secondPress[`${cause}, ${count}`] = await review.outcome();
          await review.leave();
        }
      }
      expect(secondPress).toEqual(Object.fromEntries(Object.keys(secondPress).map((name) => [name, 'nothing'])));

      await review.open();
      await review.answer(files(1));
      review.replyToDeletion({ json: { Changed: files(4).json } });
      await review.discard();
      await expect(review.dialog.getByText(says['downloads.discard_changed']!)).toBeVisible();
      places['changed files'] = await review.place();
      // Nothing is red until the files of now were read.
      await expect(review.footer).toHaveCount(1);
      expect(await review.outcome()).toBe('deleted');
      await again.click();
      await review.answer(files(4));
      await expect(review.dialog.getByText('4 Low Water.flac')).toBeAttached();
      await expect(review.footer).toHaveCount(2);
      review.replyToDeletion(null);
      await review.discard();
      await expect(review.confirm).toBeDisabled();
      places['deleting'] = await review.place();
      expect(places).toEqual(Object.fromEntries(Object.keys(places).map((name) => [name, checking])));
    });

    test('Close stands on the line of the red button and takes no double press', async ({ context, page }) => {
      const review = await openReview(context, page);
      const gone = { ServerError: { message: 'no', code: 409, details: { kept: 'Gone' } } };
      const answers: Record<string, object> = {
        left: files(4), gone: { status: 409, json: { message: 'no', code: 409, data: gone } }, unsupported: refused(404),
      };
      const box = async (button: Locator) => (await button.boundingBox())!;
      let line = 0;
      for (const [name, answer] of Object.entries(answers)) {
        review.replyToDeletion({ json: { Discarded: { items: ['Low Water.flac'], deleted: 1, left: ['2 Low Water.flac'] } } });
        await review.open();
        await review.answer(answer);
        if (name === 'left') {
          const red = await box(review.confirm);
          line = red.y;
          await review.discard();
          await expect(review.keep).toHaveAccessibleName(says['modal.close']!);
          // A second press on the red button closes nothing: what is left was not read yet.
          await page.mouse.click(red.x + red.width / 2, red.y + red.height / 2);
          expect(await review.outcome()).toBe('deleted');
          await expect(review.dialog).toHaveCount(1);
          const close = await box(review.keep);
          expect(Math.abs(close.x + close.width - red.x - red.width)).toBeLessThanOrEqual(0.5);
        }
        await expect(review.keep).toHaveAccessibleName(says['modal.close']!);
        await expect(review.footer).toHaveCount(1);
        const close = await box(review.keep);
        const row = await box(review.keep.locator('xpath=..'));
        expect(Math.abs(close.x + close.width - row.x - row.width), name).toBeLessThanOrEqual(0.5);
        if (width < 640) expect(Math.abs(close.width - row.width), name).toBeLessThanOrEqual(0.5);
        expect(Math.abs(close.y - line), name).toBeLessThanOrEqual(0.5);
        await page.waitForTimeout(afterADoublePress);
        await page.mouse.click(close.x + close.width / 2, close.y + close.height / 2);
        expect(await review.outcome(), name).toBe('kept');
      }
    });
  });
}

for (const [width, height] of [[390, 800], [768, 1024]] as const) {
  test(`a double press on the entry that opens the review deletes nothing, ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    const start = new Date('2026-06-01T12:00:00Z').getTime();
    await page.clock.setFixedTime(start);
    const deleted: string[] = [];
    await page.route('**/api/downloads/discard-preview', (route) =>
      route.fulfill({ json: { scope: 's1', items: ['x'], files: ['01 Low Water.flac'] } }));
    await page.route('**/api/downloads/discard-files', (route) => {
      deleted.push(route.request().postData() ?? '');
      return route.fulfill({ json: { Discarded: { items: ['x'], deleted: 1, left: [] } } });
    });
    const send = await openTransfers(context, page);
    send(Array.from({ length: 16 }, (_, i) => row(`Low Water ${i + 10}.flac`, 'ImportSkipped', undecided)));
    const card = section(page, 'needs-match').getByRole('group', { name: 'Low Water 18', exact: true });
    const entry = page.getByRole('menuitem', { name: texts('en')['downloads.discard_files']! });
    const red = page.getByRole('dialog').getByRole('button', { name: 'Delete 1 file', exact: true });
    const middle = async (of: Locator) => {
      const { x, y, width, height } = (await of.boundingBox())!;
      return { left: x, right: x + width, y: y + height / 2, height };
    };
    const openMenu = async () => {
      await card.getByRole('button', { name: /^Actions for / }).click();
      await expect(entry).toBeVisible();
    };

    // Moves the list until the entry lies where the red button comes up.
    await card.scrollIntoViewIfNeeded();
    await openMenu();
    await entry.click();
    const place = await middle(red);
    await page.keyboard.press('Escape');
    await openMenu();
    const by = (await middle(entry)).y - place.y;
    await page.keyboard.press('Escape');
    await card.evaluate((card, by) => {
      let box = card.parentElement!;
      while (box.scrollHeight <= box.clientHeight || getComputedStyle(box).overflowY === 'visible') box = box.parentElement!;
      box.scrollTop += by;
    }, by);
    await openMenu();
    const over = await middle(entry);
    expect(Math.abs(over.y - place.y)).toBeLessThan(over.height / 2 - 2);
    const x = Math.min(over.right, place.right) - 12;
    expect(x).toBeGreaterThan(Math.max(over.left, place.left));

    await page.clock.setFixedTime(start + 60_000);
    await page.mouse.click(x, place.y);
    await expect(red).toBeVisible();
    await page.clock.setFixedTime(start + 60_100);
    await page.mouse.click(x, place.y);
    await expect(red).toBeEnabled();
    expect(deleted).toEqual([]);

    await page.clock.setFixedTime(start + 60_800);
    await page.mouse.click(x, place.y);
    await expect.poll(() => deleted.length).toBe(1);
  });
}

test('Enter pressed twice on the entry that opens the review keeps the files', async ({ context, page }) => {
  const deleted: string[] = [];
  await page.route('**/api/downloads/discard-preview', (route) =>
    route.fulfill({ json: { scope: 's1', items: ['x'], files: ['01 Low Water.flac'] } }));
  await page.route('**/api/downloads/discard-files', (route) => {
    deleted.push(route.request().postData() ?? '');
    return route.fulfill({ json: { Discarded: { items: ['x'], deleted: 1, left: [] } } });
  });
  (await openTransfers(context, page))([row('Low Water.flac', 'ImportSkipped', undecided)]);
  await section(page, 'needs-match').getByRole('button', { name: /^Actions for / }).click();
  await page.getByRole('menuitem', { name: texts('en')['downloads.discard_files']! }).focus();
  await page.keyboard.press('Enter');
  const review = page.getByRole('dialog').filter({ has: page.getByRole('heading', { level: 2 }) });
  await expect(review.getByRole('button', { name: 'Keep files', exact: true })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(review).toHaveCount(0);
  expect(deleted).toEqual([]);
});

for (const width of [390, 1280]) {
  test.describe(`what lies over the list goes with its tab, ${width} px`, () => {
    test.use({ viewport: { width, height: 800 }, actionTimeout: 10_000 });
    const says = texts('en');
    // Activity has its number in the name, before or after it.
    const link = (page: Page, name: string) => page.getByRole('link', { name: new RegExp(`\\b${name}\\b`) }).first();
    const dots = (page: Page) => section(page, 'needs-match').getByRole('button', { name: /^Actions for / });

    /** Opens the menu of a song on Transfers, with the page of `path` before it. */
    async function openMenu(context: BrowserContext, page: Page, path = '/activity?tab=imports'): Promise<void> {
      (await openTransfers(context, page, path))([row('Low Water.flac', 'ImportSkipped', undecided)]);
      await link(page, 'Activity').click();
      await dots(page).click();
      await expect(page.getByRole('menuitem').first()).toBeFocused();
    }

    async function openReview(page: Page): Promise<Locator> {
      await page.route('**/api/downloads/discard-preview', (route) =>
        route.fulfill({ json: { scope: 's1', items: ['Low Water.flac'], files: ['01.flac', '02.flac'] } }));
      await page.getByRole('menuitem', { name: says['downloads.discard_files']! }).click();
      const red = page.getByRole('dialog').getByRole('button', { name: 'Delete 2 files', exact: true });
      await expect(red).toBeVisible();
      return red;
    }

    /** Back, and what was open is not there any more, also not once the list is seen again. */
    async function goBackAndOn(page: Page): Promise<void> {
      const imports = page.getByRole('tab', { name: 'Imports' });
      await page.goBack();
      await expect(imports).toHaveAttribute('aria-selected', 'true');
      await expect(page.locator('dialog')).toHaveCount(0);
      await page.goForward();
      await expect(dots(page)).toHaveAttribute('aria-expanded', 'false');
      await expect(page.locator('dialog')).toHaveCount(0);
      await page.goBack();
      await expect(imports).toHaveAttribute('aria-selected', 'true');
    }

    async function pressLibrary(page: Page): Promise<void> {
      await link(page, 'Library').click();
      await expect(page).toHaveURL(/\/library/);
    }

    test('the menu of a row', async ({ context, page }) => {
      await openMenu(context, page);
      await goBackAndOn(page);
      await pressLibrary(page);
    });

    test('the details of a download', async ({ context, page }) => {
      await openMenu(context, page);
      await page.getByRole('menuitem', { name: says['downloads.diag_details']! }).click();
      await expect(page.getByRole('dialog').getByRole('heading', { name: 'Low Water' })).toBeVisible();
      await goBackAndOn(page);
      await pressLibrary(page);
    });

    test('the review of a deletion, which deletes nothing', async ({ context, page }) => {
      const deleted: string[] = [];
      page.on('request', (request) => {
        if (request.url().endsWith('/api/downloads/discard-files')) deleted.push(request.url());
      });
      await openMenu(context, page);
      await openReview(page);
      await goBackAndOn(page);
      await pressLibrary(page);
      expect(deleted).toEqual([]);
    });

    for (const [name, path] of [['another tab', '/activity?tab=imports'], ['another page', '/library']] as const) {
      for (const [outcome, left, told] of [
        ['done', [], 'Deleted 2 downloaded files'], ['done in part', ['02.flac'], '1 file could not be deleted'],
      ] as const) {
        test(`a deletion goes on behind ${name}, and it is said that it is ${outcome}`, async ({ context, page }) => {
          const held: (() => Promise<void>)[] = [];
          await page.route('**/api/downloads/discard-files', (route) => {
            held.push(() => route.fulfill({
              json: { Discarded: { items: ['Low Water.flac'], deleted: 2 - left.length, left } },
            }));
          });
          await openMenu(context, page, path);
          const red = await openReview(page);
          await page.waitForTimeout(600);
          await red.click();
          await expect.poll(() => held.length).toBe(1);
          await page.goBack();
          await expect(page.locator('dialog')).toHaveCount(0);
          await pressLibrary(page);
          await held[0]!();
          await expect(page.getByRole('status').getByText(told)).toBeVisible();
          // The list has heard it too.
          await link(page, 'Activity').click();
          await expect(page.getByRole('main').getByText('Low Water')).toHaveCount(0);
          expect(held.length).toBe(1);
        });
      }
    }
  });
}

test.describe('an answer that comes after signing out', () => {
  const say = (key: string) => texts('en')[key]!;

  /** On the page that is there. One that has stopped takes no sign-in. */
  async function signInAgain(context: BrowserContext, page: Page): Promise<void> {
    const user = uniqueUser('again');
    await registerUser(context.request, user);
    await expect(page).toHaveURL(/\/login$/);
    await page.getByPlaceholder('Enter username').fill(user.username);
    await page.getByPlaceholder('Enter password').fill(user.password);
    await page.getByRole('button', { name: 'Sign in', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Open Command Palette' })).toBeVisible();
  }

  test('one can sign in again when the session ended while an album was stopped', async ({ context, page }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    (await openTransfers(context, page))(album('Paper Lanterns', [
      ['Ember Road', 'InProgress'], ['Glass Orchard', 'InProgress'],
    ]));
    const stop = section(page, 'in-progress').getByRole('button', { name: say('downloads.cancel_album') });
    await expect(stop).toBeVisible();
    const refused: number[] = [];
    page.on('response', (response) => {
      if (response.url().endsWith('/api/downloads/cancel')) refused.push(response.status());
    });
    expect((await context.request.post('/api/auth/logout')).ok()).toBeTruthy();
    await stop.click();
    await expect.poll(() => refused).toEqual([401, 401]);
    await signInAgain(context, page);
    expect(errors).toEqual([]);
  });

  for (const [name, entry] of [['trying again', null], ['an import with current tags', 'downloads.current_tags']] as const) {
    test(`one can sign in again when ${name} is refused after signing out`, async ({ context, page }) => {
      const errors: string[] = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      const held: (() => Promise<void>)[] = [];
      await page.route('**/api/downloads/retry-import', (route) => {
        held.push(() => route.fulfill({ status: 409, json: refusal('internal', 'no') }));
      });
      (await openTransfers(context, page))([row('Quiet Antenna.flac', { Failed: 'beets' }, { ...undecided, skip: null })]);
      const failed = section(page, 'failed');
      if (entry) {
        await failed.getByRole('button', { name: /^Actions for / }).click();
        await page.getByRole('menuitem', { name: say(entry) }).click();
      } else {
        await failed.getByRole('button', { name: say('downloads.try_again') }).click();
      }
      await expect.poll(() => held.length).toBe(1);
      await page.getByRole('button', { name: 'Sign out' }).first().click();
      await expect(page).toHaveURL(/\/login$/);
      await held[0]!();
      await signInAgain(context, page);
      expect(errors).toEqual([]);
    });
  }
});

test.describe('a library import that is refused', () => {
  const say = (key: string, file?: string) => texts('en', file)[key]!;
  const refused = say('errors.try_again', 'errors');
  const notice = say('activity.err_start_import').replace('{err}', refused);
  const preview = {
    source_path: '/music', target_path: '/music', in_place: true, total_units: 1, album_units: 1, singleton_units: 0,
    total_files: 9, already_indexed_files: 0, sample_units: [],
  };

  /** Starts an import from Activity, whose answer the test gives, after a look at `before`. */
  async function start(context: BrowserContext, page: Page, before: 'Library' | 'History') {
    const held: (() => Promise<void>)[] = [];
    await page.route('**/api/library-import/scan', (route) => route.fulfill({ json: preview }));
    await page.route('**/api/library-import/start', (route) => {
      held.push(() => route.fulfill({ status: 500, json: { message: 'no', code: 500, data: { ServerError: { message: 'no', code: 500 } } } }));
    });
    await freshSession(context, page, 'transfers');
    await page.goto('/activity');
    if (before === 'History') await page.getByRole('tab', { name: 'History' }).click();
    else await page.getByRole('link', { name: 'Library', exact: true }).first().click();
    await page.getByRole('link', { name: /\bActivity\b/ }).first().click();
    await page.getByRole('tab', { name: 'Imports' }).click();
    const open = () => page.getByRole('main').getByRole('button', { name: say('activity.new_import'), exact: true }).click();
    await open();
    await page.getByRole('dialog').getByRole('button', { name: say('settings.import.start_import', 'settings') }).click();
    await expect.poll(() => held.length).toBe(1);
    return { open, refuse: held[0]! };
  }

  test('says so in its window', async ({ context, page }) => {
    const { refuse } = await start(context, page, 'History');
    await refuse();
    await expect(page.getByRole('dialog').getByText(refused, { exact: true })).toBeVisible();
    await expect(page.getByText(notice)).toHaveCount(0);
  });

  test('says so in a notice after Back closed its window, and not in a new one', async ({ context, page }) => {
    const { open, refuse } = await start(context, page, 'History');
    await page.goBack();
    await expect(page.getByRole('tab', { name: 'History' })).toHaveAttribute('aria-selected', 'true');
    await expect(page.locator('dialog')).toHaveCount(0);
    await page.goForward();
    await open();
    const begin = page.getByRole('dialog').getByRole('button', { name: say('settings.import.start_import', 'settings') });
    await expect(begin).toBeEnabled();
    await refuse();
    await expect(page.getByText(notice)).toBeVisible();
    await expect(page.getByRole('dialog').getByText(refused, { exact: true })).toHaveCount(0);
    await expect(begin).toBeEnabled();
  });

  test('says so in a notice after its page was left', async ({ context, page }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    const { refuse } = await start(context, page, 'Library');
    await page.goBack();
    await expect(page.getByRole('main').getByRole('tab', { name: 'Imports' })).toHaveCount(0);
    await refuse();
    await expect(page.getByText(notice)).toBeVisible();
    expect(errors).toEqual([]);
  });
});

test.describe('the songs of a playlist on Imports', () => {
  const say = (key: string) => texts('en')[key]!;
  const song = (state: string, over = {}) => ({
    job_id: 'j1', batch_id: 'b', artist: 'Mira Vale', title: 'Low Water', state, ...over,
  });
  const asSong = (page: Page) => page.getByRole('main').getByRole('group', { name: 'Low Water', exact: true });

  /** Opens Imports with this song. The answers to `path` wait until they are given. */
  async function openImports(context: BrowserContext, page: Page, first: object, path: string) {
    const asked: string[] = [];
    const held: ((answer: object) => Promise<void>)[] = [];
    const list = { songs: [first], delay: 0 };
    await page.route('**/api/playlists/import/jobs', async (route) => {
      const json = list.songs;
      await page.waitForTimeout(list.delay);
      await route.fulfill({ json });
    });
    await page.route('**/api/playlists/import/jobs/choices', (route) => route.fulfill({
      json: {
        kind: 'Track', missing_tags: false,
        candidates: [{
          data_source: 'MusicBrainz', id: 'm1', artist: 'Mira Vale', title: 'Low Water', album: 'Harbor', year: 2019,
          country: null, per_mille: 910, tracks: null, differs: [],
        }],
      },
    }));
    await page.route(`**/api/playlists/import/jobs/${path}`, (route) => {
      asked.push(route.request().postData() ?? '');
      held.push((answer) => route.fulfill(answer));
    });
    await freshSession(context, page, 'transfers');
    await page.goto('/activity?tab=imports');
    await expect(asSong(page)).toBeVisible({ timeout: 30_000 });
    return {
      asked,
      list,
      answer: async (answer: object) => {
        await expect.poll(() => held.length).toBeGreaterThan(0);
        await held.shift()!(answer);
      },
    };
  }

  const press = async (page: Page, name: string) => asSong(page).getByRole('button', { name }).first().click();
  const pick = async (page: Page, entry: string) => {
    await asSong(page).getByRole('button', { name: /^Actions for / }).click();
    await page.getByRole('menuitem', { name: entry }).click();
  };
  const sources = [
    { candidate_index: 0, source: 'peer', label: 'Low Water.flac', quality: 'FLAC', is_lossy: false },
  ];
  const requests: [string, object, string, unknown, (page: Page) => Promise<void>][] = [
    ['an import with current tags', song('needs_decision'), 'decide', 'Importing',
      (page) => pick(page, say('downloads.current_tags'))],
    ['matching again', song('needs_decision'), 'decide', 'Importing', (page) => pick(page, say('downloads.match_again'))],
    ['a match', song('needs_decision'), 'decide', 'Importing', async (page) => {
      await press(page, say('downloads.choose_match'));
      await asSong(page).getByRole('radio', { name: /Harbor/ }).check({ force: true });
      // The matches just opened. A press right after does not count.
      await page.waitForTimeout(600);
      await press(page, say('downloads.picker_import_song'));
    }],
    ['a source', song('needs_source_choice', { candidates: sources }), 'resolve', null, async (page) => {
      await press(page, say('downloads.pick_source'));
      await press(page, 'peer');
    }],
    ['skipping', song('needs_source_choice', { candidates: sources }), 'resolve', null, async (page) => {
      await press(page, say('downloads.pick_source'));
      await press(page, say('activity.skip'));
    }],
    ['trying again', song('failed'), 'retry', null, (page) => press(page, say('downloads.try_again'))],
  ];
  for (const [name, first, path, accepted, ask] of requests) {
    test(`the website goes on when ${name} is answered after the page was left`, async ({ context, page }) => {
      const errors: string[] = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      const server = await openImports(context, page, first, path);
      for (const refused of [false, true]) {
        await ask(page);
        await expect.poll(() => server.asked.length).toBe(refused ? 2 : 1);
        await page.getByRole('link', { name: 'Library', exact: true }).first().click();
        await expect(asSong(page)).toHaveCount(0);
        await server.answer(refused ? { status: 409, json: refusal('internal', 'no') } : { json: accepted });
        if (refused) await expect(page.getByRole('status').getByText(texts('en', 'errors')['errors.try_again']!)).toBeVisible();

        await page.getByRole('button', { name: 'Active transfers drawer' }).click();
        const drawer = page.getByTestId('downloads-drawer-panel');
        await expect(drawer.getByRole('heading', { name: 'Transfers' })).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(drawer).toBeHidden();
        await page.getByRole('link', { name: 'Search', exact: true }).first().click();
        await expect(page.getByRole('main').getByRole('searchbox').first()).toBeVisible();
        expect(errors).toEqual([]);
        await page.goBack();
        await page.goBack();
        await expect(asSong(page)).toBeVisible();
      }
    });
  }

  test('the details of a song go with Imports', async ({ context, page }) => {
    await openImports(context, page, song('failed', { error: 'raw words' }), 'retry');
    await page.getByRole('tab', { name: 'History' }).click();
    await page.getByRole('link', { name: /\bActivity\b/ }).first().click();
    await page.getByRole('tab', { name: 'Imports' }).click();
    await pick(page, say('downloads.diag_details'));
    const details = page.getByRole('dialog');
    await expect(details.getByText('raw words')).toBeVisible();
    await expect(details.getByText(say('downloads.problem_download_failed'), { exact: true })).toBeVisible();
    await page.goBack();
    await expect(page.getByRole('tab', { name: 'History' })).toHaveAttribute('aria-selected', 'true');
    await expect(page.locator('dialog')).toHaveCount(0);
  });

  test('a reason stays while other downloads move on', async ({ context, page }) => {
    await page.route('**/api/playlists/import/jobs', (route) => route.fulfill({ json: [song('needs_decision')] }));
    await page.route('**/api/playlists/import/jobs/decide', (route) =>
      route.fulfill({ status: 409, json: refusal('import_choice_invalid', 'candidate a1 does not fit') }));
    const send = await openTransfers(context, page, '/activity?tab=imports');
    send([row('Amber.flac', 'InProgress')]);
    await pick(page, say('downloads.current_tags'));
    const reason = page.getByRole('main').getByText(say('downloads.refused_match'));
    await expect(reason).toBeVisible();
    for (const percent of [60, 70]) {
      send([row('Amber.flac', 'InProgress', { percent })]);
      await expect(page.getByRole('tab', { name: 'Transfers' })).toContainText('1');
      await page.waitForTimeout(200);
      await expect(reason).toBeVisible();
    }
  });

  test('a song that was asked for waits until its new state is there, also when the page is opened again', async ({
    context,
    page,
  }) => {
    const server = await openImports(context, page, song('failed'), 'retry');
    const button = asSong(page).getByRole('button', { name: say('downloads.try_again') });
    const press = () => button.click({ force: true, timeout: 1000 }).catch(() => {});
    // A row that has just come takes no press at first.
    await button.click();
    await expect(button).toHaveAttribute('aria-disabled', 'true');
    await page.getByRole('link', { name: 'Library', exact: true }).first().click();
    await expect(asSong(page)).toHaveCount(0);
    await page.goBack();
    await expect(button).toHaveAttribute('aria-disabled', 'true');
    await press();

    server.list.songs = [song('queued')];
    server.list.delay = 800;
    await server.answer({ json: null });
    for (let i = 0; i < 4; i++) await press();
    await expect(page.getByRole('main').getByTestId('transfers-in-progress')).toBeVisible();
    expect(server.asked.length).toBe(1);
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
  await read(page);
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
          // The menu stays where it opened, its dots go with their row.
          const layer = menu.parentElement!;
          const dots = layer.parentElement!.querySelector('[aria-haspopup=menu]')!;
          const top = dots.getBoundingClientRect().top;
          const seen: { hit?: string } = {};
          const look = () => {
            if (dots.isConnected && dots.getBoundingClientRect().top === top) {
              requestAnimationFrame(look);
              return;
            }
            const buttons = menu.closest('[data-testid=transfers-failed]')!.querySelectorAll('[data-testid=transfer-row] button');
            const free = Array.from(buttons, middle).find((at) => !isCovered(at))!;
            const hit = document.elementFromPoint(...(place === 'entry' ? middle(entry) : free)) as HTMLElement;
            seen.hit = hit.closest('[role=menuitem]') ? 'entry'
              : hit.closest('[data-menu-surface]') ? 'menu'
              : hit === layer ? 'layer' : hit.outerHTML;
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
