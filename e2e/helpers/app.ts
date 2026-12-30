// Talks to the app's HTTP API directly for test setup (user registration,
// login cookies, folders), so specs only exercise the UI flows they are
// actually about. URLs are relative so each project's baseURL picks the
// instance.

import { randomUUID } from 'node:crypto';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import type { APIRequestContext, BrowserContext, Locator, Page } from '@playwright/test';
import { expect } from '@playwright/test';
import { audioFileName, type PeerShare } from '../fixtures/dataset.js';
import {
  appAdminPassword,
  e2eRoot,
  mcpMusicDirForApp,
  musicDirForApp,
  musicDirOnHost,
  slskdApiKey,
  slskdUrlForApp,
} from './env.js';

export interface TestUser {
  username: string;
  password: string;
}

/** The seeded admin with the shipped password, which signs in only to choose a new one. */
export const shippedAdmin: TestUser = { username: 'admin', password: 'admin' };

/** The seeded admin once setup.app.ts chose its password. */
export const admin: TestUser = { username: 'admin', password: appAdminPassword };

export function uniqueUser(prefix = 'user'): TestUser {
  return {
    username: `${prefix}-${randomUUID().slice(0, 8)}`,
    password: `pw-${randomUUID().slice(0, 12)}`,
  };
}

export async function registerUser(request: APIRequestContext, user: TestUser): Promise<void> {
  const response = await request.post('/api/auth/register', {
    data: { username: user.username, password: user.password },
  });
  expect(response.ok(), `register ${user.username}: ${response.status()}`).toBeTruthy();
}

/**
 * Logs in through the API and plants the auth cookie into the browser
 * context. The login UI itself is covered by auth.spec.ts.
 */
export async function loginViaApi(context: BrowserContext, user: TestUser): Promise<void> {
  const response = await context.request.post('/api/auth/login', {
    data: { username: user.username, password: user.password },
  });
  expect(response.ok(), `login ${user.username}: ${response.status()}`).toBeTruthy();
}

/**
 * Changes the password of the user logged in to the context through the API,
 * from `current` (the one the login form takes) to `password`.
 */
export async function changePassword(
  context: BrowserContext,
  current: string,
  password: string,
): Promise<void> {
  const response = await context.request.post('/api/users/password', {
    data: { current_password: current, password },
  });
  expect(response.ok(), `change password: ${response.status()}`).toBeTruthy();
}

/**
 * Signs `context` in to the seeded admin with the shipped password, then
 * chooses `password`, as the first sign-in of a fresh install does. The
 * context keeps the session the change renews.
 */
export async function chooseAdminPassword(context: BrowserContext, password: string): Promise<void> {
  await loginViaApi(context, shippedAdmin);
  await changePassword(context, shippedAdmin.password, password);
}

/**
 * Creates a per-test music folder for the user and returns its app-side path.
 * The name is made unique so retries and reruns never hit another user's folder.
 */
export async function createFolder(
  context: BrowserContext,
  name: string,
): Promise<{ name: string; path: string }> {
  const unique = `${name}-${randomUUID().slice(0, 8)}`;
  const path = `${musicDirForApp}/${unique}`;
  const response = await context.request.post('/api/folders', {
    data: { name: unique, path },
  });
  expect(response.ok(), `create folder ${unique}: ${response.status()}`).toBeTruthy();
  return { name: unique, path };
}

/**
 * Makes {musicDirOnHost}/{prefix}-{8 hex} and the seeds' parent directories on
 * the host, copies each .fixtures/audio/{audioFileName(seed)} to its
 * relativePath, then creates the folder at {mcpMusicDirForApp}/{name} for the
 * user logged in to `context`. The runner creates the directories, so it can
 * seed them; the app runs as root and can write into them.
 */
