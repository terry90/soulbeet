// Empty-library onboarding workbench on Studio Home (/): path rail switching,
// playlist URL handoff, disk import default mode & external path handoff, MCP
// URL/prompt studio, escape bar navigation, warming-up ribbon, Library
// connected empty actions, persistent skip/restore, and mobile overflow guard.

import { expect, test, type Page } from '@playwright/test';
import { freshSession, loginViaApi, registerUser, uniqueUser } from '../helpers/app.js';
import { navidromeEnabled } from '../helpers/env.js';

const WORKBENCH_HEADING = 'Welcome to Soulbeet Studio';
const EMPTY_HEADING = 'Your studio is ready for its first record.';
const MCP_HEADING = 'Let your AI assistant pick your first songs';
const MCP_METADATA = '**/.well-known/oauth-protected-resource/mcp';
const HOSTED_MCP = 'https://music.example.com/mcp';
const RAIL_LABEL = 'Choose how to start your library';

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

test('renders onboarding workbench with 3 paths and supports keyboard tab navigation', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'onboarding-tabs');

  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await expect(rail.getByRole('tab')).toHaveCount(3);

  const playlistTab = rail.getByRole('tab', { name: 'Import a playlist' });
  const diskTab = rail.getByRole('tab', { name: 'Import from disk' });
  const mcpTab = rail.getByRole('tab', { name: 'Ask an AI assistant' });

  if (navidromeEnabled) {
    await expect(playlistTab).toHaveAttribute('aria-selected', 'true');
    await expect(diskTab).toHaveAttribute('aria-selected', 'false');
    await expect(mcpTab).toHaveAttribute('aria-selected', 'false');
  } else {
    // Standalone installs (NAVIDROME_URL unset) default to Disk import.
    await expect(diskTab).toHaveAttribute('aria-selected', 'true');
    await expect(playlistTab).toHaveAttribute('aria-selected', 'false');
    await expect(mcpTab).toHaveAttribute('aria-selected', 'false');
    await playlistTab.click();
    await expect(playlistTab).toHaveAttribute('aria-selected', 'true');
    const panel = page.getByRole('tabpanel');
    await expect(panel.getByText(/Your server needs Navidrome to save playlists/)).toBeVisible();
    await expect(panel.getByRole('button', { name: 'Open Settings' })).toBeHidden();
  }

  await playlistTab.focus();
  await page.keyboard.press('ArrowDown');
  await expect(diskTab).toHaveAttribute('aria-selected', 'true');
  await expect(diskTab).toBeFocused();
  await expect(
    page.getByRole('tabpanel').getByRole('heading', {
      name: 'Bring your existing music folder into Soulbeet',
    }),
  ).toBeVisible();

  await page.keyboard.press('ArrowDown');
  await expect(mcpTab).toHaveAttribute('aria-selected', 'true');
  await expect(mcpTab).toBeFocused();
  await expect(
    page.getByRole('tabpanel').getByRole('heading', {
      name: MCP_HEADING,
    }),
  ).toBeVisible();
});

