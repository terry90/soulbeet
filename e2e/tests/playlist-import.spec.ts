// The review of a playlist import: which songs are sent and in which order, what the window
// does while an import runs, refused songs, and a shared link opened while signed out.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Locator, type Page, type Route } from '@playwright/test';
import { freshSession, loginViaApi, registerUser, uniqueUser } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

const LINK = 'https://open.spotify.com/playlist/night-walk';

interface Sent {
  request_id: string;
  target: { name: string };
  tracks: { title: string; position?: number }[];
}

function preview(titles: string[], extra: object = {}) {
  return {
    platform: 'spotify',
    source_url: LINK,
    title: 'Night Walk',
    library_checked: true,
    tracks: titles.map((title, index) => ({
      index,
      artist: 'Hollow Pines',
      title,
      match_status: index < 2 ? 'in_library' : 'missing',
    })),
    ...extra,
  };
}

function answer(tracks: number, refusedAt: number[] = []) {
  const outcomes = Array.from({ length: tracks }, (_, position) =>
    refusedAt.includes(position)
      ? { position, status: 'refused', reason: 'download_limit', can_retry: true }
      : { position, status: 'queued' },
  );
  return {
    batch_id: 'batch-1',
    playlist_id: 'pl-1',
    playlist_name: 'Night Walk',
    already_in_library: 0,
    queued_for_download: tracks - refusedAt.length,
    already_running: 0,
    refused: refusedAt.length,
    outcomes,
  };
}

/** Answers for the server and keeps what the page sent. Imports wait for `gate` when given. */
async function stage(page: Page, titles: string[], refusedAt: number[] = [], gate?: Promise<void>, extra = {}) {
  const sent: Sent[] = [];
  await page.route('**/api/folder', (route) => route.fulfill({ json: { id: 'f', user_id: 'u', name: 'Music', path: '/music' } }));
  await page.route('**/api/playlists/import/preview', (route) =>
    route.fulfill({ json: preview(titles, extra) }),
  );
  await page.route('**/api/playlists/import/commit', async (route: Route) => {
    const { req } = route.request().postDataJSON() as { req: Sent };
    sent.push(req);
    await gate;
    await route.fulfill({ json: answer(req.tracks.length, refusedAt) });
  });
  return sent;
}