export async function seededFolder(
  context: BrowserContext,
  prefix: string,
  seeds: (Pick<PeerShare, 'recordingMbid' | 'format'> & { relativePath: string })[],
): Promise<{ name: string; path: string; hostPath: string }> {
  const name = `${prefix}-${randomUUID().slice(0, 8)}`;
  const hostPath = join(musicDirOnHost, name);
  mkdirSync(hostPath);
  for (const seed of seeds) {
    const target = join(hostPath, seed.relativePath);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(join(e2eRoot, '.fixtures', 'audio', audioFileName(seed)), target);
  }
  const path = `${mcpMusicDirForApp}/${name}`;
  const response = await context.request.post('/api/folders', { data: { name, path } });
  expect(response.ok(), `create folder ${name}: ${response.status()}`).toBeTruthy();
  return { name, path, hostPath };
}

/**
 * Clicks the confirm button of the ConfirmModal showing `message`: the last
 * button inside the `<dialog role="dialog">` holding the message.
 */
export async function confirmIn(page: Page, message: string): Promise<void> {
  const dialog = page.getByRole('dialog').filter({ has: page.getByText(message, { exact: true }) }).last();
  // A press right after the one that opened it does not count.
  await dialog.waitFor();
  await page.waitForTimeout(600);
  await dialog.getByRole('button').last().click();
}

/**
 * Points the app at slskd through Settings > Connections and allows `musicDir` as a
 * folder root, as the logged-in admin of `page`. slskd config is app-wide
 * (app_config table), not per-user.
 */
export async function configureInstance(page: Page, slskdUrl: string, musicDir: string): Promise<void> {
  await openSettings(page);
  await openConfigTab(page);

  await page.getByPlaceholder('http://localhost:5030').fill(slskdUrl);
  await page.locator('#slskd-api-key').fill(slskdApiKey);
  await page.getByRole('button', { name: 'Save Configuration' }).click();

  await expect(page.getByText('Configuration saved')).toBeVisible();

  // Folders may only be created under a root the admin allows.
  const roots = await page.request.post('/api/folders/roots', {
    data: { path: musicDir },
  });
  expect(roots.ok(), `allow folder root: ${roots.status()}`).toBeTruthy();
}

/**
 * The global app configuration every project needs first: chooses the seeded
 * admin's password, then points the app at the slskd stub through the real
 * settings UI. The migration seeds admin/admin, which signs in only to choose
 * a new password. The change renews the session, so the page is signed in. A
 * rerun against the same database finds the password chosen and signs in
 * with it.
 */
export async function configureApp(page: Page): Promise<void> {
  const shipped = await page.request.post('/api/auth/login', { data: shippedAdmin });
  if (shipped.ok()) {
    await chooseAdminPassword(page.context(), appAdminPassword);
    await page.goto('/');
  } else {
    await loginViaUi(page, admin);
  }
  await configureInstance(page, slskdUrlForApp, musicDirForApp);
}

export async function loginViaUi(page: Page, user: TestUser): Promise<void> {
  await page.goto('/login');
  await page.getByPlaceholder('Enter username').fill(user.username);
  await page.getByPlaceholder('Enter password').fill(user.password);
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await expect(page).toHaveURL(/\/$/);
}

/**
 * Opens the settings page through the navbar.
 */
export async function openSettings(page: Page): Promise<void> {
  await page.getByRole('link', { name: 'Settings', exact: true }).click();
  await expect(page).toHaveURL(/\/settings(?:\?|$)/);
}

// Focusing an editor may scroll the main view. The search bar and player must stay put.
export async function shellPositions(page: Page) {
  const [header, player] = await Promise.all([
    page.getByRole('banner').evaluate((el) => el.getBoundingClientRect().top),
    page.getByRole('contentinfo', { name: 'Audio player' }).evaluate((el) => el.getBoundingClientRect().top),
  ]);
  return { header, player };
}

/**
 * Opens the Connections tab of the settings page.
 */
export async function openConfigTab(page: Page): Promise<void> {
  await page.getByRole('tab', { name: 'Connections', exact: true }).click();
}

