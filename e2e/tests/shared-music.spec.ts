// Shared music while there is nothing to show yet: loading, failed, tried again and empty. Nothing
// around it moves, on Activity > History and in the Share dialog, and the keyboard keeps its place.

import type { Route } from '@playwright/test';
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
  const album = {
    id: 'staged-album', name: 'Glass Atlas', artist: 'Static Harbor', artistId: 'staged-artist', songCount: 1, duration: 274,
    song: [{ id: 'staged-song', title: 'Paper Lanterns', artist: 'Static Harbor', album: 'Glass Atlas', albumId: 'staged-album', track: 1, duration: 274, suffix: 'flac' }],
  };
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
  const none = { json: { shareable_track_count: 0, unshareable_track_count: 1, recipients: [] } };

  await freshSession(context, page, 'shares');
  const dialog = page.getByRole('dialog');
  const open = async () => {
    await page.goto('/album/staged-album');
    await page.getByRole('button', { name: 'Album actions' }).click();
    await page.getByRole('menuitem', { name: 'Share Album' }).click();
    await expect.poll(() => asked.length).toBe(1);
  };
  const places = async () => {
    const cancel = dialog.getByRole('button', { name: 'Cancel' });
    const parts = [dialog.getByRole('heading', { name: 'Share Album' }), cancel, dialog.locator('button').last()];
    return Promise.all(parts.map((part) => part.boundingBox()));
  };
  const answer = async (response: Parameters<Route['fulfill']>[0]) => asked.pop()!.fulfill(response);

  await open();
  await expect(dialog.getByText('Loading recipients...')).toBeVisible();
  const loading = await places();
  await answer(timedOut);
  await expect(dialog.getByText('Could not load recipients')).toBeVisible();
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
    await expect(dialog.getByText(says)).toBeVisible();
    expect(await places(), says).toEqual(loading);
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
