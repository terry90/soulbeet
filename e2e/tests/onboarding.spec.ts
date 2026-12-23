// The guide on Home (/) while the library has no songs: one card and one row for each other
// way, the playlist link and its hand-over to the import, the folder import with its default
// and its external path, the assistant with its address and prompt, songs on their way, when the
// guide makes way, the empty Library, Skip and Show again, and small screens.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Locator, type Page, type WebSocketRoute } from '@playwright/test';
import { freshSession, loginViaApi, registerUser, uniqueUser } from '../helpers/app.js';
import { e2eRoot, navidromeEnabled } from '../helpers/env.js';

const GUIDE = 'Your first songs';
const MCP_METADATA = '**/.well-known/oauth-protected-resource/mcp';
const HOSTED_MCP = 'https://music.example.com/mcp';
const PLAYLIST = 'Import a playlist';
const DISK = 'New import';
const ASSISTANT = 'Ask an AI assistant';

const card = (page: Page, way: string) => page.getByRole('heading', { name: way, exact: true });

/** Without Navidrome the guide starts with the folder import, else with the playlist. */
async function openWay(page: Page, way: string): Promise<Locator> {
  // Its title, and with it its name, changes while songs arrive.
  const guide = page
    .getByRole('region')
    .filter({ has: page.getByRole('heading', { name: 'More ways to start' }) });
  await expect(guide).toBeVisible();
  const row = guide.getByRole('button', { name: way, exact: true });
  if (await row.isVisible()) await row.click();
  await expect(card(page, way)).toBeVisible();
  return guide;
}

/** Takes the live updates of the page over and gives back how to send it one. */
async function stageUpdates(page: Page): Promise<(event: object) => void> {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    sockets.push(socket);
    socket.send(Buffer.from(JSON.stringify({ Snapshot: [] })));
  });
  return (event) => {
    for (const socket of sockets) socket.send(Buffer.from(JSON.stringify(event)));
  };
}

/** What the server sends when an import starts, here or in another window. */
const folderImport = (() => {
  const now = '2026-12-01T10:00:00Z';
  const batch = {
    id: 'batch-1', user_id: 'u', target_folder_id: 'music', target_path: '/music/library',
    source_path: '/music/library', mode: 'register_as_is', status: 'running', total_units: 2,
    total_files: 18, completed_units: 0, imported_units: 0, needs_decision_units: 0,
    skipped_units: 0, failed_units: 0, already_indexed_files: 0, origin: 'ui', error: null,
    created_at: now, updated_at: now, finished_at: null,
  };
  return { LibraryImport: { batch, latest_item: null } };
})();

/** The newest albums as `albums()` gives them at each request; `null` is a failed one. */
async function stageNewest(page: Page, albums: () => string[] | null) {
  await page.route('**/rest/getAlbumList2*', (route) => {
    if (new URL(route.request().url()).searchParams.get('type') !== 'newest') return route.fallback();
    const names = albums();
    if (!names) return route.fulfill({ status: 503 });
    const album = names.map((name, id) => ({ id: `new-${id}`, name, artist: 'New Artist', songCount: 6 }));
    return route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2: { album } } },
    });
  });
}

let revision = 0;
/** Tells the page that the library changed and waits until it has asked for the newest albums. */
async function changeLibrary(page: Page, tell: (event: object) => void) {
  const asked = page.waitForResponse((response) => response.url().includes('type=newest'));
  tell({ DomainChanged: { domain: 'library', rev: ++revision } });
  await asked;
}

async function stageConnectedLibrary(page: Page, unplayed?: string) {
  await page.route('**/api/system/health', (route) =>
    route.fulfill({ json: { downloader_online: true, navidrome_online: true } }),
  );
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) {
      await route.fulfill({ response });
      return;
    }
    const me = (await response.json()) as Record<string, unknown>;
    await route.fulfill({
      response,
      json: { ...me, navidrome_status: 'Connected' },
    });
  });
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) {
      await route.fulfill({ response });
      return;
    }
    const boot = (await response.json()) as Record<string, unknown>;
    await route.fulfill({
      response,
      json: {
        ...boot,
        navidrome: {
          base_url: '/api/navidrome-proxy',
          username: typeof boot.username === 'string' ? boot.username : 'listener',
          subsonic_salt: 'empty-salt',
          subsonic_token: 'empty-token',
          api_version: '1.16.1',
          client_name: 'Soulbeet',
          server_version: '0.55.0',
        },
      },
    });
  });
  await page.route('**/rest/getPlaylists*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', playlists: {} } },
    }),
  );
  await page.route('**/rest/getAlbumList2*', (route) => {
    const params = new URL(route.request().url()).searchParams;
    const albumList2 = params.get('type') === 'newest' && unplayed
      ? { album: [{ id: 'unplayed-album', name: unplayed, artist: 'New Artist', songCount: 6 }] }
      : {};
    return route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2 } },
    });
  });
  await page.route('**/rest/getStarred2*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', starred2: {} } },
    }),
  );
  await page.route('**/rest/getArtists*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', artists: {} } },
    }),
  );
  await page.route('**/api/navidrome/library-songs*', (route) =>
    route.fulfill({
      json: { songs: [], total: 0 },
    }),
  );
}

async function stageHostedAssistant(page: Page) {
  await page.route(MCP_METADATA, (route) => route.fulfill({ json: { resource: HOSTED_MCP } }));
}

function scanPreview(source: string | null, indexed = false) {
  const personal = '/music/library';
  const inPlace = !source || source === personal || source.startsWith(personal + '/');
  return {
    source_path: source ?? personal,
    target_path: personal,
    in_place: inPlace,
    total_units: indexed ? 0 : 2,
    album_units: indexed ? 0 : 2,
    singleton_units: 0,
    total_files: indexed ? 0 : 18,
    already_indexed_files: indexed ? 18 : 0,
    sample_units: [],
    enrich_total_units: inPlace ? 2 : 0,
    enrich_album_units: inPlace ? 2 : 0,
    enrich_singleton_units: 0,
    enrich_total_files: inPlace ? 18 : 0,
  };
}

