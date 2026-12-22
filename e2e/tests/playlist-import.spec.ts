// The review of a playlist import: which songs are sent and in which order, what the window
// does while an import runs, refused songs, and a shared link opened while signed out.

import { expect, test, type Locator, type Page, type Route } from '@playwright/test';
import { freshSession, registerUser, uniqueUser } from '../helpers/app.js';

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
  await stage(page, ['Moth Lantern', 'Wisteria'], [1]);
  const dialog = await openReview(page);
  await dialog.getByRole('button', { name: 'Import 2 songs' }).click();
  await dialog.getByRole('button', { name: 'Review song' }).click();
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
  await expect(dialog.getByText('Spotify · First 500 songs shown')).toBeVisible();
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
  await expect(page.getByLabel('Playlist name')).toHaveValue('Night Walk');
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
  let sent = 0;
  await page.route('**/api/acquire-and-play', async (route) => {
    sent += 1;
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
  expect(sent).toBe(1);
});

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
}
