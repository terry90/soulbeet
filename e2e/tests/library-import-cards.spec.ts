// The imports of folders into the library: what the cards draw, and what they ask of the server.
// The server is answered here, so every state an import can have stands still.

import { type BrowserContext, expect, type Locator, type Page, test, type WebSocketRoute } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { freshSession } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

type Batch = Record<string, unknown> & { id: string; needs_decision_units: number; failed_units: number };
type Song = Record<string, unknown> & { id: string; status: string };

const batch = (over: Record<string, unknown> = {}): Batch => ({
  id: 'b1', user_id: 'u1', target_folder_id: 'f1', target_path: '/music/library', source_path: '/music/Incoming',
  mode: 'tag_and_organize', status: 'running', total_units: 12, total_files: 48, completed_units: 8, imported_units: 6,
  needs_decision_units: 1, skipped_units: 0, failed_units: 1, already_indexed_files: 0, origin: 'ui', error: null,
  created_at: '2026-12-22 09:41:00', updated_at: '2026-12-22 09:48:00', finished_at: null, ...over,
});
let songsMade = 0;
const song = (title: string, over: Record<string, unknown> = {}): Song => ({
  id: title, batch_id: 'b1', seq: songsMade += 1, source_path: `/music/Incoming/${title}`, display_name: title, is_album_dir: false,
  file_count: 1, status: 'needs_decision', skip_kind: 'no_match', failure: null, choices: null,
  updated_at: '2026-12-22 09:48:00', ...over,
});
const failed = (title: string): Song => song(title, {
  status: 'failed', skip_kind: null,
  failure: {
    code: 'import_lookup_failed', stage: 'import', message: 'HTTP 503', cause: null, retry: 'same_source_later',
    retry_after_seconds: null, user_action: null,
  },
});
const garden = song('Night Garden', { is_album_dir: true, file_count: 3 });

type Imports = { batches: Batch[]; songs: Song[] };
const both: Imports = { batches: [batch()], songs: [garden, failed('Greenhouse Radio.flac')] };
const several: Imports = {
  batches: [batch({ failed_units: 3 })],
  songs: [garden, failed('Greenhouse Radio.flac'), failed('Low Water.flac'), failed('Salt Lamp.flac')],
};