test('shows one card and gives every other way a row that swaps places with it', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'onboarding-ways');

  const guide = page.getByRole('region', { name: GUIDE });
  await expect(guide.getByRole('heading', { name: GUIDE, level: 1 })).toBeVisible();
  // Standalone installs (NAVIDROME_URL unset) start with the folder import.
  const [first, other] = navidromeEnabled ? [PLAYLIST, DISK] : [DISK, PLAYLIST];
  const ways = guide.getByRole('listitem');
  await expect(card(page, first)).toBeVisible();
  await expect(ways).toHaveText([other, 'Find a song', ASSISTANT]);
  if (!navidromeEnabled) {
    await openWay(page, PLAYLIST);
    await expect(guide.getByText(/Your server needs Navidrome to save playlists/)).toBeVisible();
    await expect(guide.getByRole('button', { name: 'Open Settings' })).toBeHidden();
    await openWay(page, DISK);
  }

  await guide.getByRole('button', { name: other, exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(card(page, other)).toBeFocused();
  await expect(ways).toHaveText([first, 'Find a song', ASSISTANT]);

  await openWay(page, ASSISTANT);
  await expect(card(page, ASSISTANT)).toBeFocused();
  await expect(ways).toHaveText([DISK, 'Find a song', PLAYLIST]);
});

test('validates empty playlist URL inline and hands off entered URL to Import Playlist modal', async ({
  context,
  page,
}) => {
  const playlistUrl = 'https://open.spotify.com/playlist/37i9dQZF1DX4dyzvuaRJ0n';
  const previews: (string | undefined)[] = [];

  await page.route('**/api/playlists/import/preview', async (route) => {
    const body = route.request().postDataJSON() as { url?: string } | null;
    previews.push(body?.url);
    await route.fulfill({
      status: 400,
      contentType: 'application/json',
      body: JSON.stringify({ message: 'Preview stubbed for onboarding modal handoff test' }),
    });
  });

  await freshSession(context, page, 'onboarding-playlist');
  const panel = await openWay(page, PLAYLIST);
  const previewBtn = panel.getByRole('button', { name: 'Preview tracks' });

  await previewBtn.click();
  await expect(panel.getByRole('alert')).toHaveText(
    'Paste a public Spotify, YouTube Music, Deezer, or ListenBrainz playlist link first.',
  );
  await expect(page.getByRole('dialog')).toHaveCount(0);

  const urlInput = panel.getByRole('textbox', { name: 'Public playlist link' });
  await expect(urlInput).toBeFocused();
  await urlInput.fill(playlistUrl);
  await expect(panel.getByRole('alert')).toHaveCount(0);
  await previewBtn.click();

  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('heading', { name: 'Import Playlist', exact: true })).toBeVisible();
  await expect(dialog.getByLabel('Playlist URL')).toHaveValue(playlistUrl);
  await expect(dialog.getByText('Something went wrong. Try again.')).toBeVisible();
  await expect(dialog.getByText('Preview stubbed')).toHaveCount(0);
  expect(previews).toEqual([playlistUrl]);

  await expect(dialog.getByRole('button', { name: 'Try Again', exact: true })).toBeEnabled();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();

  // What was typed stays after the failure, a look at the other ways and a turned phone.
  await expect(urlInput).toHaveValue(playlistUrl);
  await openWay(page, DISK);
  await openWay(page, ASSISTANT);
  await page.setViewportSize({ width: 844, height: 390 });
  await openWay(page, PLAYLIST);
  await expect(urlInput).toHaveValue(playlistUrl);
  expect(previews).toHaveLength(1);
});

test('a late automatic preview cannot replace the edited playlist or its queued tracks', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  const firstUrl = 'https://open.spotify.com/playlist/first';
  const secondUrl = 'https://open.spotify.com/playlist/second';
  let releaseFirst!: () => void;
  const gate = new Promise<void>((resolve) => { releaseFirst = resolve; });
  let committed = false;
  await page.route('**/api/playlists/import/preview', async (route) => {
    const { url } = route.request().postDataJSON() as { url: string };
    if (url === firstUrl) await gate;
    const name = url === secondUrl ? 'Replacement' : 'Original';
    await route.fulfill({
      json: {
        platform: 'spotify',
        source_url: url,
        title: name,
        library_checked: true,
        tracks: [{ index: 0, artist: 'Example', title: name + ' track', match_status: 'missing' }],
      },
    });
  });
  await page.route('**/api/playlists/import/commit', async (route) => {
    committed = true;
    await route.fulfill({
      json: {
        batch_id: 'import-2',
        playlist_id: 'pl-2',
        playlist_name: 'Replacement',
        already_in_library: 0,
        queued_for_download: 1,
        already_running: 0,
        refused: 0,
      },
    });
  });
  await page.route('**/api/library-import/active*', (route) =>
    route.fulfill({
      json: {
        library_batch_id: null,
        playlist_job_ids: committed ? ['job-2'] : [],
        has_direct_playlist_jobs: committed,
      },
    }),
  );
  await freshSession(context, page, 'onboarding-preview');
  await expect(page.getByRole('heading', { name: GUIDE })).toBeVisible();
  await page.getByRole('textbox', { name: 'Public playlist link' }).fill(firstUrl);
  const started = page.waitForRequest('**/api/playlists/import/preview');
  await page.getByRole('button', { name: 'Preview tracks' }).click();
  const dialog = page.getByRole('dialog');
  try {
    expect((await started).postDataJSON()).toMatchObject({ url: firstUrl });
    await dialog.getByRole('button', { name: 'Back', exact: true }).click();
    await dialog.getByLabel('Playlist URL').fill(secondUrl);
    await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
    await expect(dialog.getByLabel('Playlist name')).toHaveValue('Replacement');
    const original = page.waitForResponse('**/api/playlists/import/preview');
    releaseFirst();
    await (await original).finished();
    await expect(dialog.getByRole('checkbox', { name: /Replacement track/ })).toBeChecked();
    const commit = page.waitForRequest('**/api/playlists/import/commit');
    await dialog.getByRole('button', { name: 'Import 1 song' }).click();
    expect((await commit).postDataJSON()).toMatchObject({
      req: { target: { name: 'Replacement' }, tracks: [{ title: 'Replacement track' }] },
    });
    await dialog.getByRole('button', { name: 'Done', exact: true }).click();
    // The playlist search is already active before the first transfer appears.
    await expect(page.getByRole('heading', { name: '1 song is being added' })).toBeVisible();
    await page.getByRole('button', { name: 'View Activity', exact: true }).click();
    await expect(page).toHaveURL(/\/activity\?tab=imports/);
  } finally {
    releaseFirst();
  }
});