/**
 * Opens the My Library tab of the settings page.
 */
export async function openLibraryTab(page: Page): Promise<void> {
  await page.getByRole('tab', { name: 'My Library', exact: true }).click();
}

export type SearchFilterType = 'ALL' | 'ALBUM' | 'TRACK' | 'ARTIST';

const FILTER_TABS: Record<SearchFilterType, string> = {
  ALL: 'All',
  ALBUM: 'Albums',
  TRACK: 'Tracks',
  ARTIST: 'Artists',
};

/**
 * Opens the unified Studio search view (/search), which hosts the single-box
 * Deezer + MusicBrainz catalog search and the multi-backend source picker.
 */
export async function openSoulseekSearch(page: Page): Promise<void> {
  if (new URL(page.url()).pathname !== '/search') {
    await page.getByRole('link', { name: 'Search', exact: true }).click();
  }
  await expect(page).toHaveURL(/\/search(?:\?|$)/);
  await expect(page.locator('#search-query')).toBeVisible();
}

/**
 * Runs a unified metadata search through the single search box and waits for
 * the Catalog section to settle. When `type` is provided, activates the
 * corresponding tab (`All`, `Tracks`, `Albums`, or `Artists`). The app
 * spaces MusicBrainz requests out (1 req/s by design), so fallback searches
 * under parallel test load can take a while to come back.
 */
export async function performSearch(
  page: Page,
  query: string,
  type: SearchFilterType = 'ALL',
  artist?: string,
): Promise<void> {
  await openSoulseekSearch(page);
  await page.getByRole('tab', { name: FILTER_TABS[type], exact: true }).click();
  const fullQuery = [artist?.trim(), query.trim()].filter(Boolean).join(' ');
  const input = page.locator('#search-query');
  const searchDone = page.waitForResponse(
    (response) =>
      new URL(response.url()).pathname === '/api/metadata/search/unified' &&
      response.request().method() === 'POST',
    { timeout: 45_000 },
  );
  await input.fill(fullQuery);
  await input.press('Enter');
  await searchDone;
  await expect(page.getByText('Searching…', { exact: true })).toBeHidden({ timeout: 45_000 });
  await expect(
    page.getByRole('heading', { name: 'Catalog', exact: true }).or(noticeCard(page)).first(),
  ).toBeVisible({ timeout: 45_000 });
}

/** The card that says why there are no rows of the catalog, or no files. */
export function noticeCard(page: Page): Locator {
  return page.locator('[data-notice-card]').filter({ visible: true });
}

/** What the catalogs have, below what stands in the library. */
export function catalogSection(page: Page): Locator {
  return page.locator('section', {
    has: page.getByRole('heading', { name: 'Catalog', exact: true }),
  });
}

/** The first song or album of the catalog whose row says `text`. */
export function catalogRow(page: Page, text: string | RegExp): Locator {
  return catalogSection(page).getByRole('listitem').filter({ hasText: text }).first();
}

/** Counts the requests that ask for music from now on. */
export function countDownloads(page: Page): string[] {
  const asked: string[] = [];
  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    if (/^\/api\/(auto-download|acquire-and-play|downloads\/queue)$/.test(pathname)) {
      asked.push(pathname);
    }
  });
  return asked;
}

/** Downloads an album with the arrow of its row. */
export async function downloadAlbumRow(row: Locator): Promise<void> {
  await row.getByRole('button', { name: /^Download / }).click();
}

/** Downloads a song without playing it, from the menu of its row. */
export async function downloadTrackRow(row: Locator, options?: { tap?: boolean }): Promise<void> {
  const more = row.getByRole('button', { name: /^More options for / });
  const item = row.getByRole('menuitem', { name: 'Download only' });
  if (options?.tap) {
    await more.tap();
    await item.tap();
  } else {
    await more.click();
    await item.click();
  }
}