/** Opens the page of imports on a list the test sends and changes. */
async function openImports(context: BrowserContext, page: Page, first: Imports) {
  let imports = first;
  const asked: string[] = [];
  const sockets: WebSocketRoute[] = [];
  let answers = true;
  let isGone = false;
  let listsThatFail = 0;
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    if (isGone) return void socket.close();
    // The server itself greets, which is what the page waits for.
    socket.connectToServer();
    sockets.push(socket);
  });
  await page.route('**/api/library-import/batches', (route) => {
    asked.push('list');
    if (listsThatFail === 0) return route.fulfill({ json: imports.batches });
    listsThatFail -= 1;
    return route.fulfill({ status: 503, body: 'upstream' });
  });
  const songs = (status: string | null, offset: number, limit: number) => {
    const found = imports.songs.filter((one) => !status || one.status === status);
    return { batch: imports.batches[0], items: found.slice(offset, offset + limit), total_matching_items: found.length };
  };
  await page.route(/\/api\/library-import\/batches\/b1(\?|$)/, (route) => {
    const at = new URL(route.request().url()).searchParams;
    asked.push(`songs ${at.get('status')} ${at.get('offset')}`);
    return route.fulfill({ json: songs(at.get('status'), Number(at.get('offset')), Number(at.get('limit'))) });
  });
  await page.route(/\/api\/library-import\/batches\/b1\/(pause|resume|cancel)$/, async (route) => {
    const control = route.request().url().split('/').pop()!;
    asked.push(control);
    if (!answers) return;
    const status = { pause: 'paused', resume: 'running', cancel: 'cancelled' }[control];
    imports = { ...imports, batches: [{ ...imports.batches[0]!, status, updated_at: '2026-12-22 09:50:00' }] };
    await route.fulfill({ json: imports.batches[0] });
  });
  await page.route('**/api/library-import/items/*/resolve', async (route) => {
    const id = decodeURIComponent(route.request().url().split('/').at(-2)!);
    const { action } = route.request().postDataJSON();
    asked.push(`${id} ${JSON.stringify(action)}`);
    if (!answers) return;
    const solved = imports.songs.find((one) => one.id === id)!;
    const unit = solved.status === 'failed' ? 'failed_units' : 'needs_decision_units';
    const now = imports.batches[0]!;
    imports = {
      batches: [{ ...now, [unit]: now[unit] - 1, updated_at: '2026-12-22 09:51:00' }],
      songs: imports.songs.map((one) => (one === solved ? { ...one, status: action === 'Dismiss' ? 'dismissed' : 'imported' } : one)),
    };
    await route.fulfill({ json: songs(null, 0, 50) });
  });
  await freshSession(context, page, 'imports');
  sockets.length = 0;
  await page.goto('/activity?tab=imports');
  await expect(card(page)).toBeVisible();
  asked.length = 0;
  return {
    asked,
    holdAnswers: () => { answers = false; },
    /** The live connection ends, and nothing opens another one. */
    disconnect: async () => {
      isGone = true;
      await Promise.all(sockets.splice(0).map((socket) => socket.close()));
    },
    /** Another connection opens, and the server does not list the imports at first. */
    reconnect: (failures = 0) => {
      listsThatFail = failures;
      isGone = false;
    },
    /** What another client, or the import itself, changed. */
    send: (next: Imports, latest: Song | null = null) => {
      imports = next;
      for (const socket of sockets) {
        socket.send(Buffer.from(JSON.stringify({ LibraryImport: { batch: next.batches[0], latest_item: latest } })));
      }
    },
  };
}

const card = (page: Page) => page.getByRole('main').getByRole('article').first();
const row = (page: Page) => card(page).getByTestId('transfer-row');
const button = (within: Locator, name: string) => within.getByRole('button', { name, exact: true });
const box = async (what: Locator) => (await what.boundingBox())!;
/** A press soon after a button took on another meaning was for what stood there before. */
const lookAtTheButton = (page: Page) => page.waitForTimeout(600);

test('songs that need their listener are dealt with one after the other', async ({ context, page }) => {
  const { asked } = await openImports(context, page, several);
  const needsMatch = card(page).getByRole('tab', { name: /^Needs a match, 1/ });
  const failedTab = card(page).getByRole('tab', { name: /^Failed, 3/ });
  await expect(needsMatch).toHaveAttribute('aria-selected', 'true');
  await expect(row(page)).toContainText('Night Garden');
  await expect(row(page)).toContainText('Album · 3 tracks');

  await failedTab.click();
  await expect(row(page)).toContainText('Greenhouse Radio');
  await expect(row(page)).not.toContainText('.flac');
  await expect(card(page)).toContainText('1 of 3');
  await button(card(page), 'Next song').click();
  await expect(row(page)).toContainText('Low Water');

  await lookAtTheButton(page);
  await button(row(page), 'Try again').click();
  await expect(row(page)).toContainText('Salt Lamp');
  await expect(card(page)).toContainText('2 of 2');
  expect(asked.filter((one) => one.startsWith('Low Water'))).toEqual(['Low Water.flac {"Choose":"Auto"}']);
  await expect(page.getByRole('status').filter({ hasText: 'was imported' })).toHaveText('Low Water was imported. 2 of 2');
});