test('leaves personal files untouched and only forces a copy for a confirmed external folder', async ({
  context,
  page,
}) => {
  await page.route('**/api/library-import/scan', (route) => {
    const { source_path } = route.request().postDataJSON() as { source_path: string | null };
    return route.fulfill({ json: scanPreview(source_path) });
  });

  await freshSession(context, page, 'onboarding-disk');
  const panel = await openWay(page, DISK);
  const organizeRadio = panel.getByRole('radio', { name: /Tag & organize/i });
  const inPlaceRadio = panel.getByRole('radio', { name: /Tag in place/i });
  const asIsRadio = panel.getByRole('radio', { name: /Leave files untouched/i });
  const scanBtn = panel.getByRole('button', { name: 'Scan & review files', exact: true });

  await expect(asIsRadio).toBeChecked();
  await expect(inPlaceRadio).not.toBeChecked();
  await expect(organizeRadio).not.toBeChecked();
  await expect(inPlaceRadio).toBeEnabled();
  await expect(asIsRadio).toBeEnabled();

  await panel.getByRole('button', { name: 'Use another folder', exact: true }).click();
  await expect(inPlaceRadio).toBeDisabled();
  await expect(asIsRadio).toBeDisabled();
  await expect(organizeRadio).toHaveAttribute('aria-checked', 'true');

  // Blank external folder should show inline validation instead of silently scanning personal folder.
  await scanBtn.click();
  await expect(
    panel.getByText('Enter a folder path first.', { exact: true }),
  ).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  const externalInput = panel.getByRole('textbox', { name: 'Source folder path on disk' });
  await externalInput.fill('/music/my-rips');
  await scanBtn.click();

  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(
    dialog.getByRole('heading', { name: 'New import', exact: true }),
  ).toBeVisible();
  await expect(dialog.getByLabel('Source folder path')).toHaveValue('/music/my-rips');
  await expect(dialog.getByRole('radio', { name: /Tag & organize/i })).toBeChecked();
  await expect(dialog.getByText(/External folders always copy/)).toBeVisible();
  await expect(dialog.getByRole('radio', { name: /Tag In-Place/i })).toBeDisabled();

  await dialog.getByLabel('Source folder path').fill('/music/library/rips');
  await expect(dialog.getByRole('button', { name: 'Start Import' })).toBeDisabled();
  await expect(dialog.getByText(/External folders always copy/)).toBeHidden();
  await dialog.getByRole('button', { name: 'Rescan', exact: true }).click();
  await expect(dialog.getByText('Source: /music/library/rips')).toBeVisible();
  await expect(dialog.getByRole('radio', { name: /Leave files untouched/i })).toBeChecked();
  await dialog.getByRole('radio', { name: /Tag & organize/i }).check();
  await expect(dialog.getByText(/may reset Navidrome play counts or ratings/)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();

  await panel.getByRole('button', { name: 'Use my folder', exact: true }).click();
  await expect(inPlaceRadio).toBeEnabled();
  await expect(asIsRadio).toBeChecked();
  await asIsRadio.press('ArrowRight');
  await expect(inPlaceRadio).toBeChecked();

  await scanBtn.click();

  await expect(dialog).toBeVisible();
  await expect(
    dialog.getByRole('heading', { name: 'New import', exact: true }),
  ).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Start Import' })).toBeEnabled();
  await expect(dialog.getByRole('radio', { name: /Tag In-Place/i })).toBeChecked();

  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
});

test('a fully indexed folder requires an explicit choice to update tags', async ({
  context,
  page,
}) => {
  await page.route('**/api/library-import/scan', (route) =>
    route.fulfill({ json: scanPreview(null, true) }),
  );
  await freshSession(context, page, 'onboarding-register');
  const panel = await openWay(page, DISK);
  await expect(panel.getByRole('radio', { name: /Leave files untouched/i })).toBeChecked();
  await panel.getByRole('button', { name: 'Scan & review files' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByText('Everything is already indexed')).toBeVisible();
  await expect(dialog.getByRole('radio', { name: /Leave files untouched/i })).toBeChecked();
  await expect(dialog.getByRole('button', { name: 'Start Import' })).toBeDisabled();
  await expect(dialog.getByRole('button', { name: 'Start Enrich' })).toBeHidden();
  await dialog.getByRole('radio', { name: /Re-tag & Enrich Existing Library/i }).check();
  await expect(dialog.getByRole('button', { name: 'Start Enrich' })).toBeEnabled();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
});

test('a stale tab cannot scan or tag another listener’s personal folder', async ({ context, page }) => {
  await freshSession(context, page, 'onboarding-stale');
  await page.route('**/api/library-import/scan', (route) =>
    route.fulfill({ json: scanPreview(null) }),
  );
  await openWay(page, DISK);
  const scan = page.getByRole('button', { name: 'Scan & review files' });
  await scan.click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('radio', { name: /Tag In-Place/i }).check();
  await expect(dialog.getByRole('button', { name: 'Start Import' })).toBeEnabled();
  await page.unroute('**/api/library-import/scan');

  const second = uniqueUser('second');
  await context.clearCookies();
  await registerUser(context.request, second);
  await loginViaApi(context, second);
  const [start] = await Promise.all([
    page.waitForResponse('**/api/library-import/start'),
    dialog.getByRole('button', { name: 'Start Import' }).click(),
  ]);
  expect(start.status()).toBe(403);
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  const [rescan] = await Promise.all([
    page.waitForResponse('**/api/library-import/scan'),
    scan.click(),
  ]);
  expect(rescan.status()).toBe(403);
  const batches = await context.request.get('/api/library-import/batches');
  expect(await batches.json()).toEqual([]);
});

test('shows MCP URL, copies URL & prompt, switches clients/vibes, and opens Connected Apps', async ({
  context,
  page,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await stageHostedAssistant(page);
  await freshSession(context, page, 'onboarding-mcp');
  const panel = await openWay(page, ASSISTANT);
  await expect(panel.getByText(HOSTED_MCP, { exact: true })).toBeVisible();

  await panel.getByRole('button', { name: 'Copy', exact: true }).click();
  await expect(panel.getByRole('button', { name: 'Copied', exact: true })).toBeVisible();

  const clientList = panel.getByRole('tablist', { name: 'AI assistant' });
  await expect(clientList.getByRole('tab', { name: 'Claude', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await expect(panel.getByText(/Add custom connector/)).toBeVisible();

  await clientList.getByRole('tab', { name: 'ChatGPT', exact: true }).click();
  await expect(panel.getByText(/Add custom MCP server/)).toBeVisible();

  await clientList.getByRole('tab', { name: 'Cursor', exact: true }).click();
  await expect(panel.getByText(/mcp\.json/)).toBeVisible();

  await clientList.getByRole('tab', { name: 'Claude', exact: true }).click();
  await expect(panel.getByText(/Add custom connector/)).toBeVisible();

  const promptBox = panel.getByRole('textbox', {
    name: 'Editable starter prompt for your AI assistant',
  });
  await expect(promptBox).toHaveValue(/Midnight Studio/);
  await expect(promptBox).not.toHaveValue(/playlist/i);

  await panel.getByRole('button', { name: '90s Trip-Hop', exact: true }).click();
  await expect(promptBox).toHaveValue(/90s Bristol Rain/);

  await panel.getByRole('button', { name: 'Morning Acoustic', exact: true }).click();
  await expect(promptBox).toHaveValue(/Morning Coffee/);

  await panel.getByRole('button', { name: 'My 3 Favorite Artists', exact: true }).click();
  await expect(promptBox).toHaveValue(/First Spin/);

  await promptBox.fill('Build a 10-track starter playlist called "First Spin" of warm ambient.');
  await expect(promptBox).toHaveValue(
    'Build a 10-track starter playlist called "First Spin" of warm ambient.',
  );

  await panel.getByRole('button', { name: 'Copy prompt', exact: true }).click();
  await expect(panel.getByRole('button', { name: 'Prompt copied', exact: true })).toBeVisible();

  await panel.getByRole('button', { name: 'Connected Apps', exact: true }).click();
  await expect(page).toHaveURL(/\/settings\?tab=account/);
  await expect(page.getByText(HOSTED_MCP, { exact: true })).toBeVisible();
});

test('unavailable and loopback addresses stay hidden from hosted assistants', async ({
  context,
  page,
}) => {
  const local = 'http://127.0.0.1:9765/mcp';
  let ready = false;
  await page.route(MCP_METADATA, (route) => ready
    ? route.fulfill({ json: { resource: local } })
    : route.fulfill({ status: 503, json: { error: 'mcp_unavailable' } }),
  );
  await freshSession(context, page, 'onboarding-local-assistant');
  const panel = await openWay(page, ASSISTANT);
  await expect(panel.getByRole('alert')).toContainText('Sign-in for assistants is paused');
  await expect(panel.getByRole('button', { name: 'Copy', exact: true })).toBeHidden();
  ready = true;
  await panel.getByRole('button', { name: 'Retry' }).click();
  await expect(panel.getByRole('alert')).toContainText('need a public, secure address');
  await expect(panel.getByText(local, { exact: true })).toBeHidden();
  await panel.getByRole('tab', { name: 'Cursor' }).click();
  await expect(panel.getByText(local, { exact: true })).toBeVisible();
  await panel.getByRole('tab', { name: 'ChatGPT' }).click();
  await expect(panel.getByText(local, { exact: true })).toBeHidden();
});

test('Find a song opens Search and the taste page has its link', async ({ context, page }) => {
  await freshSession(context, page, 'onboarding-find');
  await page.getByRole('link', { name: 'Find a song', exact: true }).click();
  await expect(page).toHaveURL(/\/search(?:\?|$)/);

  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await expect(page.getByRole('heading', { name: GUIDE })).toBeVisible();

  await page.getByRole('link', { name: 'Configure Taste & Weather', exact: true }).click();
  await expect(page).toHaveURL(/\/discover\?panel=taste/);
});

test('a running folder import changes only the title of the guide and opens Activity', async ({
  context,
  page,
}) => {
  let running = false;
  await page.route('**/api/library-import/active*', (route) =>
    route.fulfill({ json: { library_batch_id: running ? 'batch-1' : null, playlist_job_ids: [] } }),
  );
  const tell = await stageUpdates(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await freshSession(context, page, 'onboarding-arriving');
  await openWay(page, PLAYLIST);
  const draft = page.getByRole('textbox', { name: 'Public playlist link' });
  await draft.fill('https://open.spotify.com/playlist/draft');
  const preview = page.getByRole('button', { name: 'Preview tracks' });
  const place = await preview.boundingBox();

  running = true;
  tell(folderImport);
  await expect(page.getByRole('heading', { name: 'Your folder is being added' })).toBeVisible();
  expect(await preview.boundingBox()).toEqual(place);
  await expect(draft).toHaveValue('https://open.spotify.com/playlist/draft');
  await page.getByRole('button', { name: 'View Activity', exact: true }).click();
  await expect(page).toHaveURL(/\/activity\?tab=imports/);

  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await openWay(page, PLAYLIST);
  await expect(draft).toHaveValue('https://open.spotify.com/playlist/draft');
});

test('a typed link stays while the library fails, fills and empties around it', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  let albums: string[] | null = [];
  await stageNewest(page, () => albums);
  let running = false;
  await page.route('**/api/library-import/active*', (route) =>
    route.fulfill({ json: { library_batch_id: running ? 'batch-1' : null, playlist_job_ids: [] } }),
  );
  const tell = await stageUpdates(page);
  await page.addInitScript(() => {
    const seen = window as unknown as { folderMissing?: boolean };
    new MutationObserver(() => {
      // The room for the sentence is on the page all the time, hidden.
      if (document.body?.innerText.includes('No music folder yet')) seen.folderMissing = true;
    }).observe(document, { childList: true, subtree: true, characterData: true });
  });
  await freshSession(context, page, 'onboarding-held');
  await openWay(page, PLAYLIST);
  const draft = page.getByRole('textbox', { name: 'Public playlist link' });
  const link = 'https://open.spotify.com/playlist/draft';
  await draft.fill(link);
  const stays = async () => {
    // Longer than a touch counts, and longer than grey bars may stand.
    await page.waitForTimeout(3_500);
    await expect(draft).toBeVisible();
    await expect(draft).toHaveValue(link);
  };
  await page.getByRole('heading', { name: GUIDE }).click();

  albums = null;
  await changeLibrary(page, tell);
  await stays();
  albums = [];
  await changeLibrary(page, tell);
  await stays();
  expect(
    await page.evaluate(() => (window as unknown as { folderMissing?: boolean }).folderMissing),
  ).toBeFalsy();

  albums = ['Late Arrival'];
  await changeLibrary(page, tell);
  const shelf = page.getByRole('link', { name: 'Late Arrival' });
  await expect(shelf).toBeVisible();
  await stays();

  running = true;
  tell(folderImport);
  albums = [];
  await changeLibrary(page, tell);
  await expect(shelf).toBeHidden();
  await expect(page.getByRole('heading', { name: 'Your folder is being added' })).toBeVisible();
  await stays();
});

test('music that goes away while an import runs leaves grey bars for a moment only', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  let albums = ['Unplayed Record'];
  await stageNewest(page, () => albums);
  await page.route('**/api/library-import/active*', (route) =>
    route.fulfill({ json: { library_batch_id: 'batch-1', playlist_job_ids: [] } }),
  );
  const tell = await stageUpdates(page);
  await freshSession(context, page, 'onboarding-settling');
  const shelf = page.getByRole('link', { name: 'Unplayed Record' });
  await expect(shelf).toBeVisible();
  albums = [];
  await changeLibrary(page, tell);
  await expect(shelf).toBeHidden();
  await expect(page.getByRole('heading', { name: 'Your folder is being added' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'View Activity', exact: true })).toBeVisible();
});

test('the guide stays under the focus and gives it to the shelves when it is sent away', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  let albums: string[] = [];
  await stageNewest(page, () => albums);
  const tell = await stageUpdates(page);
  await freshSession(context, page, 'onboarding-focus');
  const guide = await openWay(page, PLAYLIST);
  const row = guide.getByRole('button', { name: ASSISTANT, exact: true });
  await row.focus();
  // Long after the last touch.
  await page.waitForTimeout(2_500);
  albums = ['Late Arrival'];
  await changeLibrary(page, tell);
  await expect(page.getByRole('link', { name: 'Late Arrival' })).toBeVisible();
  await page.waitForTimeout(2_500);
  await expect(row).toBeFocused();

  await guide.getByRole('button', { name: 'Skip for now', exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(row).toBeHidden();
  await expect(page.getByRole('heading', { name: 'Recently added' })).toBeFocused();
});

test('a button the guide takes away leaves its focus to a place that stays', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  let albums: string[] = [];
  await stageNewest(page, () => albums);
  let folder: string | null = null;
  await page.route('**/api/folder', (route) =>
    route.fulfill({ json: folder && { id: 'mine', user_id: 'u', name: 'Music', path: folder } }),
  );
  let answers = true;
  await page.route(MCP_METADATA, (route) => {
    if (answers) return route.fulfill({ status: 503, json: { error: 'mcp_unavailable' } });
  });
  const tell = await stageUpdates(page);
  await freshSession(context, page, 'onboarding-gone-button');
  const guide = await openWay(page, ASSISTANT);
  answers = false;
  await guide.getByRole('button', { name: 'Retry' }).press('Enter');
  await expect(guide.getByRole('heading', { name: GUIDE })).toBeFocused();

  await openWay(page, PLAYLIST);
  await guide.getByRole('button', { name: 'Open Settings' }).focus();
  await page.waitForTimeout(2_500);
  folder = '/music/library';
  tell({ DomainChanged: { domain: 'settings', rev: ++revision } });
  await expect(guide.getByLabel('Playlist link')).toBeFocused();

  albums = ['Late Arrival'];
  await changeLibrary(page, tell);
  await expect(page.getByRole('link', { name: 'Late Arrival' })).toBeVisible();
  await expect(guide).toBeHidden();
  await expect(page.getByRole('heading', { name: 'Recently added' })).toBeFocused();
});

test('the main button of a panel is first to Tab and stays where it was drawn', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'onboarding-button-order');
  const guide = await openWay(page, DISK);
  const main = guide.getByRole('button', { name: 'Scan & review files' });
  const other = guide.getByRole('button', { name: 'Use another folder' });
  const precedes = async () =>
    main.evaluate((a, b) => Boolean(a.compareDocumentPosition(b!) & Node.DOCUMENT_POSITION_FOLLOWING), await other.elementHandle());
  await page.setViewportSize({ width: 1440, height: 900 });
  const wide = [await main.boundingBox(), await other.boundingBox()];
  expect(wide[1]!.x).toBeLessThan(wide[0]!.x);
  expect(wide[1]!.y).toBe(wide[0]!.y);
  await page.setViewportSize({ width: 390, height: 844 });
  expect((await main.boundingBox())!.y).toBeLessThan((await other.boundingBox())!.y);
  expect(await precedes()).toBe(true);
});

test('a folder path keeps the guide only while it stands in its field', async ({ context, page }) => {
  await stageConnectedLibrary(page);
  let albums: string[] = [];
  await stageNewest(page, () => albums);
  const tell = await stageUpdates(page);
  await freshSession(context, page, 'onboarding-path');
  const panel = await openWay(page, DISK);
  await panel.getByRole('button', { name: 'Use another folder', exact: true }).click();
  const path = panel.getByRole('textbox', { name: 'Source folder path on disk' });
  await path.fill('/music/my-rips');
  albums = ['Late Arrival'];
  await changeLibrary(page, tell);
  await expect(page.getByRole('link', { name: 'Late Arrival' })).toBeVisible();
  await page.getByRole('heading', { name: DISK }).click();
  await page.waitForTimeout(2_500);
  await expect(path).toHaveValue('/music/my-rips');
  await path.fill('');
  await path.blur();
  await expect(path).toBeHidden();
  await expect(page.getByRole('link', { name: 'Late Arrival' })).toBeVisible();
});

test('the guide waits for an answer about the library and never flashes before one with music', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page, 'Unplayed Record');
  let answer!: () => void;
  const gate = new Promise<void>((resolve) => { answer = resolve; });
  await page.route('**/rest/getAlbumList2*', async (route) => {
    await gate;
    await route.fallback();
  });
  await page.addInitScript((title) => {
    const seen = window as unknown as { guideSeen?: boolean };
    new MutationObserver(() => {
      if (document.getElementById('first-songs-title')?.textContent?.includes(title)) seen.guideSeen = true;
    }).observe(document, { childList: true, subtree: true, characterData: true });
  }, GUIDE);
  try {
    const asked = page.waitForRequest('**/rest/getAlbumList2*');
    await freshSession(context, page, 'onboarding-flash');
    await asked;
    await expect(page.getByRole('heading', { name: GUIDE })).toHaveCount(0);
  } finally {
    answer();
  }
  await expect(page.getByRole('link', { name: 'Unplayed Record' })).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { guideSeen?: boolean }).guideSeen)).toBeFalsy();
});