async function openReview(page: Page) {
  await page.goto('/library?tab=playlists');
  await page.getByRole('button', { name: 'Import Playlist', exact: true }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Playlist URL').fill(LINK);
  await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
  await expect(dialog.getByLabel('Playlist name')).toHaveValue('Night Walk');
  return dialog;
}

/** Until then a press on a song still counts as one on the button that led to it. */
const nextPress = (page: Page) => page.waitForTimeout(550);

/** Imports two songs of which the second is refused and shows it. */
async function openRefused(page: Page) {
  const sent = await stage(page, ['Moth Lantern', 'Wisteria'], [1]);
  const dialog = await openReview(page);
  await dialog.getByRole('button', { name: 'Import 2 songs' }).click();
  await dialog.getByRole('button', { name: 'Review song' }).click();
  return { dialog, sent };
}

function refusal(code: string) {
  const message = 'raw words of the server';
  const details = {
    code, stage: 'playlist', retry: 'not_retryable', message, cause: null, retry_after_seconds: null, user_action: null,
  };
  return { status: 409, json: { message, code: 409, data: { ServerError: { message, code: 409, details } } } };
}

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

const middle = (box: Box) => [box.x + box.width / 2, box.y + box.height / 2] as const;

async function boxOf(locator: Locator): Promise<Box> {
  const box = await locator.boundingBox();
  expect(box).not.toBeNull();
  return box as Box;
}

/** The part of the window that answers to a press for the button `name`. */
async function targetOf(dialog: Locator, name: string): Promise<Box> {
  const button = dialog.getByRole('button', { name, exact: true });
  return button.evaluate((node) => {
    const { left, right, top, bottom } = node.getBoundingClientRect();
    const hit: [number, number][] = [];
    for (let x = Math.floor(left) - 30.5; x < right + 30; x += 1) {
      for (let y = Math.floor(top) - 50.5; y < bottom + 50; y += 1) {
        if (node.contains(document.elementFromPoint(x, y))) hit.push([x, y]);
      }
    }
    const [xs, ys] = [hit.map(([x]) => x), hit.map(([, y]) => y)];
    const [x, y] = [Math.min(...xs) - 0.5, Math.min(...ys) - 0.5];
    return { x, y, width: Math.max(...xs) + 0.5 - x, height: Math.max(...ys) + 0.5 - y };
  });
}

/** Where everything around `inside` is scrolled to, and the first and last song that can be seen whole. */
async function edgeSongs(inside: Locator) {
  return inside.evaluate((node) => {
    const scrolled: number[] = [];
    for (let box: Element | null = node; box; box = box.parentElement) scrolled.push(box.scrollTop);
    const whole = Array.from(node.querySelectorAll('input[type=checkbox]')).flatMap((input, nth) => {
      const row = input.closest('label')!.getBoundingClientRect();
      const [x, y] = [row.left + row.width / 2, row.top + row.height / 2];
      const isSeen = [row.top + 1, row.bottom - 1].every((edge) => input.closest('label')!.contains(document.elementFromPoint(x, edge)));
      return isSeen ? [{ nth, x, y }] : [];
    });
    return { scrolled, edges: [whole[0]!, whole[whole.length - 1]!] as const };
  });
}

/** Unticks each of the two and takes the tick back at the same spot, and nothing moves. */
async function pressEdgeSongs(inside: Locator, press: (x: number, y: number) => Promise<void>) {
  const before = await edgeSongs(inside);
  expect(before.scrolled.some((top) => top > 0), 'the list is scrolled').toBe(true);
  expect(before.edges[1].y - before.edges[0].y).toBeGreaterThan(100);
  for (const { nth, x, y } of before.edges) {
    const box = inside.getByRole('checkbox').nth(nth);
    for (const isTicked of [false, true]) {
      await press(x, y);
      await expect(box).toBeChecked({ checked: isTicked });
      expect((await edgeSongs(inside)).scrolled, `song ${nth}`).toEqual(before.scrolled);
    }
  }
}

/** The names of the buttons in `dialog` that answer to a press somewhere in `place`. */
async function buttonsAt(dialog: Locator, place: Box): Promise<string[]> {
  return dialog.evaluate((node, { x, y, width, height }) => {
    const found = new Set<string>();
    for (let left = x + 1; left < x + width; left += 3) {
      for (let top = y + 1; top < y + height; top += 3) {
        const button = document.elementFromPoint(left, top)?.closest('button, a');
        if (button && node.contains(button)) found.add(button.textContent || button.ariaLabel || '?');
      }
    }
    return [...found];
  }, place);
}

const WORDS = {
  'en-US': { open: 'Import Playlist', link: 'Playlist URL', name: 'Playlist name', preview: 'Preview', again: 'Try Again', back: 'Back' },
  'de-DE': { open: 'Playlist importieren', link: 'Playlist-URL', name: 'Playlist-Name', preview: 'Vorschau', again: 'Erneut versuchen', back: 'Zurück' },
};

for (const [locale, words] of Object.entries(WORDS)) {
  test.describe(locale, () => {
    test.use({ locale });

    for (const [width, height] of [[320, 568], [390, 844], [1280, 800]] as const) {
      test(`a second press where Preview stood imports nothing, ${width} wide`, async ({ context, page }) => {
        await page.setViewportSize({ width, height });
        await freshSession(context, page, 'import-twice');
        const titles = Array.from({ length: 9 }, (_, i) => `Song ${i + 1}`);
        const sent = await stage(page, titles, [], undefined, { truncated_note: 'First 9 of 12' });
        await page.goto('/library?tab=playlists');
        await page.getByRole('button', { name: words.open, exact: true }).click();
        const dialog = page.getByRole('dialog');
        const press = async (button: string, first?: Box) => {
          const place = await boxOf(dialog.getByRole('button', { name: button, exact: true }));
          if (first) expect.soft(place).toEqual(first);
          await page.mouse.click(...middle(place));
          await expect(dialog.getByLabel(words.name)).toHaveValue('Night Walk');
          expect.soft(await buttonsAt(dialog, place)).toEqual([]);
          await page.mouse.click(...middle(place));
          return place;
        };

        await dialog.getByLabel(words.link).fill(LINK);
        const place = await press(words.preview);
        await dialog.getByRole('button', { name: words.back, exact: true }).click();
        await press(words.preview, place);

        await dialog.getByRole('button', { name: words.back, exact: true }).click();
        const field = await boxOf(dialog.getByLabel(words.link));
        await page.route('**/api/playlists/import/preview', (route) => route.fulfill({ status: 500, body: '' }), { times: 1 });
        await dialog.getByRole('button', { name: words.preview, exact: true }).click();
        const again = dialog.getByRole('button', { name: words.again, exact: true });
        await expect(again).toBeVisible();
        expect(await boxOf(dialog.getByLabel(words.link))).toEqual(field);
        await press(words.again, place);
        expect(sent).toHaveLength(0);
      });
    }
  });
}

test('a second press on Back keeps the refused songs', async ({ context, page }) => {
  await freshSession(context, page, 'import-back');
  const { dialog } = await openRefused(page);
  const back = await targetOf(dialog, 'Back');
  await page.mouse.dblclick(...middle(back));
  await expect(dialog.getByRole('button', { name: 'Review song' })).toBeVisible();
  expect((await buttonsAt(dialog, back)).filter((name) => name !== 'Close')).toEqual([]);
});

for (const [width, height] of [[320, 568], [390, 844], [1280, 800]] as const) {
  test(`Back ends right under the cross and has a whole target of its own, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'import-back-place');
    await stage(page, ['Moth Lantern', 'Wisteria']);
    const dialog = await openReview(page);
    const close = await targetOf(dialog, 'Close');
    const back = await targetOf(dialog, 'Back');
    expect(close.height).toBeGreaterThanOrEqual(43);
    expect(back.width).toBeGreaterThanOrEqual(43);
    expect(back.y + back.height - (close.y + close.height)).toBeGreaterThanOrEqual(43);
    const list = await boxOf(dialog.locator('[id$="-body"]'));
    expect(list.y, 'no song scrolls under it').toBeGreaterThanOrEqual(back.y + back.height - 1);
    const cross = await boxOf(dialog.getByRole('button', { name: 'Close', exact: true }).locator('svg'));
    const word = await boxOf(dialog.getByRole('button', { name: 'Back', exact: true }));
    // The lines of the cross end at three quarters of its box.
    expect(Math.abs(word.x + word.width - (cross.x + cross.width * 0.77))).toBeLessThanOrEqual(1.5);
  });
}

test('the songs left ticked are imported in order, once, and a refused one is tried again at its place', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'import-review');
  // The third and the sixth are the same song.
  const titles = ['Moth Lantern', 'Wisteria', 'Quiet Antenna', 'Paper Lanterns', 'Kiln Weather',
    'Quiet Antenna', 'Low Water', 'Brass Orchard', 'Cold Frame'];
  let release!: () => void;
  const sent = await stage(page, titles, [4], new Promise((resolve) => { release = resolve; }));
  const dialog = await openReview(page);
  await nextPress(page);
  await dialog.getByText('Cold Frame', { exact: true }).click();
  await expect(dialog.getByRole('checkbox', { name: /Cold Frame/ })).not.toBeChecked();
  await expect(dialog.getByText('2 in library · 6 to download')).toBeVisible();

  const button = dialog.getByRole('button', { name: 'Import 8 songs' });
  const place = await button.boundingBox();
  await button.dblclick();
  const busy = dialog.getByRole('button', { name: 'Importing...' });
  await expect(busy).toHaveAttribute('aria-disabled', 'true');
  expect(await busy.boundingBox()).toEqual(place);
  await busy.click({ force: true });
  release();
  await expect(dialog.getByRole('heading', { name: '7 of 8 songs added or queued' })).toBeFocused();
  expect(sent).toHaveLength(1);
  expect(sent[0]?.tracks.map((track) => track.title)).toEqual(titles.slice(0, 8));

  let retried: { batch_id: string; tracks: { title: string; position: number }[] } | undefined;
  await page.route('**/api/playlists/import/retry-refused', async (route) => {
    retried = (route.request().postDataJSON() as { req: typeof retried }).req;
    await route.fulfill({ json: [{ position: 4, status: 'queued' }] });
  });
  await dialog.getByRole('button', { name: 'Review song' }).click();
  await expect(dialog.getByRole('checkbox')).toHaveCount(1);
  await dialog.getByRole('button', { name: 'Try 1 song again' }).click();
  await expect(dialog.getByRole('heading', { name: '8 of 8 songs added or queued' })).toBeVisible();
  expect(retried).toMatchObject({ batch_id: 'batch-1', tracks: [{ title: 'Kiln Weather', position: 4 }] });
});

test('an import goes on when its window is closed, and the page says how it ended', async ({ context, page }) => {
  await freshSession(context, page, 'import-closed');
  let release!: () => void;
  const sent = await stage(page, ['Moth Lantern', 'Wisteria'], [], new Promise((resolve) => { release = resolve; }));
  const dialog = await openReview(page);
  await dialog.getByRole('button', { name: 'Import 2 songs' }).click();
  await expect(dialog.getByRole('button', { name: 'Importing...' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('button', { name: 'Import Playlist', exact: true })).toBeFocused();
  release();
  await expect(page.getByText('Imported "Night Walk"')).toBeVisible();
  expect(sent).toHaveLength(1);
});

test('five hundred songs of a cut playlist are all shown and can be left out at once', async ({ context, page }) => {
  await freshSession(context, page, 'import-long');
  const titles = Array.from({ length: 500 }, (_, i) => `Song ${i + 1}`);
  await stage(page, titles, [], undefined, { truncated_note: 'First 500 of 812' });
  const dialog = await openReview(page);
  await expect(dialog.getByText('Spotify · 500 songs')).toBeVisible();
  await expect(dialog.getByText('First 500 songs shown', { exact: true })).toBeVisible();
  await expect(dialog.getByRole('checkbox')).toHaveCount(500);
  // The list follows the keyboard.
  await dialog.getByRole('checkbox', { name: /Song 500/ }).focus();
  await expect(dialog.getByText('Song 500', { exact: true })).toBeInViewport({ ratio: 1 });
  await dialog.getByRole('button', { name: 'Clear selection' }).click();
  await expect(dialog.getByRole('button', { name: 'Import songs' })).toHaveAttribute('aria-disabled', 'true');
  await dialog.getByRole('button', { name: 'Select all' }).click();
  await expect(dialog.getByRole('button', { name: 'Import 500 songs' })).toBeVisible();
});

test('a playlist shared while signed out is there after signing in', async ({ page, request }) => {
  const user = uniqueUser('import-shared');
  await registerUser(request, user);
  await stage(page, ['Moth Lantern', 'Wisteria']);
  await page.route('**/api/share/resolve', (route) =>
    route.fulfill({
      json: { kind: 'collection', collection_kind: 'playlist', preview: preview(['Moth Lantern', 'Wisteria']) },
    }),
  );
  await page.goto(`/share-capture?url=${encodeURIComponent(LINK)}`);
  await page.getByPlaceholder('Enter username').fill(user.username);
  await page.getByPlaceholder('Enter password').fill(user.password);
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await expect(page).toHaveURL(/\/share-capture\?/);
  // Signing in loads the whole app again.
  await expect(page.getByLabel('Playlist name')).toHaveValue('Night Walk', { timeout: 30_000 });
  await expect(page.getByRole('button', { name: 'Import 2 songs' })).toBeVisible();
});

test('Play Now on a shared song keeps its size while the song is fetched and is sent once', async ({ context, page }) => {
  await freshSession(context, page, 'import-song');
  await page.route('**/api/share/resolve', (route) =>
    route.fulfill({
      json: { kind: 'track', platform: 'spotify', source_url: LINK, artist: 'Hollow Pines', title: 'Moth Lantern' },
    }),
  );
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const sent: unknown[] = [];
  await page.route('**/api/acquire-and-play', async (route) => {
    sent.push(route.request().postDataJSON());
    await gate;
    await route.fulfill({
      json: { request_id: 'r', status: { kind: 'started', batch_id: 'b', job_id: 'j', backend_ids: [] } },
    });
  });
  await page.goto(`/share-capture?url=${encodeURIComponent(LINK)}`);
  const play = page.getByRole('button', { name: 'Play Now', exact: true });
  const size = await play.boundingBox();
  await play.click();
  const busy = page.getByRole('button', { name: 'Preparing Track...', exact: true });
  await expect(busy).toHaveAttribute('aria-disabled', 'true');
  expect(await busy.boundingBox()).toMatchObject({ width: size?.width, height: size?.height });
  await busy.click({ force: true });
  release();
  await expect(busy).toBeVisible();
  expect(sent).toHaveLength(1);
  expect(sent[0]).toMatchObject({ req: { title: 'Moth Lantern', play_now: true } });
});

test('Add to Library on a shared song says that nobody waits to hear it', async ({ context, page }) => {
  await freshSession(context, page, 'import-song-add');
  await page.route('**/api/share/resolve', (route) =>
    route.fulfill({
      json: { kind: 'track', platform: 'spotify', source_url: LINK, artist: 'Hollow Pines', title: 'Moth Lantern' },
    }),
  );
  await page.route('**/api/acquire-and-play', (route) =>
    route.fulfill({
      json: { request_id: 'r', status: { kind: 'started', batch_id: 'b', job_id: 'j', backend_ids: [] } },
    }),
  );
  await page.goto(`/share-capture?url=${encodeURIComponent(LINK)}`);
  const asked = page.waitForRequest('**/api/acquire-and-play');
  await page.getByRole('button', { name: 'Add to Library', exact: true }).click();
  expect((await asked).postDataJSON()).toMatchObject({ req: { title: 'Moth Lantern', play_now: false } });
});

test('a song refused again says so above the button, which stays where it is', async ({ context, page }) => {
  await freshSession(context, page, 'import-again');
  const { dialog } = await openRefused(page);
  await page.route('**/api/playlists/import/retry-refused', (route) =>
    route.fulfill({ json: [{ position: 1, status: 'refused', reason: 'download_limit', can_retry: true }] }),
  );
  const again = dialog.getByRole('button', { name: 'Try 1 song again' });
  const place = await boxOf(again);
  for (let nth = 0; nth < 2; nth += 1) {
    await again.click();
    await expect(dialog.getByText("1 song still couldn't start").filter({ visible: true })).toHaveCount(1);
    expect(await boxOf(again)).toEqual(place);
  }
});

test('refused songs outlive their window and are found above the link', async ({ context, page }) => {
  await freshSession(context, page, 'import-kept');
  let release!: () => void;
  await stage(page, ['Moth Lantern', 'Wisteria'], [1], new Promise((resolve) => { release = resolve; }));
  const dialog = await openReview(page);
  await dialog.getByRole('button', { name: 'Import 2 songs' }).click();
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toBeHidden();
  release();
  const line = '"Night Walk" imported. 1 song couldn\'t start.';
  await expect(page.getByText(line)).toBeVisible();
  await page.getByRole('button', { name: 'Review song' }).click();
  await expect(dialog.getByRole('heading', { name: '1 of 2 songs added or queued' })).toBeFocused();
  await dialog.getByRole('button', { name: 'Done', exact: true }).click();

  await page.getByRole('button', { name: 'Import Playlist', exact: true }).click();
  const field = await boxOf(dialog.getByLabel('Playlist URL'));
  await expect(dialog.getByText(line)).toBeVisible();
  await dialog.getByRole('button', { name: 'Dismiss', exact: true }).click();
  await expect(dialog.getByText(line)).toBeHidden();
  expect(await boxOf(dialog.getByLabel('Playlist URL'))).toEqual(field);
  await expect(dialog.getByRole('button', { name: 'Undo', exact: true })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(dialog.getByRole('button', { name: 'Review song' })).toBeFocused();
  await dialog.getByRole('button', { name: 'Review song' }).click();
  await dialog.getByRole('button', { name: 'Review song' }).click();
  await expect(dialog.getByRole('checkbox')).toHaveCount(1);
});

test('an import belongs to the account that reviewed it', async ({ context, page }) => {
  await freshSession(context, page, 'import-account');
  const sent = await stage(page, ['Moth Lantern']);
  const asked = page.waitForRequest('**/api/playlists/import/commit');
  const dialog = await openReview(page);
  await dialog.getByRole('button', { name: 'Import 1 song' }).click();
  const body = (await asked).postDataJSON() as { req: Sent; expected_user_id: string };
  expect(body.expected_user_id).toBeTruthy();
  expect(sent).toHaveLength(1);

  const commit = (data: object) => page.request.post('/api/playlists/import/commit', { data });
  expect((await commit({ ...body, expected_user_id: 'someone-else' })).status()).toBe(403);
  // There is no Navidrome here, which only the account's own import is told.
  for (const own of [body, { req: { ...body.req, request_id: 'an-older-app' } }]) {
    expect(await (await commit(own)).text()).toContain('navidrome_not_linked');
  }
});

test('a pasted link to a single song stays in its field with the reason', async ({ context, page }) => {
  await freshSession(context, page, 'import-song-link');
  await stage(page, []);
  await page.route('**/api/playlists/import/preview', (route) => route.fulfill(refusal('invalid_input')));
  await page.goto('/library?tab=playlists');
  await page.getByRole('button', { name: 'Import Playlist', exact: true }).click();
  const dialog = page.getByRole('dialog');
  const url = 'https://open.spotify.com/track/wisteria';
  await dialog.getByLabel('Playlist URL').fill(url);
  await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
  await expect(dialog.getByText("This link doesn't lead to a playlist with songs.").filter({ visible: true })).toHaveCount(1);
  await expect(dialog.getByLabel('Playlist URL')).toHaveValue(url);
});

for (const [width, height] of [[320, 568], [390, 844], [1280, 800]] as const) {
  test(`the list and the button stay when something is in the way, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'import-way');
    const titles = Array.from({ length: 12 }, (_, i) => `Song ${i + 1}`);
    const places: Record<string, [Box, Box]> = {};
    for (const [name, extra, folder] of [
      ['ready', {}, true],
      ['unchecked', { library_checked: false }, true],
      ['no folder', {}, false],
    ] as const) {
      await page.unrouteAll();
      await stage(page, titles, [], undefined, extra);
      if (!folder) await page.route('**/api/folder', (route) => route.fulfill({ json: null }));
      const dialog = await openReview(page);
      const button = dialog.getByRole('button', { name: 'Import 12 songs' });
      await expect(button).toHaveAttribute('aria-disabled', String(name !== 'ready'));
      const list = dialog.locator('[id$="-body"]');
      places[name] = [await boxOf(list), await boxOf(button)];
    }
    expect(places.unchecked).toEqual(places.ready);
    expect(places['no folder']).toEqual(places.ready);
  });
}

