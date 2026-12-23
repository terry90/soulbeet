// Shared music while there is nothing to show yet: loading, failed, tried again and empty. Nothing
// around it moves, on Activity > History and in the Share dialog, and the keyboard keeps its place.

import type { Locator, Page, Route } from '@playwright/test';
import { expect, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';

const timedOut = { status: 500, json: { message: 'The music server did not answer in time', code: 500 } };
const nothing = { json: { entries: [], next_cursor: null } };

const shared = (id: number) => ({
  id: `share-${id}`, batch_id: 'batch-1', sender_user_id: 'u1', sender_username: 'Ana',
  recipient_user_id: 'u2', recipient_username: 'Ben', source_song_id: 's1', target_song_id: null,
  source_path: '', target_path: '', artist: 'Static Harbor', album: 'Glass Atlas', title: `Paper Lanterns ${id}`,
  link_mode: 'hardlink', origin: 'ui', created_at: '2026-01-05 10:00:00',
});
const deleted = (id: number) => ({
  id: `deleted-${id}`, song_id: `s${id}`, title: `Oxide Glow ${id}`, artist: 'Marrow Choir', album: 'Copper Season',
  path: null, rating: 1, reason: 'disliked', created_at: '2026-01-05 10:00:00', origin: 'web', client: null,
});

test.use({ viewport: { width: 390, height: 844 } });

/** Opens the Share dialog of an album. Who can get it is answered by hand. */
async function shareDialog(page: Page) {
  const album = {
    id: 'staged-album', name: 'Glass Atlas', artist: 'Static Harbor', artistId: 'staged-artist', songCount: 1, duration: 274,
    song: [{ id: 'staged-song', title: 'Paper Lanterns', artist: 'Static Harbor', album: 'Glass Atlas', albumId: 'staged-album', track: 1, duration: 274, suffix: 'flac' }],
  };
  // The listener has a music server, whether the stack runs one or not.
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: '/api/navidrome-proxy', username: 'ana', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    await route.fulfill({ response, json: { ...((await response.json()) as object), navidrome } });
  });
  await page.route('**/rest/getAlbum?*', (route) =>
    route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1', album } } }));
  const asked: Route[] = [];
  await page.route('**/api/shares/check*', (route) => {
    asked.push(route);
  });
  const people = (count: number, owned = 0) => ({
    json: {
      shareable_track_count: 1,
      unshareable_track_count: 0,
      recipients: Array.from({ length: count }, (_, i) => ({
        user_id: `u${i}`, username: `Listener ${i + 1}`, owned_track_count: owned, total_track_count: 1,
      })),
    },
  });
  const open = async () => {
    await page.goto('/album/staged-album');
    await page.getByRole('button', { name: 'Album actions' }).click();
    await page.getByRole('menuitem', { name: 'Share Album' }).click();
    await expect.poll(() => asked.length).toBe(1);
    // The first letters of the page's own typeface change the lines.
    await page.evaluate(() => document.fonts.ready);
  };
  const answer = async (response: Parameters<Route['fulfill']>[0]) => asked.pop()!.fulfill(response);
  return { dialog: page.getByRole('dialog'), asked, people, open, answer };
}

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
  // Both at once: a notice above the page may arrive at any moment.
  const distance = async () => next.evaluate(
    (below, above) => below.getBoundingClientRect().top - above!.getBoundingClientRect().top,
    await heading.elementHandle(),
  );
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

test('a list that comes after Retry takes the keyboard to its heading', async ({ context, page }) => {
  const lists = [
    { url: '**/api/shares/history*', heading: 'Shared Music', row: 'Paper Lanterns 1', json: { entries: [shared(1)], next_cursor: null } },
    { url: '**/api/navidrome/deletion-history*', heading: 'Deletion History', row: 'Oxide Glow 1', json: [deleted(1)] },
  ];
  const working = new Set<string>();
  const asked: Route[] = [];
  for (const list of lists) {
    await page.route(list.url, async (route) => {
      if (working.has(list.url)) asked.push(route);
      else await route.fulfill(timedOut);
    });
  }

  await freshSession(context, page, 'shares');
  await page.goto('/activity?tab=history');
  for (const list of lists) {
    const section = page.getByRole('main').locator('section').filter({ has: page.getByRole('heading', { name: list.heading }) }).last();
    const retry = section.getByRole('button', { name: 'Retry', exact: true });
    await expect(retry).toBeVisible();
    working.add(list.url);
    await retry.press('Enter');
    await expect(retry).toHaveAttribute('aria-busy', 'true');
    await expect.poll(() => asked.length).toBe(1);
    await asked.pop()!.fulfill({ json: list.json });
    await expect(section.getByText(list.row)).toBeVisible();
    await expect(page.getByRole('heading', { name: list.heading })).toBeFocused();
  }
});