test('validates empty playlist URL inline and hands off entered URL to Import Playlist modal', async ({
  context,
  page,
}) => {
  const playlistUrl = 'https://open.spotify.com/playlist/37i9dQZF1DX4dyzvuaRJ0n';
  let previewRequestedUrl: string | null = null;

  await page.route('**/api/playlists/import/preview', async (route) => {
    const body = route.request().postDataJSON() as { url?: string } | null;
    previewRequestedUrl = body?.url ?? null;
    await route.fulfill({
      status: 400,
      contentType: 'application/json',
      body: JSON.stringify({ message: 'Preview stubbed for onboarding modal handoff test' }),
    });
  });

  await freshSession(context, page, 'onboarding-playlist');
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();
  await page
    .getByRole('tablist', { name: RAIL_LABEL })
    .getByRole('tab', { name: 'Import a playlist' })
    .click();

  const panel = page.getByRole('tabpanel');
  const previewBtn = panel.getByRole('button', { name: 'Preview tracks' });

  await previewBtn.click();
  await expect(panel.getByRole('alert')).toHaveText(
    'Paste a public Spotify, YouTube Music, Deezer, or ListenBrainz playlist link first.',
  );
  await expect(page.getByRole('dialog')).toHaveCount(0);

  const urlInput = panel.getByRole('textbox', { name: 'Public playlist URL' });
  await urlInput.fill(playlistUrl);
  await previewBtn.click();

  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('heading', { name: 'Import Playlist', exact: true })).toBeVisible();
  await expect(dialog.getByLabel('Playlist URL')).toHaveValue(playlistUrl);
  await expect(dialog.getByText('Something went wrong. Try again.')).toBeVisible();
  await expect(dialog.getByText('Preview stubbed')).toHaveCount(0);
  expect(previewRequestedUrl).toBe(playlistUrl);

  await expect(dialog.getByRole('button', { name: 'Try Again', exact: true })).toBeEnabled();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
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
  await expect(page.getByRole('heading', { name: EMPTY_HEADING })).toBeVisible();
  await page.getByRole('textbox', { name: 'Public playlist URL' }).fill(firstUrl);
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
    await expect(page.getByRole('heading', { name: 'Your studio is warming up' })).toBeVisible();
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
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await rail.getByRole('tab', { name: 'Import from disk' }).click();

  const panel = page.getByRole('tabpanel');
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
    panel.getByText('Enter a folder path on your server before scanning.'),
  ).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  const externalInput = panel.getByRole('textbox', { name: 'Source folder path on disk' });
  await externalInput.fill('/music/my-rips');
  await scanBtn.click();

  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(
    dialog.getByRole('heading', { name: 'Import Existing Library', exact: true }),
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
    dialog.getByRole('heading', { name: 'Import Existing Library', exact: true }),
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
  await page.getByRole('tab', { name: 'Import from disk' }).click();
  const panel = page.getByRole('tabpanel');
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
  await page.getByRole('tab', { name: 'Import from disk' }).click();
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
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await rail.getByRole('tab', { name: 'Ask an AI assistant' }).click();

  const panel = page.getByRole('tabpanel', { name: 'Ask an AI assistant' });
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
  await page.getByRole('tab', { name: 'Ask an AI assistant' }).click();
  const panel = page.getByRole('tabpanel', { name: 'Ask an AI assistant' });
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

test('navigates from onboarding escape bar to Search and Taste & Weather', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'onboarding-escape');
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  await page.getByRole('button', { name: 'Search & Acquire', exact: true }).click();
  await expect(page).toHaveURL(/\/search(?:\?|$)/);

  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  await page.getByRole('button', { name: 'Configure Taste & Weather', exact: true }).click();
  await expect(page).toHaveURL(/\/discover\?panel=taste/);
});

test('shows warming-up ribbon during active library import, toggles workbench, and opens Activity', async ({
  context,
  page,
}) => {
  await page.route('**/api/library-import/active*', (route) =>
    route.fulfill({ json: { library_batch_id: 'batch-warming-1', playlist_job_ids: [] } }),
  );

  await page.setViewportSize({ width: 390, height: 844 });
  await freshSession(context, page, 'onboarding-warming');

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  const heading = page.getByRole('heading', { name: 'Your studio is warming up' });
  await expect(heading).toBeVisible();
  await expect.poll(() => heading.evaluate((el) => el.clientWidth)).toBeGreaterThan(150);
  await expect(rail).toBeHidden();

  await page.getByRole('button', { name: 'Add another source', exact: true }).click();
  await expect(rail).toBeVisible();
  // Expanded workbench omits its hero h1 beneath the warming ribbon h2.
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeHidden();

  await rail.getByRole('tab', { name: 'Import a playlist' }).click();
  const draft = page.getByRole('textbox', { name: 'Public playlist URL' });
  await draft.fill('https://open.spotify.com/playlist/draft');
  await page.getByRole('button', { name: 'Hide options', exact: true }).click();
  await expect(rail).toBeHidden();
  await page.getByRole('button', { name: 'Add another source', exact: true }).click();
  await expect(draft).toHaveValue('https://open.spotify.com/playlist/draft');

  await page.getByRole('button', { name: 'View Activity', exact: true }).click();
  await expect(page).toHaveURL(/\/activity\?tab=imports/);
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
  await expect(page.getByRole('tablist', { name: RAIL_LABEL })).toBeHidden();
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
  const importDisk = page.getByRole('tabpanel').getByRole('button', { name: 'Import from Disk' });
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
  await expect(page.getByRole('tablist', { name: RAIL_LABEL })).toBeVisible();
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
  await expect(page.getByRole('tablist', { name: RAIL_LABEL })).toBeHidden();
});