test('the second press of a double one does not reach the next song', async ({ context, page }) => {
  const { asked } = await openImports(context, page, several);
  await card(page).getByRole('tab', { name: /^Failed, 3/ }).click();
  await expect(row(page)).toContainText('Greenhouse Radio');
  await lookAtTheButton(page);
  const again = await box(button(row(page), 'Try again'));
  await page.mouse.click(again.x + again.width / 2, again.y + again.height / 2);
  await expect(row(page)).toContainText('Low Water');
  await page.mouse.click(again.x + again.width / 2, again.y + again.height / 2);
  await page.waitForTimeout(300);
  expect(asked.filter((one) => one.includes('Choose'))).toHaveLength(1);
  await expect(row(page)).toContainText('Low Water');
});

test('the window of a new import is closed once its tab was left', async ({ context, page }) => {
  await openImports(context, page, both);
  // As Back and Forward do, which also work while a window is open.
  const go = (tab: string) => page.evaluate((to) => {
    history.pushState(history.state, '', `/activity?tab=${to}`);
    dispatchEvent(new PopStateEvent('popstate', { state: history.state }));
  }, tab);
  const isOpen = (tab: RegExp) =>
    expect(page.getByRole('tab', { name: tab, includeHidden: true })).toHaveAttribute('aria-selected', 'true');
  await button(page.getByRole('main'), 'New import').click();
  await expect(page.getByRole('dialog')).toBeVisible();
  await go('transfers');
  await isOpen(/^Transfers/);
  await go('imports');
  await isOpen(/^Imports/);
  await expect(card(page)).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('a list that fails after a reconnect says so and comes back by itself', async ({ context, page }) => {
  const { asked, disconnect, reconnect } = await openImports(context, page, both);
  await disconnect();
  await expect(card(page)).toContainText('Last update · 8 of 12');
  await expect(button(card(page), 'Pause')).toBeDisabled();
  await expect(button(page.getByRole('main'), 'New import')).toBeDisabled();
  reconnect(1);
  const said = page.getByRole('main').getByText('Could not refresh. This is what was known last.');
  await expect(said).toBeVisible({ timeout: 40_000 });
  // Only what is old is held.
  await expect(button(card(page), 'Pause')).toBeDisabled();
  await expect(button(page.getByRole('main'), 'New import')).toBeEnabled();
  await expect(button(page.getByRole('main'), 'Refresh library imports')).toBeEnabled();
  await expect(button(page.getByRole('main'), 'Refresh playlist imports')).toBeEnabled();
  await expect(said).toHaveCount(0, { timeout: 10_000 });
  await expect(card(page)).toContainText('Running · 8 of 12 processed');
  await expect(button(card(page), 'Pause')).toBeEnabled();
  expect(asked.filter((one) => one === 'list')).toHaveLength(2);
});

test('an arrow at the end is dimmed', async ({ context, page }) => {
  await openImports(context, page, several);
  await card(page).getByRole('tab', { name: /^Failed, 3/ }).click();
  const colour = (name: string) => button(card(page), name).evaluate((arrow) => getComputedStyle(arrow).color);
  const [atTheEnd, on] = [await colour('Previous song'), await colour('Next song')];
  expect(atTheEnd).not.toBe(on);
  await button(card(page), 'Next song').click();
  await expect(card(page)).toContainText('2 of 3');
  await expect.poll(() => colour('Previous song')).toBe(on);
  await button(card(page), 'Next song').click();
  await expect(card(page)).toContainText('3 of 3');
  await expect.poll(() => colour('Next song')).toBe(atTheEnd);
});

test('removing a song from the list asks only for that', async ({ context, page }) => {
  const { asked } = await openImports(context, page, both);
  const files: string[] = [];
  page.on('request', (request) => {
    if (/discard|delete/.test(request.url())) files.push(request.url());
  });
  await lookAtTheButton(page);
  await row(page).getByRole('button', { name: /Night Garden/ }).last().click();
  await expect(page.getByRole('menuitem', { name: /Discard/ })).toHaveCount(0);
  await page.getByRole('menuitem', { name: /^Remove from list/ }).click();
  await expect(card(page).getByRole('tab')).toHaveCount(0);
  await expect(card(page).getByRole('heading', { name: 'Failed' })).toBeVisible();
  expect(asked.filter((one) => one.startsWith('Night'))).toEqual(['Night Garden "Dismiss"']);
  expect(files).toEqual([]);
});

test('what is left of an import is cancelled only after a question', async ({ context, page }) => {
  const { asked } = await openImports(context, page, both);
  const openQuestion = async () => {
    await card(page).getByRole('button', { name: /Incoming/ }).first().click();
    await page.getByRole('menuitem', { name: /^Cancel remaining import/ }).click();
  };
  await openQuestion();
  const question = page.getByRole('dialog');
  await expect(question).toContainText('No files are deleted.');
  await expect(button(question, 'Keep importing')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(question).toHaveCount(0);
  expect(asked).not.toContain('cancel');

  await openQuestion();
  await button(question, 'Cancel remaining import').click();
  await expect(question, 'the second press of a double one is no answer').toBeVisible();
  await lookAtTheButton(page);
  await button(question, 'Cancel remaining import').click();
  await expect(card(page)).toContainText('Cancelled · 8 of 12 processed');
  await expect(button(card(page), 'Pause')).toHaveCount(0);
  await expect(row(page)).toBeVisible();
  expect(asked.filter((one) => one === 'cancel')).toHaveLength(1);
});

test('what another client did shows without loading the page again', async ({ context, page }) => {
  const { asked, send } = await openImports(context, page, both);
  await expect(card(page).getByRole('tab')).toHaveCount(2);
  const left = { batches: [batch({ status: 'paused', failed_units: 0, updated_at: '2026-12-22 09:52:00' })], songs: [garden] };
  send(left, song('Greenhouse Radio.flac', { status: 'dismissed', skip_kind: null, updated_at: '2026-12-22 09:52:00' }));
  await expect(card(page)).toContainText('Paused · 8 of 12 processed');
  await expect(card(page).getByRole('heading', { name: 'Needs a match' })).toBeVisible();
  await expect(page.getByRole('tab', { name: /^Imports/ })).toContainText('1');
  expect(asked.filter((one) => one === 'list')).toEqual([]);
});

test('an import of thousands of albums draws one song and asks for few', async ({ context, page }) => {
  const songs = Array.from({ length: 400 }, (_, i) => failed(`Low Water ${i + 1}.flac`));
  const at = (second: number) => new Date(Date.UTC(2026, 11, 22, 10) + second * 1000).toISOString().slice(0, 19).replace('T', ' ');
  const large = (completed: number): Imports => ({
    batches: [batch({
      total_units: 12_480, completed_units: completed, imported_units: completed - 400, needs_decision_units: 0,
      failed_units: 400, updated_at: at(completed),
    })],
    songs,
  });
  const { asked, send } = await openImports(context, page, large(6_000));
  await expect(row(page)).toHaveCount(1);
  for (let done = 6_001; done <= 6_300; done += 1) {
    send(large(done), song(`Cold Frame ${done}.flac`, { status: 'imported', skip_kind: null }));
  }
  await expect(card(page)).toContainText('6,300 of 12,480 processed');
  await expect(card(page)).toContainText('5,900 imported');
  await expect(row(page)).toHaveCount(1);
  await expect(row(page)).toContainText('Low Water 1');
  for (let i = 0; i < 49; i += 1) await button(card(page), 'Next song').click();
  await button(card(page), 'Next song').click();
  await expect(card(page)).toContainText('51 of 400');
  await expect(row(page)).toContainText('Low Water 51');
  expect(asked.length).toBeLessThanOrEqual(2);
  expect(await card(page).locator('*').count()).toBeLessThan(200);
});

const texts = (locale: string): Record<string, string> =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, 'library.json'), 'utf8'));