test('the link leaves with the account that typed it', async ({ context, page }) => {
  await freshSession(context, page, 'onboarding-first');
  await openWay(page, PLAYLIST);
  const draft = page.getByRole('textbox', { name: 'Public playlist link' });
  await draft.fill('https://open.spotify.com/playlist/mine');

  const second = uniqueUser('second');
  await registerUser(context.request, second);
  // On the same page, because a reload forgets the link anyway.
  await page.evaluate(() => { (window as unknown as { samePage?: boolean }).samePage = true; });
  await page.getByRole('button', { name: 'Sign out' }).click();
  await page.getByPlaceholder('Enter username').fill(second.username);
  await page.getByPlaceholder('Enter password').fill(second.password);
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await openWay(page, PLAYLIST);
  expect(await page.evaluate(() => (window as unknown as { samePage?: boolean }).samePage)).toBe(true);
  await expect(draft).toHaveValue('');
});

test('an unplayed album appears on Home and empty Playlists keeps disk imports in place', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page, 'Unplayed Record');
  await page.route('**/api/library-import/scan', (route) =>
    route.fulfill({ json: scanPreview(null) }),
  );
  const newest = page.waitForRequest((request) => {
    const url = new URL(request.url());
    return url.pathname.endsWith('/rest/getAlbumList2') && url.searchParams.get('type') === 'newest';
  });
  await freshSession(context, page, 'onboarding-unplayed');
  const { user_id } = await (await context.request.get('/api/auth/me')).json();
  await expect(page.getByRole('heading', { name: 'Recently added' })).toBeVisible();
  expect(new URL((await newest).url()).searchParams.get('size')).toBe('4');
  await expect(page.getByRole('link', { name: 'Unplayed Record' })).toBeVisible();
  await expect(page.getByRole('heading', { name: GUIDE })).toBeHidden();
  await page.getByRole('link', { name: 'Library', exact: true }).click();
  const starts: unknown[] = [];
  await page.route('**/api/library-import/start', (route) => {
    starts.push(route.request().postDataJSON());
    return route.fulfill({
      json: {
        id: 'personal', user_id, target_folder_id: 'music',
        target_path: '/music/library', source_path: '/music/library', mode: 'register_as_is',
        status: 'queued', total_units: 2, total_files: 18, completed_units: 0,
        imported_units: 0, needs_decision_units: 0, skipped_units: 0, failed_units: 0,
        already_indexed_files: 0, origin: 'ui', error: null, finished_at: null,
        created_at: '2026-12-01T10:00:00Z', updated_at: '2026-12-01T10:00:00Z',
      },
    });
  });
  const importDisk = page.getByRole('tabpanel').getByRole('button', { name: DISK });
  // The field above imports a playlist already.
  await expect(importDisk).toBeVisible();
  await expect(page.getByRole('tabpanel').getByRole('button', { name: PLAYLIST, exact: true })).toHaveCount(0);
  await importDisk.click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByText(/0 already indexed/)).toBeVisible();
  await expect(dialog.getByRole('radio', { name: /Leave files untouched/i })).toBeChecked();
  await dialog.getByRole('radio', { name: /Tag & organize/i }).check();
  await expect(dialog.getByText(/may reset Navidrome play counts or ratings/)).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  expect(starts).toHaveLength(0);

  await importDisk.click();
  await expect(dialog.getByRole('radio', { name: /Leave files untouched/i })).toBeChecked();
  await dialog.getByRole('button', { name: 'Start Import' }).click();
  await expect(page).toHaveURL(/\/activity\?tab=imports/);
  expect(starts).toEqual([{ source_path: null, mode: 'register_as_is', expected_user_id: user_id }]);
});