/** Waits until the download of a row went wrong, and reads why in its menu. */
export async function expectNotDownloaded(row: Locator, why: string, timeout = 90_000) {
  await expect(row).toContainText('Couldn’t download', { timeout });
  await row.getByRole('button', { name: /^More options for / }).click();
  await expect(row.getByText(why, { exact: true })).toBeVisible();
  await row.page().keyboard.press('Escape');
}

/** Opens Download options for a song or an album, from the menu of its row. */
export async function searchTrackSources(row: Locator, options?: { tap?: boolean }): Promise<void> {
  const more = row.getByRole('button', { name: /^More options for / });
  const item = row.getByRole('menuitem', { name: 'Choose a source' });
  if (options?.tap) {
    await more.tap();
    await item.tap();
  } else {
    await more.click();
    await item.click();
  }
}

/** The heading of the page that lists the sources of an album or a song. */
export function downloadOptions(page: Page): Locator {
  return page.getByRole('heading', { name: 'Download options', exact: true });
}

/** The cards of the sources from `service`, the best first. */
export function sourceCards(page: Page, service: string): Locator {
  return page.getByTestId('source').filter({ hasText: service });
}

/** Waits until the bar takes a tap on the place of its last one: a double tap must send nothing. */
export async function letDoubleTapPass(page: Page): Promise<void> {
  await page.waitForTimeout(600);
}

/** Ticks every song of `source`, which is opened first, and downloads them. */
export async function downloadSource(page: Page, source: Locator): Promise<void> {
  const head = source.locator('button[aria-expanded]').first();
  if ((await head.getAttribute('aria-expanded')) === 'false') {
    await head.click();
  }
  // A source with one song has no box for all of them.
  await source.getByRole('checkbox').first().click();
  await page
    .getByTestId('download-bar')
    .getByRole('button', { name: /^Download \(\d+\)$/ })
    .click();
}

/** Opens the status line in the account settings, which lists each service. */
export async function openServiceStatus(page: Page): Promise<void> {
  await page.goto('/settings?tab=account');
  await page
    .locator('summary')
    .filter({ hasText: /attention|online|Checking/ })
    .click();
}

export function downloadsPanel(page: Page): Locator {
  return page.getByTestId('downloads-drawer-panel');
}

export async function openDownloadsPanel(page: Page): Promise<void> {
  await page.getByRole('button', { name: 'Active transfers drawer' }).click();
  await expect(
    downloadsPanel(page).getByRole('heading', { name: 'Transfers', exact: true }),
  ).toBeVisible();
}

export type TransferSection =
  | 'needs-source'
  | 'needs-match'
  | 'needs-attention'
  | 'failed'
  | 'in-progress'
  | 'completed';

/** The title the list gives a file: its name without the track number and the extension. */
function songTitle(remotePath: string): string {
  const name = remotePath.split(/[\\/]/).pop()!;
  return name.replace(/\.[a-z0-9]+$/i, '').replace(/^\d{1,3}( - |\. | _ |-|\.| )/, '');
}

/** The row of a song downloaded by itself, in the downloads panel or only one section of it. */
export function transferRow(page: Page, remotePath: string, section?: TransferSection): Locator {
  const panel = downloadsPanel(page);
  const within = section ? panel.getByTestId(`transfers-${section}`) : panel;
  return within.getByRole('group', { name: songTitle(remotePath), exact: true });
}

/** The line of a song in the downloads panel: a row by itself, or one of an opened album. */
function songLine(page: Page, remotePath: string): Locator {
  const inAlbum = downloadsPanel(page)
    .getByTestId('transfer-row')
    .getByRole('listitem')
    .filter({ has: page.getByText(songTitle(remotePath), { exact: true }) });
  return transferRow(page, remotePath).or(inAlbum);
}