/** Whether something of the switch is wider than its place. */
const isCut = (strip: Locator) => strip.evaluate((strip) => {
  const outer = strip.getBoundingClientRect();
  return Array.from(strip.querySelectorAll('[role=tab], [role=tab] *')).some((part) => {
    const inner = part.getBoundingClientRect();
    return inner.left < outer.left - 0.5 || inner.right > outer.right + 0.5 || part.scrollWidth > part.clientWidth + 1;
  });
});

for (const [locale, width, counts] of [['es', 390, [9, 10]], ['en', 320, [99, 100, 480]]] as const) {
  test.describe(`the switch in ${locale}`, () => {
    test.use({ locale });

    test(`fits ${width} px with every number`, async ({ context, page }) => {
      const of = (count: number, second: number): Imports => ({
        songs: Array.from({ length: count }, (_, nth) => [song(`Night ${nth}`), failed(`Low Water ${nth}`)]).flat(),
        batches: [batch({
          total_units: 3_000, needs_decision_units: count, failed_units: count, updated_at: `2026-12-22 09:54:0${second}`,
        })],
      });
      const { send } = await openImports(context, page, of(1, 0));
      await page.setViewportSize({ width, height: 900 });
      const strip = card(page).getByRole('tablist');
      for (const [second, count] of counts.entries()) {
        send(of(count, second + 1));
        await expect(strip.getByRole('tab').first()).toContainText(String(count));
        await page.waitForTimeout(200);
        expect(await isCut(strip), `${count} at ${width}`).toBe(false);
        const [first, last] = await Promise.all([strip.getByRole('tab').first(), strip.getByRole('tab').last()].map(box));
        const outer = await box(card(page));
        expect(last!.y, `${count} at ${width} stand beside each other`).toBe(first!.y);
        expect(last!.x + last!.width, `${count} at ${width}`).toBeLessThanOrEqual(outer.x + outer.width - 14);
        expect(first!.width + last!.width).toBeGreaterThan((outer.width - 28) * 0.9);
      }
    });
  });
}