test('Home notices the first scanned album when the tab becomes visible again', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  await freshSession(context, page, 'onboarding-late-scan');
  await openWay(page, PLAYLIST);
  const draft = page.getByRole('textbox', { name: 'Public playlist link' });
  await draft.fill('https://open.spotify.com/playlist/draft');
  await page.route('**/rest/getAlbumList2*', (route) => {
    if (new URL(route.request().url()).searchParams.get('type') !== 'newest') {
      return route.fallback();
    }
    return route.fulfill({
      json: {
        'subsonic-response': {
          status: 'ok',
          version: '1.16.1',
          albumList2: {
            album: [{ id: 'later', name: 'Late Arrival', artist: 'New Artist', songCount: 6 }],
          },
        },
      },
    });
  });
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await expect(page.getByRole('link', { name: 'Late Arrival' })).toBeVisible();
  // The guide makes way once the listener is done with it.
  await expect(draft).toHaveValue('https://open.spotify.com/playlist/draft');
  await draft.fill('');
  await draft.blur();
  await expect(page.getByRole('heading', { name: GUIDE })).toBeHidden();
});

test('a missing album list offers a reload instead of declaring the library empty', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  await page.route('**/rest/getAlbumList2*', (route) => {
    if (new URL(route.request().url()).searchParams.get('type') !== 'newest') return route.fallback();
    return route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1' } } });
  });
  await freshSession(context, page, 'onboarding-incomplete');
  await expect(page.getByRole('button', { name: 'Reload', exact: true })).toBeVisible();
  await expect(page.getByRole('heading', { name: GUIDE })).toBeHidden();
});