for (const [width, height] of [[390, 844], [1280, 800]] as const) {
  test(`a window keeps its top while its content arrives, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'window-top');
    const later = () => {
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      return { gate, release };
    };
    const songs = later();
    const track = (n: number) => ({ share_id: `s${n}`, title: `Song ${n}`, artist: 'Hollow Pines', album: 'Night Garden', status: 'indexing' });
    await page.route('**/api/shares/batch/batch-1*', async (route) => {
      await songs.gate;
      await route.fulfill({
        json: {
          batch_id: 'batch-1', sender_username: 'Juniper', is_recipient: true, created_at: '2026-01-02T03:04:05Z',
          is_album: false, indexing_count: 12, tracks: Array.from({ length: 12 }, (_, n) => track(n)),
        },
      });
    });
    await page.goto('/shared/batch-1');
    const dialog = page.getByRole('dialog');
    const panel = dialog.locator('[id$="-panel"]');
    const close = dialog.getByRole('button', { name: 'Close', exact: true });
    const before = [await boxOf(panel), await boxOf(close)] as const;
    songs.release();
    await expect(dialog.getByText('Song 11', { exact: true })).toBeAttached();
    expect((await boxOf(panel)).y).toBe(before[0].y);
    expect((await boxOf(panel)).height).toBeGreaterThan(before[0].height);
    expect(await boxOf(close)).toEqual(before[1]);

    const link = later();
    await stage(page, Array.from({ length: 12 }, (_, n) => `Song ${n}`));
    await page.route('**/api/playlists/import/preview', async (route) => {
      await link.gate;
      await route.fallback();
    });
    await page.goto('/library?tab=playlists');
    await page.getByRole('button', { name: 'Import Playlist', exact: true }).click();
    const top = (await boxOf(panel)).y;
    await dialog.getByLabel('Playlist URL').fill(LINK);
    await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
    const button = dialog.getByRole('button', { name: 'Import songs' });
    const reading = [await boxOf(panel), await boxOf(button)] as const;
    expect(reading[0].y).toBe(top);
    link.release();
    await expect(dialog.getByRole('button', { name: 'Import 12 songs' })).toBeVisible();
    expect(await boxOf(panel)).toEqual(reading[0]);
    expect(await boxOf(dialog.getByRole('button', { name: 'Import 12 songs' }))).toEqual(reading[1]);
  });

  test(`the keyboard never leaves a song of a shared link under the button, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'share-keys');
    const titles = Array.from({ length: 40 }, (_, i) => `Song ${i + 1}`);
    await stage(page, titles);
    await page.route('**/api/share/resolve', (route) =>
      route.fulfill({ json: { kind: 'collection', collection_kind: 'playlist', preview: preview(titles) } }),
    );
    await page.goto(`/share-capture?url=${encodeURIComponent(LINK)}`);
    const button = page.getByRole('button', { name: 'Import 40 songs' });
    await expect(button).toBeVisible();
    await page.getByRole('checkbox').first().focus();
    const covered: string[] = [];
    for (let n = 0; n < 39; n += 1) {
      const row = await boxOf(page.locator('label:has(:focus)'));
      const foot = await page.locator('.sticky:has(button[aria-describedby])').boundingBox();
      if (row.y + row.height > (foot?.y ?? 0) + 1) covered.push(`row ${n + 1}: ${row.y + row.height} under ${foot?.y}`);
      await page.keyboard.press('Tab');
    }
    expect(covered).toEqual([]);
  });
}