/** Opens every album in the downloads panel, so the lines of its songs show. */
export async function expandCollapsedAlbumCards(page: Page): Promise<void> {
  const collapsed = downloadsPanel(page)
    .getByTestId('transfer-row')
    .getByRole('button', { name: /\d+ tracks?/, expanded: false });
  const initial = await collapsed.count();
  for (let i = 0; i < initial; i++) {
    const first = collapsed.first();
    if (!(await first.isVisible())) {
      break;
    }
    await first.click().catch(() => {});
  }
}

async function revealed(page: Page, target: Locator, timeout: number): Promise<void> {
  await expect
    .poll(
      async () => {
        if (await target.isVisible()) {
          return true;
        }
        await expandCollapsedAlbumCards(page);
        return await target.isVisible();
      },
      { timeout, intervals: [250, 500, 1000] },
    )
    .toBe(true);
}

/** Waits until the song is on the downloads panel, opening the album it is in. */
export async function revealTransferRow(
  page: Page,
  remotePath: string,
  timeout = 60_000,
): Promise<Locator> {
  const line = songLine(page, remotePath);
  await revealed(page, line, timeout);
  return line;
}

/**
 * Waits until the downloads panel says the song was imported, opening the album it is in. An account
 * without Navidrome has no library that could show it.
 */
export async function expectImported(
  page: Page,
  remotePath: string,
  timeout = 120_000,
): Promise<void> {
  const line = songLine(page, remotePath);
  await revealed(page, line.getByText('Imported', { exact: true }), timeout);
}

/** Picks an action of a row from its menu. */
export async function pickRowAction(row: Locator, name: string): Promise<void> {
  await row.getByRole('button', { name: /^Actions for / }).click();
  await row.getByRole('menuitem', { name }).click();
}

/** Opens the details dialog of a row. */
export async function openRowDetails(row: Locator): Promise<Locator> {
  await pickRowAction(row, 'Details');
  const dialog = row.page().getByRole('dialog', { name: /^Details for / });
  await expect(dialog).toBeVisible();
  return dialog;
}

/** A value of the details dialog, such as the result of the download. */
export function detail(dialog: Locator, value: string | RegExp): Locator {
  return dialog.getByRole('definition').filter({ hasText: value });
}

export async function updateSettings(
  context: BrowserContext,
  update: Record<string, boolean | string | number>,
): Promise<void> {
  const response = await context.request.post('/api/settings', { data: { update } });
  expect(response.ok(), `update settings: ${response.status()}`).toBeTruthy();
}

/** Half a second after the last press and movement, a press may turn on the deletion of files. */
export async function untilDeletionCanBeTurnedOn(control: Locator): Promise<void> {
  await control.scrollIntoViewIfNeeded();
  await control.page().waitForTimeout(600);
}

export async function setLossyFallback(
  context: BrowserContext,
  lossyFallback: 'never' | 'ask' | 'auto',
): Promise<void> {
  await updateSettings(context, { lossy_fallback: lossyFallback });
}

// Transfer tests count the files and requests from one explicit download.
export async function disableBackgroundDownloads(context: BrowserContext): Promise<void> {
  await updateSettings(context, {
    discovery_enabled: false,
    discovery_seasonal_enabled: false,
    archival_upgrade_mode: 'off',
  });
}

/** A registered, logged-in user with their own folder: the common baseline. */
export async function freshSession(
  context: BrowserContext,
  page: Page,
  folderName: string,
): Promise<{ user: TestUser; folder: { name: string; path: string } }> {
  const user = uniqueUser();
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  await disableBackgroundDownloads(context);
  const folder = await createFolder(context, folderName);
  await page.goto('/');
  return { user, folder };
}

/** The room between two parts of a page that stand one above the other. */
export async function gapBetween(above: Locator, below: Locator): Promise<number> {
  const [a, b] = [await above.boundingBox(), await below.boundingBox()];
  if (!a || !b) return Number.NaN;
  return Math.round(b.y - a.y - a.height);
}