test('renders LibraryEmptyActions when Navidrome is connected with an empty library', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  await freshSession(context, page, 'onboarding-library-empty');
  await expect(page.getByRole('heading', { name: GUIDE })).toBeVisible();
  await page.getByRole('link', { name: 'Library', exact: true }).click();

  const panel = page.getByRole('tabpanel');
  await expect(
    panel.getByText(
      'No playlists yet. Import one from Spotify, YouTube Music, Deezer, or ListenBrainz, or create a new one above.',
    ),
  ).toBeVisible();
  await expect(panel.getByRole('button', { name: DISK, exact: true })).toBeVisible();
  await expect(panel.getByRole('link', { name: 'Find a song', exact: true })).toBeVisible();

  await page.getByRole('tab', { name: 'Tracks', exact: true }).click();
  await expect(panel.getByRole('button', { name: PLAYLIST, exact: true })).toBeVisible();
  await expect(panel.getByRole('button', { name: DISK, exact: true })).toBeVisible();
  await expect(panel.getByRole('link', { name: 'Find a song', exact: true })).toBeVisible();
});

test('Skip for now stays after a reload and Show again brings the guide back', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'onboarding-dismiss');
  const more = page.getByRole('heading', { name: 'More ways to start' });
  await expect(more).toBeVisible();

  await page.getByRole('button', { name: 'Skip for now', exact: true }).click();
  await expect(more).toBeHidden();
  const back = page.getByRole('button', { name: 'Show getting started', exact: true });
  await expect(back).toBeVisible();
  const find = page.getByRole('link', { name: 'Find a song', exact: true });
  await expect(find).toBeVisible();
  // One column with one row, that ends where the title row ends.
  const [title, row] = [await back.boundingBox(), await find.boundingBox()];
  expect(row!.x + row!.width).toBe(title!.x + title!.width);
  await expect(find.locator('xpath=ancestor::ul/li')).toHaveCount(1);

  await page.reload();
  await expect(back).toBeVisible();
  await expect(more).toBeHidden();

  await back.click();
  await expect(more).toBeVisible();
});