test('a phone on its side scrolls the window as one, so the field in use stays in sight', async ({ context, page }) => {
  await page.setViewportSize({ width: 844, height: 260 });
  await freshSession(context, page, 'import-side');
  const sent = await stage(page, Array.from({ length: 12 }, (_, n) => `Song ${n}`));
  const dialog = await openReview(page);
  const name = dialog.getByLabel('Playlist name');
  await name.click();
  await name.press('End');
  await expect(name).toBeInViewport({ ratio: 1 });
  const button = dialog.getByRole('button', { name: 'Import 12 songs' });
  await button.scrollIntoViewIfNeeded();
  await expect(button).toBeInViewport({ ratio: 1 });
  await button.click();
  await expect(dialog.getByRole('heading', { name: '12 of 12 songs added or queued' })).toBeInViewport({ ratio: 1 });
  await expect(dialog.getByRole('heading', { name: 'Night Walk', exact: true })).toBeInViewport({ ratio: 1 });
  await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeInViewport({ ratio: 1 });
  expect(sent).toHaveLength(1);
});

test('focus follows the listener from the link to the songs and to songs that cannot be tried again', async ({ context, page }) => {
  await freshSession(context, page, 'import-focus');
  await stage(page, ['Moth Lantern', 'Wisteria'], [1]);
  const dialog = await openReview(page);
  await expect(dialog.getByText('Spotify · 2 songs', { exact: true })).toBeFocused();
  await dialog.getByRole('button', { name: 'Import 2 songs' }).click();
  await dialog.getByRole('button', { name: 'Review song' }).click();
  await page.route('**/api/playlists/import/retry-refused', (route) => route.fulfill(refusal('unknown_handle')));
  await dialog.getByRole('button', { name: 'Try 1 song again' }).click();
  await expect(dialog.getByRole('button', { name: 'Try 1 song again' })).toBeHidden();
  await expect(dialog.getByRole('heading', { name: "1 song couldn't start" })).toBeFocused();
});