test('renders LibraryEmptyActions when Navidrome is connected with an empty library', async ({
  context,
  page,
}) => {
  await stageConnectedLibrary(page);
  await freshSession(context, page, 'onboarding-library-empty');
  await expect(page.getByRole('heading', { name: EMPTY_HEADING })).toBeVisible();
  await page.getByRole('link', { name: 'Library', exact: true }).click();

  const panel = page.getByRole('tabpanel');
  await expect(
    panel.getByText(
      'No playlists yet. Import one from Spotify, YouTube Music, Deezer, or ListenBrainz, or create a new one above.',
    ),
  ).toBeVisible();
  await expect(panel.getByRole('button', { name: 'Import Playlist', exact: true })).toBeVisible();
  await expect(panel.getByRole('button', { name: 'Import from Disk', exact: true })).toBeVisible();
  await expect(panel.getByRole('link', { name: 'Search & Acquire', exact: true })).toBeVisible();

  await page.getByRole('tab', { name: 'Tracks', exact: true }).click();
  await expect(panel.getByRole('button', { name: 'Import Playlist', exact: true })).toBeVisible();
  await expect(panel.getByRole('button', { name: 'Import from Disk', exact: true })).toBeVisible();
  await expect(panel.getByRole('link', { name: 'Search & Acquire', exact: true })).toBeVisible();
});

test('persists Skip for now dismissal across reload and restores workbench on demand', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'onboarding-dismiss');

  const heading = page.getByRole('heading', { name: WORKBENCH_HEADING });
  await expect(heading).toBeVisible();

  await page.getByRole('button', { name: 'Skip for now', exact: true }).click();
  await expect(heading).toBeHidden();
  await expect(page.getByText('Your library is still empty.', { exact: true })).toBeHidden();
  await expect(page.getByRole('button', { name: 'Show getting started', exact: true })).toBeVisible();

  await page.reload();
  await expect(page.getByText('Your library is still empty.', { exact: true })).toBeHidden();
  await expect(page.getByRole('button', { name: 'Show getting started', exact: true })).toBeVisible();
  await expect(heading).toBeHidden();

  await page.getByRole('button', { name: 'Show getting started', exact: true }).click();
  await expect(heading).toBeVisible();
});

test('renders onboarding workbench without horizontal overflow on mobile viewport across all tabs', async ({
  context,
  page,
}) => {
  await stageHostedAssistant(page);
  await page.setViewportSize({ width: 390, height: 844 });
  const { folder } = await freshSession(context, page, 'onboarding-mobile');

  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const assertNoHorizontalOverflow = async () => {
    const metrics = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    }));
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth + 1);
  };

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await rail.getByRole('tab', { name: 'Import a playlist' }).click();
  await expect(page.getByRole('textbox', { name: 'Public playlist URL' })).toBeVisible();
  await assertNoHorizontalOverflow();

  await page.setViewportSize({ width: 412, height: 844 });
  await rail.getByRole('tab', { name: 'Import from disk' }).click();
  await expect(
    page.getByRole('tabpanel').getByRole('heading', {
      name: 'Bring your existing music folder into Soulbeet',
    }),
  ).toBeVisible();
  const folderPath = page.getByRole('tabpanel').getByText(folder.path, { exact: true });
  await expect(folderPath).toBeVisible();
  await expect.poll(() => folderPath.evaluate((el) => el.clientWidth)).toBeGreaterThan(150);
  await assertNoHorizontalOverflow();

  await rail.getByRole('tab', { name: 'Ask an AI assistant' }).click();
  await expect(
    page.getByRole('tabpanel').getByRole('heading', {
      name: MCP_HEADING,
    }),
  ).toBeVisible();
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