test('every way fits a phone, and the whole Preview button stands above the bar', async ({
  context,
  page,
}) => {
  await stageHostedAssistant(page);
  await page.setViewportSize({ width: 390, height: 844 });
  const { folder } = await freshSession(context, page, 'onboarding-mobile');

  const assertNoHorizontalOverflow = async () => {
    const metrics = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    }));
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth + 1);
  };

  await openWay(page, PLAYLIST);
  await page.evaluate(() => window.scrollTo(0, 0));
  const button = await page.getByRole('button', { name: 'Preview tracks' }).boundingBox();
  const bar = await page.locator('[data-bottom-bar]').last().boundingBox();
  expect(button!.y).toBeGreaterThanOrEqual(0);
  expect(button!.y + button!.height).toBeLessThanOrEqual(bar!.y);
  await assertNoHorizontalOverflow();

  await page.setViewportSize({ width: 320, height: 640 });
  await assertNoHorizontalOverflow();
  // A long address ends in dots, not in half a letter.
  await expect(page.getByLabel('Public playlist link')).toHaveCSS('text-overflow', 'ellipsis');
  await openWay(page, DISK);
  const folderPath = page.getByText(folder.path, { exact: true });
  await expect(folderPath).toBeVisible();
  await expect.poll(() => folderPath.evaluate((el) => el.clientWidth)).toBeGreaterThan(150);
  await assertNoHorizontalOverflow();

  await openWay(page, ASSISTANT);
  await expect(page.getByText(HOSTED_MCP, { exact: true })).toBeVisible();
  await assertNoHorizontalOverflow();
});

/** One minute of silent 8-bit PCM lets the browser exercise a real seek. */
async function streamSilence(page: Page) {
  const pcm = Buffer.alloc(60 * 8000 + 44, 128);
  pcm.write('RIFF');
  pcm.writeUInt32LE(pcm.length - 8, 4);
  pcm.write('WAVEfmt ', 8);
  pcm.writeUInt32LE(16, 16);
  pcm.writeUInt16LE(1, 20);
  pcm.writeUInt16LE(1, 22);
  pcm.writeUInt32LE(8000, 24);
  pcm.writeUInt32LE(8000, 28);
  pcm.writeUInt16LE(1, 32);
  pcm.writeUInt16LE(8, 34);
  pcm.write('data', 36);
  pcm.writeUInt32LE(pcm.length - 44, 40);
  await page.route('**/rest/stream*', (route) => {
    const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range ?? '');
    const start = Number(range?.[1] ?? 0);
    const end = range?.[2] ? Math.min(Number(range[2]), pcm.length - 1) : pcm.length - 1;
    return route.fulfill({
      status: range ? 206 : 200,
      contentType: 'audio/wav',
      headers: {
        'accept-ranges': 'bytes',
        ...(range ? { 'content-range': `bytes ${start}-${end}/${pcm.length}` } : {}),
      },
      body: pcm.subarray(start, end + 1),
    });
  });
}

test('Jump Back In follows the saved song after an album reorder and remembers a pause', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  const user = uniqueUser('resume');
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  const { user_id } = await (await context.request.get('/api/auth/me')).json();
  const point = {
    playlist: false, collection_id: 'record', song_id: 'return', song_title: 'Return',
    album: 'Evening', cover_art_id: null, index: 0, position_ms: 12_000, duration_ms: 60_000,
    played_at_ms: Date.now() - 10_000,
  };
  const submit = (uid: string) => context.request.post('/api/client/resume', {
    data: { expected_user_id: uid, points: [point] },
  });
  expect((await submit('another-account')).status()).toBe(403);
  expect((await submit(user_id)).ok()).toBeTruthy();

  const album = { id: 'record', name: 'Evening', artist: 'Hills', songCount: 2 };
  const song = ['intro', 'return'].map((id) => ({
    id, title: id === 'return' ? 'Return' : 'Intro', album: album.name,
    artist: album.artist, albumId: album.id, duration: 60, suffix: 'wav',
  }));
  await page.route('**/rest/getAlbumList2*', (route) => route.fulfill({
    json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2: { album: [album] } } },
  }));
  await page.route(/getAlbum[?]/, (route) => route.fulfill({
    json: { 'subsonic-response': { status: 'ok', version: '1.16.1', album: { ...album, song } } },
  }));

  await streamSilence(page);
  await page.goto('/');
  const tile = page.locator('article').filter({ has: page.getByRole('link', { name: 'Evening' }) });
  await expect(tile).toHaveCount(1);
  await tile.getByRole('button', { name: /Resume.*Return.*00:12/ }).click();
  await expect.poll(() => page.evaluate(() => {
    const playing = Array.from(document.querySelectorAll('audio')).find((item) => !item.paused);
    // The player can run before it has an address.
    return playing?.currentSrc && new URL(playing.currentSrc).searchParams.get('id') === 'return'
      ? playing.currentTime : 0;
  })).toBeGreaterThan(13);
  await tile.getByRole('button', { name: /Pause/ }).click();
  await expect.poll(async () => {
    const result = await context.request.get('/api/client/resume', { params: { expected_user_id: user_id } });
    const [saved] = await result.json();
    return saved.song_id === 'return' && saved.index === 1 ? saved.position_ms : 0;
  }).toBeGreaterThan(12_500);
});