type Words = Record<string, string | Record<string, string>>;
const wordsOf = (locale: string) =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, 'library.json'), 'utf8')) as Words;

/** Leaves an import with one refused song and comes back to the songs of the same link. */
async function reviewWithAKeptImport(page: Page, words: Words) {
  const word = (key: string) => words[key] as string;
  const button = (key: string) => page.getByRole('dialog').getByRole('button', { name: word(key), exact: true });
  const counted = (key: string) => page.getByRole('dialog').getByRole('button', { name: (words[key] as Record<string, string>).one ?? '', exact: true });
  const dialog = page.getByRole('dialog');
  const look = async () => {
    await dialog.getByLabel(word('playlists.url_label')).fill(LINK);
    await button('playlists.preview_btn').click();
    await expect(dialog.getByLabel(word('playlists.name_label'))).toHaveValue('Night Walk');
  };
  const open = async () => {
    await page.getByRole('button', { name: word('playlists.import_title'), exact: true }).click();
    await look();
  };
  await stage(page, ['Moth Lantern', 'Wisteria', 'Low Water'], [1]);
  await page.goto('/library?tab=playlists');
  await open();
  await dialog.locator('button[aria-describedby]').click();
  await expect(counted('playlists.review_open_refused')).toBeVisible();
  await button('modal.close').click();
  await open();
  return { dialog, word, button, counted, look };
}

