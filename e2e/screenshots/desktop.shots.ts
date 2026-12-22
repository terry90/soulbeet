// Desktop showcase screenshots at 2x covering every flagship v1.0
// Studio view: Home + Endless Queue, Discover For You, Play a Mood Vibe Mixer,
// Library Insights (dashboard), Library Care Studio, Unified Search, Album
// Detail, Settings Service status, Transfers drawer, and Empty-Library
// Onboarding Workbench.

import { expect, test } from '@playwright/test';
import {
  expandCollapsedAlbumCards,
  loginViaApi,
  openDownloadsPanel,
  openSettings,
  openSoulseekSearch,
  performSearch,
  registerUser,
  uniqueUser,
} from '../helpers/app.js';
import { openSeededStudio, save, startSeededPlayback } from './save.js';
import { stageApp, stageOutside } from './stage.js';
import { holdTransfers } from './transfers.js';

test('desktop v1.0 Studio showcase screenshots', async ({ page }) => {
  const transfers = await holdTransfers(page);
  const outside = await openSeededStudio(page);

  // Start seeded playback on Night Garden so the Studio player bar is alive.
  await startSeededPlayback(page);

  // 1. album.png: Album detail view with FLAC 24/96 tracklist & Editions pill.
  await expect(page.getByRole('heading', { name: 'Night Garden', exact: true })).toBeVisible();
  await expect(page.getByText('Greenhouse Radio')).toBeVisible();
  await save(page, 'album');

  // 2. home.png: Studio Home with Jump Back In, Right Now, and Endless Queue open.
  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Jump Back In', exact: true })).toBeVisible();
  const queueToggle = page.getByRole('button', { name: 'Toggle Queue' });
  await queueToggle.click();
  // Remove the 3 remaining manual album tracks so Endless sits right below Now Playing.
  const upNextList = page.getByRole('list', { name: 'Up next' });
  for (let i = 0; i < 6; i++) {
    if (!(await upNextList.isVisible())) {
      break;
    }
    const item = upNextList.getByRole('listitem').first();
    if (!(await item.isVisible())) {
      break;
    }
    await item.hover();
    await item.getByRole('button', { name: /Remove .* from queue/ }).click({ force: true });
    await page.waitForTimeout(150);
  }
  const endlessToggle = page.getByRole('switch', { name: 'Keep playing when the queue ends' });
  await expect(endlessToggle).toBeVisible();
  if (!(await endlessToggle.isChecked())) {
    await endlessToggle.click();
  }
  const endlessList = page.getByRole('list', { name: 'Endless queue' });
  if (!(await endlessList.isVisible())) {
    const endlessRow = page.getByRole('button', { name: /^Endless/ });
    await endlessRow.click();
    await page.getByRole('button', { name: 'Refresh songs' }).click();
    await endlessRow.click();
  }
  await expect(endlessList.getByText('Paper Lanterns')).toBeVisible({ timeout: 15_000 });
  // The notice of the last removal does not belong in the picture.
  await expect(page.getByRole('button', { name: 'Undo', exact: true })).toHaveCount(0, { timeout: 10_000 });
  // Give the album titles room alongside the open queue.
  const viewport = page.viewportSize()!;
  await page.setViewportSize({ width: 1440, height: 810 });
  await save(page, 'home');
  // Close the right queue drawer so remaining views have full studio canvas width.
  await queueToggle.click();
  await page.setViewportSize(viewport);

  // 3. discover.png: Discover For You (Seasonal Spotlight, Right Now Moments, Daily Mixes).
  await page.getByRole('link', { name: 'Discover', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Discover', exact: true })).toBeVisible();
  await expect(page.getByText('Right Now')).toBeVisible();
  await expect(page.getByText('Daily Mix 1')).toBeVisible({ timeout: 20_000 });
  // Scroll gently to the Discover sub-navigation strip so Daily Mix 1-3 titles
  // and artist subtitles appear cleanly above the player bar without clipping.
  await page
    .getByRole('navigation', { name: 'Discover sections' })
    .evaluate((nav) => {
      nav.style.scrollMarginTop = '6px';
      nav.scrollIntoView({ block: 'start' });
    });
  await save(page, 'discover');

  // 4. vibe.png: Discover -> Play a Mood (quick moods, filters and matching songs).
  await page.getByRole('button', { name: 'Play a Mood', exact: true }).click();
  await expect(page.getByText('Late Night Calm').first()).toBeVisible({ timeout: 15_000 });
  await page.getByRole('button', { name: /Late Night Calm/ }).first().click();
  await expect(page.getByTestId('mood-panel')).toContainText('142', { timeout: 15_000 });
  await expect(page.getByText('Solstice Echoes').first()).toBeVisible({ timeout: 15_000 });
  await page
    .getByRole('navigation', { name: 'Discover sections' })
    .evaluate((nav) => {
      nav.style.scrollMarginTop = '6px';
      nav.scrollIntoView({ block: 'start' });
    });
  await save(page, 'vibe');

  // 5. dashboard.png: Library -> Stats (Library Insights, Taste DNA, Rating Distribution, Top Genres).
  await page.getByRole('link', { name: 'Library', exact: true }).click();
  await expect(page).toHaveURL(/\/library(?:\?|$)/);
  await page.getByRole('tab', { name: 'Stats', exact: true }).click();
  await expect(page.getByText('Rating Distribution')).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText('Your Taste DNA')).toBeVisible();
  await save(page, 'dashboard');

  // 6. library-care.png: Library -> Care Studio (6 health cards + Backfill preview).
  await page.getByRole('tab', { name: 'Care', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Library Care', exact: true })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText('Missing Cover Art')).toBeVisible();
  await expect(page.getByText('Duplicate Groups')).toBeVisible();
  await page.getByRole('button', { name: 'Preview Changes' }).click();
  await expect(page.getByText('Snowline Telemetry')).toBeVisible({ timeout: 15_000 });
  await save(page, 'library-care');

  // 7. search.png: Unified Search showing Catalog cover art & Acquire & Play.
  await openSoulseekSearch(page);
  await expect(page.getByText('All services online')).toBeVisible({ timeout: 60_000 });
  await performSearch(page, 'Driftwood Codes', 'ALL');
  await expect(page.getByRole('heading', { name: 'Catalog', exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText('Static Harbor').first()).toBeVisible({ timeout: 15_000 });
  await page
    .locator('form', { has: page.locator('#search-query') })
    .evaluate((form) => {
      form.style.scrollMarginTop = '16px';
      form.scrollIntoView({ block: 'start' });
    });
  await save(page, 'search');

  // 8. settings.png: show the service checks for the seeded administrator.
  await openSettings(page);
  await page.getByRole('tab', { name: 'System', exact: true }).click();
  const status = page.locator('#settings-focus-status');
  await expect(status.getByText('Everything looks good')).toBeVisible();
  await status.getByRole('button', { name: 'Show details' }).click();
  await expect(status.getByRole('button', { name: 'Hide details' })).toBeVisible();
  await save(page, 'settings');

  // 9. downloads.png: Transfers drawer over Album Detail (captured last so
  // the 4 Active badge never lingers in earlier screenshots).
  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await page.getByText('Night Garden').first().click();
  await expect(page.getByRole('heading', { name: 'Night Garden', exact: true })).toBeVisible({ timeout: 15_000 });
  transfers.push({
    artist: 'Hollow Pines',
    album: 'Night Garden',
    titles: ['Moth Lantern', 'Cold Frame', 'Wisteria', 'Greenhouse Radio', 'Orchard Wall'],
    single: {
      artist: 'Hollow Pines',
      album: 'Night Garden Sessions',
      title: 'Orchard Wall',
      percent: 41,
      speed: 940_000,
    },
  });
  await openDownloadsPanel(page);
  await expandCollapsedAlbumCards(page);
  await expect(page.getByTestId('downloads-drawer-panel').getByText('In library').first()).toBeVisible();
  await save(page, 'downloads');
  await page.getByRole('button', { name: 'Close downloads' }).click();
  transfers.clear();

  expect(outside).toEqual([]);
});

test('desktop empty-library onboarding showcase screenshot', async ({ page }) => {
  const outside = await stageOutside(page);
  await stageApp(page);

  const user = uniqueUser('onboarding');
  await registerUser(page.request, user);
  await loginViaApi(page.context(), user);

  // Override seeded library slices on this isolated page so onboarding renders cleanly
  // with Navidrome linked, a clean showcase username matching home.png/settings.png,
  // and a personal folder ready (zero warning banners or admin checklist cards).
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch();
    expect(response.ok(), `${route.request().url()}: ${response.status()}`).toBeTruthy();
    const me = (await response.json()) as Record<string, unknown>;
    await route.fulfill({
      response,
      json: { ...me, username: 'admin', role: 'user', navidrome_status: 'Connected' },
    });
  });
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    expect(response.ok(), `${route.request().url()}: ${response.status()}`).toBeTruthy();
    const boot = (await response.json()) as Record<string, unknown>;
    await route.fulfill({
      response,
      json: {
        ...boot,
        username: 'admin',
        is_admin: false,
        navidrome: boot.navidrome ?? {
          base_url: '/api/navidrome-proxy',
          username: 'admin',
          subsonic_salt: 'showcase-salt',
          subsonic_token: 'showcase-token',
          api_version: '1.16.1',
          client_name: 'Soulbeet',
          server_version: '0.55.0',
        },
      },
    });
  });
  await page.route('**/api/discovery/contextual-mixes*', (route) => route.fulfill({ json: [] }));
  await page.route('**/api/discovery/pending*', (route) => route.fulfill({ json: [] }));
  await page.route('**/api/library-import/active*', (route) =>
    route.fulfill({ json: { library_batch_id: null, playlist_job_ids: [] } }),
  );
  await page.route('**/api/navidrome/library-stats', (route) =>
    route.fulfill({
      json: {
        total_tracks: 0,
        rated_tracks: 0,
        unrated_tracks: 0,
        average_rating: 0,
        rating_distribution: [0, 0, 0, 0, 0],
        total_albums: 0,
        total_artists: 0,
        total_plays: 0,
        total_duration_secs: 0,
        top_played_artists: [],
        top_played_tracks: [],
        genres: [],
      },
    }),
  );
  await page.route('**/rest/getAlbumList2*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2: {} } },
    }),
  );
  await page.route('**/rest/getPlaylists*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', playlists: {} } },
    }),
  );
  await page.route('**/rest/getStarred2*', (route) =>
    route.fulfill({
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', starred2: {} } },
    }),
  );

  await page.goto('/');
  await expect(
    page.getByRole('heading', { name: 'Your studio is ready for its first record.' }),
  ).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText(/Link your Navidrome account/)).toBeHidden();
  await expect(page.getByText('Connect Navidrome to browse playlists.')).toBeHidden();
  await save(page, 'onboarding');

  expect(outside).toEqual([]);
});