test('the Share dialog keeps its height and its buttons in every state', async ({ context, page }) => {
  const none = { json: { shareable_track_count: 0, unshareable_track_count: 1, recipients: [] } };

  await freshSession(context, page, 'shares');
  const { dialog, asked, people, open, answer } = await shareDialog(page);
  const places = async () => {
    const cancel = dialog.getByRole('button', { name: 'Cancel' });
    const parts = [dialog.getByRole('heading', { name: 'Share Album' }), cancel, dialog.locator('button').last()];
    return Promise.all(parts.map((part) => part.boundingBox()));
  };

  await open();
  await expect(dialog.getByText('Loading recipients...')).toBeVisible();
  const loading = await places();
  await answer(timedOut);
  await expect(dialog.getByRole('alert')).toContainText('Could not load recipients');
  expect(await places()).toEqual(loading);
  await dialog.getByRole('button', { name: 'Retry' }).press('Enter');
  await expect(dialog.getByRole('button', { name: 'Retry' })).toHaveAttribute('aria-busy', 'true');
  await expect.poll(() => asked.length).toBe(1);
  expect(await places()).toEqual(loading);
  await answer(people(12));
  await expect(dialog.getByText('Listener 12')).toBeAttached();
  await expect(dialog.getByText('Share with', { exact: true })).toBeFocused();
  expect(await places()).toEqual(loading);
  await dialog.getByRole('button', { name: 'Select All' }).click();
  await expect(dialog.getByRole('button', { name: 'Share with 12 users' })).toBeEnabled();
  expect(await places()).toEqual(loading);

  for (const [response, says] of [
    [people(0), 'No recipients available'],
    [none, 'Cannot share this album'],
    [people(2, 1), 'Everyone already has all tracks'],
    [people(1), 'Listener 1'],
  ] as const) {
    await open();
    await answer(response);
    await expect(dialog.getByText(says).filter({ visible: true })).toBeVisible();
    expect(await places(), says).toEqual(loading);
  }
});

test('Retry in the Share dialog is whole on a short phone', async ({ context, page }) => {
  await freshSession(context, page, 'shares');
  const { dialog, asked, people, open, answer } = await shareDialog(page);
  // How much of it is seen inside everything that cuts it, and how many of these can scroll.
  const seen = (target: Locator) => target.evaluate((el) => {
    let { top, bottom } = el.getBoundingClientRect();
    const height = bottom - top;
    let scrolling = 0;
    for (let up = el.parentElement; up && up.tagName !== 'DIALOG'; up = up.parentElement) {
      if (getComputedStyle(up).overflowY === 'visible') continue;
      const cut = up.getBoundingClientRect();
      [top, bottom] = [Math.max(top, cut.top), Math.min(bottom, cut.bottom)];
      if (getComputedStyle(up).overflowY === 'auto') scrolling += 1;
    }
    return { whole: bottom - top === height, scrolling };
  });
  for (const [width, height, atOnce] of [[375, 553, true], [844, 390, false]] as const) {
    await page.setViewportSize({ width, height });
    await open();
    const panel = dialog.locator('[class*="max-h-"]').first();
    const loading = await panel.boundingBox();
    await answer(timedOut);
    const retry = dialog.getByRole('button', { name: 'Retry' });
    await expect(retry).toBeVisible();
    // Only the dialog itself scrolls.
    if (atOnce) expect(await seen(retry)).toEqual({ whole: true, scrolling: 1 });
    await retry.scrollIntoViewIfNeeded();
    expect(await seen(retry)).toEqual({ whole: true, scrolling: 1 });
    expect(await panel.boundingBox()).toEqual(loading);
    await retry.click();
    await expect.poll(() => asked.length).toBe(1);
    await answer(people(12));
    await expect(dialog.getByText('Listener 12')).toBeAttached();
    expect(await panel.boundingBox()).toEqual(loading);
  }
});

