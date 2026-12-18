// Empty-library onboarding workbench on Studio Home (/): path rail switching,
// playlist URL handoff, disk import default mode & external path handoff, MCP
// URL/prompt studio, escape bar navigation, warming-up ribbon, Library
// connected empty actions, persistent skip/restore, and mobile overflow guard.

import { expect, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';
import { navidromeEnabled } from '../helpers/env.js';

const WORKBENCH_HEADING = 'Your studio is ready for its first record.';
const RAIL_LABEL = 'Choose how to start your library';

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
      name: 'Let your AI assistant build your first playlist',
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
  await expect.poll(() => previewRequestedUrl).toBe(playlistUrl);

  // Wait for auto-preview to settle so Escape is not blocked by the modal busy guard.
  await expect(dialog.getByRole('button', { name: 'Cancel', exact: true })).toBeEnabled();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
});

test('defaults disk import to Tag & organize, enforces external folder constraints, and hands off to LibraryImportModal', async ({
  context,
  page,
}) => {
  await page.route('**/api/library-import/scan', async (route) => {
    const body = route.request().postDataJSON() as { source_path?: string | null } | null;
    if (body?.source_path === '/music/my-rips') {
      await route.fulfill({
        json: {
          source_path: '/music/my-rips',
          target_path: '/music/library',
          in_place: false,
          total_units: 2,
          album_units: 2,
          singleton_units: 0,
          total_files: 18,
          already_indexed_files: 0,
          sample_units: [],
          enrich_total_units: 0,
          enrich_album_units: 0,
          enrich_singleton_units: 0,
          enrich_total_files: 0,
        },
      });
      return;
    }
    await route.fallback();
  });

  await freshSession(context, page, 'onboarding-disk');
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await rail.getByRole('tab', { name: 'Import from disk' }).click();

  const panel = page.getByRole('tabpanel');
  const organizeRadio = panel.getByRole('radio', { name: /Tag & organize/i });
  const inPlaceRadio = panel.getByRole('radio', { name: /Tag in place/i });
  const asIsRadio = panel.getByRole('radio', { name: /Register as-is/i });
  const scanBtn = panel.getByRole('button', { name: 'Scan & review files', exact: true });

  await expect(organizeRadio).toHaveAttribute('aria-checked', 'true');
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

  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();

  await panel.getByRole('button', { name: 'Use my folder', exact: true }).click();
  await expect(inPlaceRadio).toBeEnabled();
  await expect(asIsRadio).toBeEnabled();

  await scanBtn.click();

  await expect(dialog).toBeVisible();
  await expect(
    dialog.getByRole('heading', { name: 'Import Existing Library', exact: true }),
  ).toBeVisible();
  await expect(dialog.getByRole('radio', { name: /Tag & organize/i })).toBeChecked();

  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
});

test('shows MCP URL, copies URL & prompt, switches clients/vibes, and opens Connected Apps', async ({
  context,
  page,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']).catch(() => {});
  await freshSession(context, page, 'onboarding-mcp');
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await rail.getByRole('tab', { name: 'Ask an AI assistant' }).click();

  const panel = page.getByRole('tabpanel');
  await expect(panel.getByText(/^https?:\/\/.+\/mcp$/)).toBeVisible();

  await panel.getByRole('button', { name: 'Copy', exact: true }).click();
  await expect(panel.getByRole('button', { name: 'Copied', exact: true })).toBeVisible();

  const clientList = panel.getByRole('tablist', { name: 'AI assistant' });
  await expect(clientList.getByRole('tab', { name: 'Claude', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await expect(panel.getByText(/Add custom connector/)).toBeVisible();

  await clientList.getByRole('tab', { name: 'ChatGPT', exact: true }).click();
  await expect(panel.getByText(/Apps & Connectors/)).toBeVisible();

  await clientList.getByRole('tab', { name: 'Cursor', exact: true }).click();
  await expect(panel.getByText(/Add remote server/)).toBeVisible();

  await clientList.getByRole('tab', { name: 'Claude', exact: true }).click();
  await expect(panel.getByText(/Add custom connector/)).toBeVisible();

  const promptBox = panel.getByRole('textbox', {
    name: 'Editable starter prompt for your AI assistant',
  });
  await expect(promptBox).toHaveValue(/Midnight Studio/);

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
  await page.route('**/api/library-import/batches*', (route) =>
    route.fulfill({
      json: [
        {
          id: 'batch-warming-1',
          user_id: '00000000-0000-0000-0000-000000000000',
          target_folder_id: 'folder-1',
          target_path: '/music/library',
          source_path: '/music/library',
          mode: 'tag_and_organize',
          status: 'running',
          total_units: 12,
          total_files: 110,
          completed_units: 3,
          imported_units: 3,
          needs_decision_units: 0,
          skipped_units: 0,
          failed_units: 0,
          already_indexed_files: 0,
          origin: 'ui',
          error: null,
          created_at: '2026-12-18T20:00:00Z',
          updated_at: '2026-12-18T20:01:00Z',
          finished_at: null,
        },
      ],
    }),
  );

  await freshSession(context, page, 'onboarding-warming');

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await expect(page.getByRole('heading', { name: 'Your studio is warming up' })).toBeVisible();
  await expect(rail).toBeHidden();

  await page.getByRole('button', { name: 'Add another source', exact: true }).click();
  await expect(rail).toBeVisible();
  // Expanded workbench omits its hero h1 beneath the warming ribbon h2.
  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeHidden();

  await page.getByRole('button', { name: 'Hide options', exact: true }).click();
  await expect(rail).toBeHidden();

  await page.getByRole('button', { name: 'View Activity', exact: true }).click();
  await expect(page).toHaveURL(/\/activity\?tab=imports/);
});

test('renders LibraryEmptyActions when Navidrome is connected with an empty library', async ({
  context,
  page,
}) => {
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
        navidrome: boot.navidrome ?? {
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
  await page.route('**/rest/getAlbumList2*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2: {} } },
    }),
  );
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

  await freshSession(context, page, 'onboarding-library-empty');
  await page.goto('/library');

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
  await expect(page.getByText('Your library is still empty.', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Show getting started', exact: true })).toBeVisible();

  await page.reload();
  await expect(page.getByText('Your library is still empty.', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Show getting started', exact: true })).toBeVisible();
  await expect(heading).toBeHidden();

  await page.getByRole('button', { name: 'Show getting started', exact: true }).click();
  await expect(heading).toBeVisible();
});

test('renders onboarding workbench without horizontal overflow on mobile viewport across all tabs', async ({
  context,
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await freshSession(context, page, 'onboarding-mobile');

  await expect(page.getByRole('heading', { name: WORKBENCH_HEADING })).toBeVisible();

  const assertNoHorizontalOverflow = async () => {
    const metrics = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    }));
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth + 1);
  };

  await assertNoHorizontalOverflow();

  const rail = page.getByRole('tablist', { name: RAIL_LABEL });
  await rail.getByRole('tab', { name: 'Import from disk' }).click();
  await expect(
    page.getByRole('tabpanel').getByRole('heading', {
      name: 'Bring your existing music folder into Soulbeet',
    }),
  ).toBeVisible();
  await assertNoHorizontalOverflow();

  await rail.getByRole('tab', { name: 'Ask an AI assistant' }).click();
  await expect(
    page.getByRole('tabpanel').getByRole('heading', {
      name: 'Let your AI assistant build your first playlist',
    }),
  ).toBeVisible();
  await assertNoHorizontalOverflow();
});
