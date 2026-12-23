// The review of a playlist import: which songs are sent and in which order, what the window
// does while an import runs, refused songs, and a shared link opened while signed out.

import { expect, test, type Page, type Route } from '@playwright/test';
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