for (const locale of ['en', 'de', 'fr', 'es', 'ru']) {
  test.describe(`a kept import, ${locale}`, () => {
    test.use({ locale });

    test('a second press on Back never dismisses the songs that could not start', async ({ context, page }) => {
      await page.setViewportSize({ width: 320, height: 568 });
      await freshSession(context, page, 'import-kept-back');
      const { dialog, word, button, counted, look } = await reviewWithAKeptImport(page, wordsOf(locale));
      expect(word('modal.dismiss')).not.toBe(word('modal.close'));
      for (const [width, height] of [[320, 568], [390, 844], [1280, 800]] as const) {
        await page.setViewportSize({ width, height });
        const back = await targetOf(dialog, word('modal.back'));
        for (const y of [back.y + back.height / 2, back.y + back.height - 2]) {
          await page.mouse.dblclick(back.x + back.width / 2, y);
          await expect(dialog.getByLabel(word('playlists.url_label'))).toBeVisible();
          // Close is round and stands where it stood, so it only reaches into the corner of the box.
          const there = (await buttonsAt(dialog, back)).filter((name) => name !== word('modal.close'));
          expect.soft(there, `${width} wide`).toEqual([]);
          await expect(button('modal.dismiss')).toBeVisible();
          await look();
        }
        await button('modal.back').click();
        const [review, dismiss] = [await boxOf(counted('playlists.review_open_refused')), await boxOf(button('modal.dismiss'))];
        expect.soft(dismiss.y, `on one line, ${width} wide`).toBe(review.y);
        expect.soft(dismiss.x).toBeGreaterThan(review.x + review.width + 16);
        const targets = [await targetOf(dialog, word('modal.dismiss')), await targetOf(dialog, await counted('playlists.review_open_refused').innerText())];
        for (const target of targets) expect.soft(target.height, `${width} wide`).toBeGreaterThanOrEqual(43);
        await look();
      }
    });
  });
}