for (const locale of ['en', 'de', 'es', 'fr', 'ru']) {
  test.describe(locale, () => {
    test.use({ locale });

    test('nothing moves when the connection goes', async ({ context, page }) => {
      test.setTimeout(120_000);
      const t = texts(locale);
      const { disconnect, reconnect, send } = await openImports(context, page, several);
      const parts = [card(page).getByRole('tablist'), row(page), card(page).getByRole('progressbar'), card(page)];
      const old = t['activity.last_update_progress']!.split('{')[0]!.trim();
      const widths = [320, 360, 390, 412];
      for (const [second, status] of ['running', 'paused', 'queued'].entries()) {
        reconnect();
        send({ ...several, batches: [batch({ failed_units: 3, status, updated_at: `2026-12-22 09:55:0${second}` })] });
        const places = async () => {
          const at = [];
          for (const width of widths) {
            await page.setViewportSize({ width, height: 900 });
            await page.waitForTimeout(150);
            at.push(await Promise.all(parts.map(box)));
          }
          return at;
        };
        await expect(card(page).getByText(old)).toBeHidden({ timeout: 40_000 });
        const before = await places();
        await disconnect();
        await expect(card(page).getByText(old).first()).toBeVisible();
        expect(await places(), status).toEqual(before);
      }
    });

    test('heading and place of the songs of one kind stay in one line each', async ({ context, page }) => {
      const one: Imports = { batches: [batch({ needs_decision_units: 0, failed_units: 3 })], songs: several.songs.slice(1) };
      await openImports(context, page, one);
      const heading = card(page).getByRole('heading', { level: 4 });
      const place = card(page).getByText(/^1 \D+ 3$/);
      const next = button(card(page), texts(locale)['activity.next_song']!);
      for (const width of [320, 390, 1280]) {
        await page.setViewportSize({ width, height: 900 });
        await page.waitForTimeout(200);
        const [headingAt, placeAt, nextAt, outer] = await Promise.all([heading, place, next, card(page)].map(box));
        expect(headingAt!.height, `heading at ${width}`).toBeLessThan(24);
        expect(placeAt!.height, `place at ${width}`).toBeLessThan(24);
        expect(nextAt!.x + nextAt!.width, `arrow at ${width}`).toBeLessThanOrEqual(outer!.x + outer!.width);
        expect(nextAt!.y + nextAt!.height / 2, `place beside its arrows at ${width}`).toBeCloseTo(placeAt!.y + placeAt!.height / 2, 0);
      }
    });

    test('everything on an import ends on one margin and stays there', async ({ context, page }) => {
      const t = texts(locale);
      const { holdAnswers, send } = await openImports(context, page, several);
      const names = (key: string) => t[key]!;
      const failedTab = card(page).getByRole('tab', { name: new RegExp(`^${names('downloads.state_failed')}`) });
      await failedTab.click();
      const strip = card(page).getByRole('tablist');
      const next = button(card(page), names('activity.next_song'));
      const again = row(page).getByRole('button').filter({ hasText: names('downloads.try_again') });
      const pause = card(page).locator('button[aria-busy]').first();
      const parts = [strip, next, again, pause, failedTab];
      const places = async () => Promise.all(parts.map(box));
      let second = 0;
      const later = () => `2026-12-22 09:53:${String((second += 1)).padStart(2, '0')}`;

      for (const width of [320, 390, 767, 1280, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await page.waitForTimeout(200);
        const outer = await box(card(page));
        const isWide = outer.width >= 560;
        const margin = isWide ? 16 : 14;
        const inner = { left: outer.x + 1 + margin, right: outer.x + outer.width - 1 - margin };
        const bar = await box(card(page).getByRole('progressbar'));
        expect(bar.x, `bar at ${width}`).toBeCloseTo(inner.left, 0);
        expect(bar.x + bar.width, `bar at ${width}`).toBeCloseTo(inner.right, 0);
        const [stripAt, , againAt, pauseAt] = await places();
        expect(stripAt!.x, `switch at ${width}`).toBeCloseTo(inner.left, 0);
        if (isWide) {
          expect(againAt!.x + againAt!.width, `button at ${width}`).toBeCloseTo(pauseAt!.x + pauseAt!.width, 0);
          expect(againAt!.x, `button at ${width}`).toBeCloseTo(pauseAt!.x, 0);
        } else {
          expect(stripAt!.x + stripAt!.width, `switch at ${width}`).toBeCloseTo(inner.right, 0);
          expect(againAt!.x, `button at ${width}`).toBeCloseTo(inner.left, 0);
          expect(againAt!.x + againAt!.width, `button at ${width}`).toBeCloseTo(inner.right, 0);
        }
        const wider = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
        expect(wider, `page at ${width}`).toBeLessThanOrEqual(0);
        const cut = await card(page).evaluate((card) =>
          Array.from(card.querySelectorAll('button, h3, h4, p')).filter((one) =>
            !one.closest('[aria-hidden="true"], .sr-only') && one.scrollWidth > one.clientWidth + 1).length);
        expect(cut, `cut words at ${width}`).toBe(0);

        const before = await places();
        send({ ...several, batches: [batch({ failed_units: 3, status: 'paused', updated_at: later() })] });
        await expect(card(page)).toContainText(names('activity.status_paused'));
        expect(await places(), `paused at ${width}`).toEqual(before);
        send({ ...several, batches: [batch({ failed_units: 3, updated_at: later() })] });
        await expect(card(page)).toContainText(names('activity.status_running'));
      }

      const before = await places();
      holdAnswers();
      await again.click();
      await expect(row(page).locator('button[aria-busy=true]')).toBeVisible();
      const working = await box(row(page).locator('button[aria-busy=true]'));
      expect(working).toEqual(before[2]);
      expect(await box(strip)).toEqual(before[0]);
    });
  });
}