test('the page stays where it is scrolled to when a list comes after Retry', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 500 });
  const asked: Route[] = [];
  await page.route('**/api/shares/history*', (route) => {
    asked.push(route);
  });
  await page.route('**/api/navidrome/deletion-history*', (route) =>
    route.fulfill({ json: Array.from({ length: 12 }, (_, i) => deleted(i)) }));
  await freshSession(context, page, 'shares');
  for (const scrollsOn of [false, true]) {
    await page.goto('/activity?tab=history');
    await expect.poll(() => asked.length).toBeGreaterThan(0);
    for (const route of asked.splice(0)) await route.fulfill(timedOut);
    const retry = page.getByRole('main').getByRole('button', { name: 'Retry', exact: true });
    await retry.click();
    await expect(retry).toHaveAttribute('aria-busy', 'true');
    await expect.poll(() => asked.length).toBe(1);
    // What is under the eyes: the heading of the list, or a row below it once scrolled on.
    const lookedAt = scrollsOn ? page.getByText('Oxide Glow 5') : page.getByRole('button', { name: 'Received', exact: true });
    if (scrollsOn) {
      await lookedAt.evaluate((row) => row.scrollIntoView({ block: 'center' }));
      await expect(retry).not.toBeInViewport();
    }
    const top = async () => (await lookedAt.boundingBox())!.y;
    const before = await top();
    await asked.pop()!.fulfill({ json: { entries: Array.from({ length: 8 }, (_, i) => shared(i)), next_cursor: null } });
    await expect(page.getByText('Paper Lanterns 7')).toBeAttached();
    await expect(page.getByRole('heading', { name: 'Shared Music' })).toBeFocused();
    expect(Math.abs(await top() - before)).toBeLessThan(1);
  }
});

test('what came of sharing is read once', async ({ context, page }) => {
  await freshSession(context, page, 'shares');
  const { dialog, people, open, answer } = await shareDialog(page);
  await page.route('**/api/shares', (route) => route.fulfill({
    json: {
      batch_id: 'b', dry_run: false, shared_count: 1, already_in_library_count: 0, failed_count: 0, scan_status: 'completed',
      entries: [{ song_id: 's1', title: 'Paper Lanterns', artist: 'Static Harbor', album: 'Glass Atlas', recipient_user_id: 'u0', recipient_username: 'Listener 1', status: 'shared', link_mode: 'hardlink', target_path: null, target_song_id: null, error: null, warnings: [] }],
    },
  }));
  await open();
  await answer(people(2));
  await dialog.getByText('Listener 1').click();
  // The region is there before its text, or a screen reader may miss it. An open dialog also holds
  // the place of the notices, which stays empty here.
  const region = (await dialog.locator('[role="status"]:not(#soulbeet-notice)').elementHandle())!;
  expect(await region.textContent()).toBe('');
  await dialog.getByRole('button', { name: 'Share', exact: true }).click();
  await expect(dialog.getByRole('button', { name: 'Done' })).toBeVisible();
  expect(await region.textContent()).toBe('Shared 1 track.');
  const spoken = dialog.locator('[role="status"], [role="alert"], [aria-live]');
  await expect(spoken.filter({ hasText: /\S/ })).toHaveText(['Shared 1 track.']);
});

test('marking messages read takes the words of older and newer apps', async ({ context, page }) => {
  await freshSession(context, page, 'messages');
  const read = async (data: object) => (await page.request.post('/api/notifications/read', { data })).status();
  expect(await read({ ids: ['not-there'], all: false })).toBe(200);
  expect(await read({ ids: [], all: true })).toBe(200);
  expect(await read({ ids: [], all: true, from_a_later_app: 1 })).toBe(200);
  // Refused only by a server that reads `up_to`.
  expect(await read({ ids: [], all: true, up_to: 'not-there' })).toBe(400);
});