for (const [width, height] of [[320, 568], [390, 844], [1280, 800]] as const) {
  test(`a second quick press after Preview or Review song unticks nothing, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'import-quick');
    await stage(page, ['Moth Lantern', 'Wisteria', 'Low Water'], [1]);
    const dialog = await openReview(page);
    const back = dialog.getByRole('button', { name: 'Back', exact: true });
    const row = dialog.getByText('Moth Lantern', { exact: true });
    const songs = middle(await boxOf(row));
    await back.click();
    // Wherever Preview stands, the second press comes on the first song.
    await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
    await expect(row).toBeVisible();
    await page.mouse.click(...songs);
    await expect(dialog.getByRole('button', { name: 'Import 3 songs' })).toBeVisible();
    await expect(dialog.getByRole('checkbox', { name: /Moth Lantern/ })).toBeChecked();
    await nextPress(page);
    await page.mouse.click(...songs);
    await dialog.getByText('Low Water', { exact: true }).click();
    await dialog.getByText('Low Water', { exact: true }).click();
    await expect(dialog.getByRole('button', { name: 'Import 2 songs' })).toBeVisible();
    await row.click();

    await dialog.getByRole('button', { name: 'Import 3 songs' }).click();
    await dialog.getByRole('button', { name: 'Review song' }).dblclick();
    await expect(dialog.getByRole('button', { name: 'Try 1 song again' })).toBeVisible();
    await expect(dialog.getByRole('checkbox', { name: /Wisteria/ })).toBeChecked();
  });
}

test('a second try of refused songs takes the reason away until it failed too', async ({ context, page }) => {
  await freshSession(context, page, 'import-away');
  const { dialog } = await openRefused(page);
  let release!: () => void;
  let gate = Promise.resolve();
  await page.route('**/api/playlists/import/retry-refused', async (route) => {
    await gate;
    await route.fulfill(refusal('navidrome_unreachable'));
  });
  const reason = dialog.getByRole('status').getByText('That did not work. Try again.');
  const again = dialog.getByRole('button', { name: 'Try 1 song again' });
  await again.click();
  await expect(reason).toBeVisible();
  gate = new Promise((resolve) => { release = resolve; });
  await again.click();
  await expect(dialog.getByRole('button', { name: 'Trying again...' })).toBeVisible();
  await expect(reason).toBeHidden();
  release();
  await expect(reason).toBeVisible();
});

test('a page of another account becomes theirs instead of importing', async ({ context, page }) => {
  await freshSession(context, page, 'import-other');
  await stage(page, ['Moth Lantern']);
  const dialog = await openReview(page);
  await page.unroute('**/api/playlists/import/commit');
  const other = uniqueUser('other');
  await registerUser(context.request, other);
  await loginViaApi(context, other);
  const answered = page.waitForResponse('**/api/playlists/import/commit');
  await dialog.getByRole('button', { name: 'Import 1 song' }).click();
  expect((await answered).status()).toBe(403);
  await expect(page.getByText(other.username).first()).toBeVisible();
  await expect(dialog).toHaveCount(0);
});

for (const [width, height] of [[844, 390], [667, 375], [568, 320]] as const) {
  test(`every step starts at its top on a phone on its side, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'import-side-steps');
    const titles = Array.from({ length: 12 }, (_, n) => `Song ${n}`);
    await stage(page, titles, titles.map((_, n) => n).slice(1));
    const dialog = await openReview(page);
    const starts = async (step: string, name: string, back: boolean) => {
      await expect(dialog.getByRole('heading', { name, exact: true }), step).toBeInViewport({ ratio: 1 });
      await expect(dialog.getByRole('button', { name: 'Close', exact: true }), step).toBeInViewport({ ratio: 1 });
      if (back) await expect(dialog.getByRole('button', { name: 'Back', exact: true }), step).toBeInViewport({ ratio: 1 });
    };
    await dialog.getByRole('button', { name: 'Import 12 songs' }).click();
    await expect(dialog.getByRole('heading', { name: '1 of 12 songs added or queued' })).toBeFocused();
    await starts('result', 'Night Walk', false);
    await dialog.getByRole('button', { name: 'Review songs' }).click();
    await expect(dialog.getByRole('heading', { name: "11 songs couldn't start" })).toBeFocused();
    await starts('refused songs', 'Night Walk', true);
    await page.route('**/api/playlists/import/retry-refused', (route) => route.fulfill(refusal('unknown_handle')));
    await dialog.getByRole('button', { name: 'Try 11 songs again' }).click();
    await expect(dialog.getByText('This import is no longer kept.')).toBeVisible();
    await starts('songs that cannot be tried again', 'Night Walk', true);
  });
}

/** Leaves only the rules of a browser that cannot tell whether a box is scrolled. */
async function withoutScrollTimelines(page: Page) {
  const left = await page.evaluate(() => {
    let taken = 0;
    const clean = (rules: CSSRuleList, drop: (at: number) => void) => {
      for (let at = rules.length - 1; at >= 0; at -= 1) {
        const rule = rules[at];
        if (rule instanceof CSSSupportsRule && rule.conditionText.includes('animation-timeline')) {
          drop(at);
          taken += 1;
        } else if (rule instanceof CSSGroupingRule || rule instanceof CSSStyleRule) {
          clean(rule.cssRules, (nested) => rule.deleteRule(nested));
        }
      }
    };
    for (const sheet of Array.from(document.styleSheets)) clean(sheet.cssRules, (at) => sheet.deleteRule(at));
    return taken;
  });
  expect(left).toBeGreaterThan(0);
}

interface Fades {
  top: number;
  bottom: number;
  body: Box;
}

const fadesOf = (dialog: Locator): Promise<Fades> =>
  dialog.locator('[id$="-body"]').evaluate((node) => {
    const style = getComputedStyle(node);
    const { x, y, width, height } = node.getBoundingClientRect();
    const px = (name: string) => {
      const probe = document.createElement('i');
      probe.style.cssText = `position:absolute;height:${style.getPropertyValue(name)}`;
      node.append(probe);
      const found = probe.getBoundingClientRect().height;
      probe.remove();
      return found;
    };
    return { top: px('--fade-top'), bottom: px('--fade-bottom'), body: { x, y, width, height } };
  });

/** Scrolls the box and waits until its fades have followed. */
const scrollBox = (box: Locator, top: number) =>
  box.evaluate((node, to) => new Promise<void>((done) => {
    node.scrollTo(0, to);
    requestAnimationFrame(() => requestAnimationFrame(() => { done(); }));
  }), top);