test('An album that loads slowly never starts over music that was paused meanwhile', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  const user = uniqueUser('late');
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  const { user_id } = await (await context.request.get('/api/auth/me')).json();
  const names = ['Evening', 'Morning'];
  const points = names.map((name) => ({
    playlist: false, collection_id: name, song_id: `${name} song`, song_title: `${name} song`,
    album: name, cover_art_id: null, index: 0, position_ms: 12_000, duration_ms: 60_000,
    played_at_ms: Date.now() - 10_000,
  }));
  const saved = await context.request.post('/api/client/resume', {
    data: { expected_user_id: user_id, points },
  });
  expect(saved.ok()).toBeTruthy();

  const record = (name: string) => ({ id: name, name, artist: 'Hills', songCount: 1 });
  await page.route('**/rest/getAlbumList2*', (route) => route.fulfill({
    json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2: { album: names.map(record) } } },
  }));
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const asksFor = (name: string) => (item: { url(): string }) =>
    /getAlbum[?]/.test(item.url()) && new URL(item.url()).searchParams.get('id') === name;
  await page.route(/getAlbum[?]/, async (route) => {
    const name = new URL(route.request().url()).searchParams.get('id')!;
    if (name === 'Morning') await gate;
    const id = `${name} song`;
    const song = [{ id, title: id, album: name, artist: 'Hills', albumId: name, duration: 60, suffix: 'wav' }];
    await route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', album: { ...record(name), song } } },
    });
  });
  await streamSilence(page);

  await page.goto('/');
  const resume = (name: string) => page.locator('article')
    .filter({ has: page.getByRole('link', { name }) })
    .getByRole('button', { name: /Resume/ }).click();
  const player = page.getByRole('contentinfo', { name: 'Audio player' });
  await resume('Evening');
  await expect(player).toContainText('Evening song');
  const asked = page.waitForRequest(asksFor('Morning'));
  await resume('Morning');
  await asked;
  await player.getByRole('button', { name: 'Pause' }).click();
  const answered = page.waitForResponse(asksFor('Morning'));
  release();
  await answered;
  await page.waitForTimeout(500);
  await expect(player).toContainText('Evening song');
  await expect(player.getByRole('button', { name: 'Play', exact: true })).toBeVisible();

  await resume('Morning');
  await expect(player).toContainText('Morning song');
});

for (const locale of ['en', 'de', 'es', 'fr', 'ru']) {
  test.describe(locale, () => {
    test.use({ locale, viewport: { width: 320, height: 640 } });

    test('on a small phone buttons are full width and a message moves nothing', async ({ context, page }) => {
      const words = JSON.parse(
        readFileSync(join(e2eRoot, '..', 'locales', locale, 'discover.json'), 'utf8'),
      ) as Record<string, string>;
      const word = (key: string) => words[`home.onboarding.${key}`]!;
      await stageHostedAssistant(page);
      await page.addInitScript(() => {
        Object.defineProperty(navigator, 'clipboard', { value: undefined });
        document.execCommand = () => false;
      });
      await freshSession(context, page, `onboarding-room-${locale}`);
      const guide = page.locator('section').filter({ has: page.getByRole('heading', { name: word('more_ways') }) });
      const press = (key: string) => guide.getByRole('button', { name: word(key), exact: true });
      const title = guide.getByRole('heading', { level: 1 });
      await expect(title).toBeVisible();
      /** How far below the title `part` stands, whatever a click scrolled. */
      const below = async (part: Locator) =>
        Math.round((await part.boundingBox())!.y - (await title.boundingBox())!.y);
      // Two lines, but one where the words fit.
      expect((await title.boundingBox())!.height).toBe(locale === 'en' ? 28 : 56);
      // Two lines hold the longest thing the button can say.
      const skip = press('skip');
      const height = async (part: Locator) => (await part.boundingBox())!.height;
      expect(await height(skip)).toBe(44);

      /** `buttons` stand below each other over the whole width, the first one on top. */
      const column = async (buttons: Locator[]) => {
        const boxes = await Promise.all(buttons.map(async (button) => (await button.boundingBox())!));
        for (const [nth, box] of boxes.entries()) {
          expect(box.x).toBe(boxes[0]!.x);
          expect(box.width).toBe(boxes[0]!.width);
          expect(box.width).toBeGreaterThan(220);
          if (nth) expect(box.y).toBe(boxes[nth - 1]!.y + boxes[nth - 1]!.height + 8);
        }
      };

      const imports = JSON.parse(
        readFileSync(join(e2eRoot, '..', 'locales', locale, 'library.json'), 'utf8'),
      ) as Record<string, string>;
      const disk = guide.getByRole('button', { name: imports['activity.new_import']!, exact: true });
      if (await disk.isVisible()) await disk.click();
      await press('disk_other_folder').click();
      await column([press('disk_scan_btn'), press('disk_use_personal_folder')]);
      const path = guide.getByRole('textbox', { name: word('disk_external_aria') });
      const field = await below(path);
      await press('disk_scan_btn').click();
      const missing = guide.getByRole('alert').filter({ hasText: word('disk_empty_external_hint') });
      await expect(missing).toBeVisible();
      expect((await missing.boundingBox())!.height).toBe(18);
      expect(await below(path)).toBe(field);

      await press('tab_mcp_title').click();
      await column([press('mcp_copy_prompt'), press('mcp_connected_apps_btn')]);
      const step = guide.getByRole('heading', { name: word('mcp_step2_title') });
      const more = guide.getByRole('heading', { name: word('more_ways') });
      const places = [await below(step), await below(more)];
      // Without the line that only a screen reader gets.
      const failed = guide.locator('p:not([role])').filter({ hasText: word('mcp_copy_failed') });
      for (const [nth, copy] of ['mcp_copy_url', 'mcp_copy_prompt'].entries()) {
        await press(copy).click();
        await expect(failed).toHaveCount(nth + 1);
        expect((await failed.nth(nth).boundingBox())!.height).toBe(18);
        expect([await below(step), await below(more)]).toEqual(places);
      }

      await page.setViewportSize({ width: 390, height: 844 });
      await expect.poll(async () => (await skip.boundingBox())!.width).toBe(96);
      expect(await height(skip)).toBe(44);
      if (locale === 'en') expect(await height(skip.getByText(word('skip'), { exact: true }))).toBe(18);
    });
  });
}