for (const [width, height] of [[390, 844], [1280, 800]] as const) {
  test(`the fades of a window darken nothing at its ends, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'window-fades');
    await stage(page, Array.from({ length: 40 }, (_, n) => `Song ${n}`));
    await page.goto('/library?tab=playlists');
    await page.getByRole('button', { name: 'Import Playlist', exact: true }).click();
    const dialog = page.getByRole('dialog');
    const list = dialog.locator('[id$="-body"]');
    const preview = dialog.getByRole('button', { name: 'Preview', exact: true });
    const label = dialog.getByText('Playlist name', { exact: true });
    const clear = async (first: Locator, last: Locator) => {
      await scrollBox(list, 0);
      const [top, { body, top: above }] = [await boxOf(first), await fadesOf(dialog)];
      expect(top.y).toBeGreaterThanOrEqual(body.y + above);
      await scrollBox(list, 1e6);
      const [end, { bottom }] = [await boxOf(last), await fadesOf(dialog)];
      expect(end.y + end.height).toBeLessThanOrEqual(body.y + body.height - bottom);
    };
    for (const forced of [false, true]) {
      if (forced) await withoutScrollTimelines(page);
      await clear(dialog.getByText('Playlist URL', { exact: true }), preview);
      await dialog.getByLabel('Playlist URL').fill(LINK);
      await preview.click();
      await clear(label, dialog.getByText('Song 39', { exact: true }));

      // Half scrolled, nothing is cut without a fade, and Back is still the only thing at its place.
      const back = await targetOf(dialog, 'Back');
      await scrollBox(list, 400);
      const fades = await fadesOf(dialog);
      expect.soft(fades.top).toBeGreaterThanOrEqual(16);
      expect.soft(fades.bottom).toBeGreaterThanOrEqual(16);
      expect(await targetOf(dialog, 'Back')).toEqual(back);
      await dialog.getByRole('button', { name: 'Back', exact: true }).click();
    }
  });

  test(`a short step after a scrolled list shows its first line whole, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'window-short');
    await stage(page, Array.from({ length: 40 }, (_, n) => `Song ${n}`), [4]);
    const dialog = await openReview(page);
    await scrollBox(dialog.locator('[id$="-body"]'), 400);
    expect((await fadesOf(dialog)).top).toBeGreaterThanOrEqual(16);
    await dialog.getByRole('button', { name: 'Import 40 songs' }).click();
    await expect(dialog.getByText('39 of 40 songs added or queued')).toBeVisible();
    await expect.poll(async () => (await fadesOf(dialog)).top).toBe(0);
  });

  for (const pointer of ['mouse', 'touch'] as const) {
    test.describe(pointer, () => {
      test.use({ hasTouch: pointer === 'touch' });
      const press = (page: Page, x: number, y: number) =>
        pointer === 'touch' ? page.touchscreen.tap(x, y) : page.mouse.click(x, y);

      test(`a press on a song at the edge of the list moves nothing, ${pointer}, ${width} wide`, async ({ context, page }) => {
        await page.setViewportSize({ width, height });
        await freshSession(context, page, 'window-press');
        await stage(page, Array.from({ length: 30 }, (_, n) => `Song ${n}`));
        const dialog = await openReview(page);
        await nextPress(page);
        const body = dialog.locator('[id$="-body"]');
        await scrollBox(body, 300);
        await pressEdgeSongs(body, (x, y) => press(page, x, y));
      });

      test(`a press on a song of a shared link moves nothing, ${pointer}, ${width} wide`, async ({ context, page }) => {
        await page.setViewportSize({ width, height });
        await freshSession(context, page, 'share-press');
        const titles = Array.from({ length: 40 }, (_, n) => `Song ${n}`);
        await stage(page, titles);
        await page.route('**/api/share/resolve', (route) =>
          route.fulfill({ json: { kind: 'collection', collection_kind: 'playlist', preview: preview(titles) } }),
        );
        await page.goto(`/share-capture?url=${encodeURIComponent(LINK)}`);
        await expect(page.getByRole('button', { name: 'Import 40 songs' })).toBeVisible();
        await nextPress(page);
        const list = page.locator('label:has(input[type=checkbox])').first().locator('xpath=ancestor::ul[1]');
        await list.evaluate((node) => {
          let box = node.parentElement;
          while (box && !(box.scrollHeight > box.clientHeight && /auto|scroll/.test(getComputedStyle(box).overflowY))) box = box.parentElement;
          (box ?? document.scrollingElement!).scrollTop = 600;
        });
        await pressEdgeSongs(list, (x, y) => press(page, x, y));
      });
    });
  }

  test(`the keyboard never leaves a song of the window in its fades, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await freshSession(context, page, 'window-keys');
    await stage(page, Array.from({ length: 30 }, (_, n) => `Song ${n}`));
    const dialog = await openReview(page);
    await dialog.getByRole('checkbox').first().focus();
    const covered: string[] = [];
    for (const key of ['Tab', 'Shift+Tab']) {
      for (let n = 0; n < 29; n += 1) {
        const row = await boxOf(dialog.locator('label:has(:focus)'));
        const { top, bottom, body } = await fadesOf(dialog);
        if (row.y < body.y + top - 1) covered.push(`${key} ${n}: ${row.y} above ${body.y + top}`);
        if (row.y + row.height > body.y + body.height - bottom + 1) covered.push(`${key} ${n}: ${row.y + row.height} below ${body.y + body.height - bottom}`);
        await page.keyboard.press(key);
      }
    }
    expect(covered).toEqual([]);
  });
}
