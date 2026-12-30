// Standalone on a Linux Docker host: npm run fixtures, build soulbeet:e2e with TIER=full,
// then npx tsx tests/fresh-stack.ts. Uses no seeded data or external accounts.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { chromium, expect, type APIRequestContext, type Browser, type Page } from '@playwright/test';
import {
  catalogRow, downloadAlbumRow, downloadsPanel, loginViaApi, loginViaUi, openConfigTab,
  openDownloadsPanel, openSettings, shippedAdmin, uniqueUser,
} from '../helpers/app.js';
import { thimbleHymn, wirelessOrchards } from '../fixtures/dataset.js';
import { e2eRoot } from '../helpers/env.js';

const scratch = process.env.RUNNER_TEMP ?? join(homedir(), '.cache', 'soulbeet-e2e');
mkdirSync(scratch, { recursive: true });
const directory = mkdtempSync(join(scratch, 'fresh-'));
const env: NodeJS.ProcessEnv = { PATH: process.env.PATH, HOME: homedir() };
const owner = uniqueUser('owner');
const nickname = uniqueUser('listener').username;
const archive = process.argv.includes('--archive');

function docker(...args: string[]) {
  return execFileSync('docker', args, {
    cwd: directory,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  }).trim();
}

function compose(...args: string[]) {
  const extra = archive ? ['-f', 'compose.fresh-archive.yml'] : [];
  return docker('compose', '-f', 'compose.yaml', '-f', 'compose.fresh.yml', ...extra, ...args);
}

function serviceUrl(name: string, port: number) {
  const id = compose('ps', '-q', name);
  const ip = docker('inspect', '-f', '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}', id);
  return `http://${ip}:${port}`;
}

async function start(browser: Browser) {
  compose('up', '-d');
  const baseURL = serviceUrl('soulbeet', 9765);
  const context = await browser.newContext({ baseURL, locale: 'en-US' });
  await context.route('**/*', route =>
    new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort());
  const probes = [
    baseURL + '/healthz',
    serviceUrl('navidrome', 4533) + '/ping',
    serviceUrl('slskd', 5030) + '/health',
  ];
  await Promise.all(probes.map(url => expect.poll(async () => {
    const response = await context.request.get(url, { timeout: 2000 }).catch(() => null);
    return response?.ok();
  }, { timeout: 60000, message: `Waiting for ${url}` }).toBe(true)));
  return { context, baseURL };
}

async function saveSources(page: Page, expectedError: string | null = null) {
  const [response] = await Promise.all([
    page.waitForResponse(
      r => new URL(r.url()).pathname === '/api/setup/sources' && r.request().method() === 'POST',
      { timeout: 90000 },
    ),
    page.locator('#setup-save-sources').click(),
  ]);
  expect(response.status()).toBe(200);
  const state = await response.json();
  expect(state.error).toBe(expectedError);
  if (!expectedError) expect(state.pending).toBe(false);
  return state;
}

async function manageSources(page: Page) {
  await openSettings(page);
  await openConfigTab(page);
  await page.locator('#manage-music-sources').click();
  await expect(page.locator('#source-setup')).toBeVisible();
}

function addMusic() {
  const song = join(e2eRoot, '.fixtures/audio', `${thimbleHymn.tracks[0]!.mbid}.flac`);
  compose('cp', song, `soulbeet:/music/${owner.username}/Café & friends.flac`);
  compose('exec', '-T', 'soulbeet', '/usr/bin/python3', '-c', `
from pathlib import Path
from shutil import copyfile
home = Path("/music/${owner.username}")
(home / "notes.txt").write_text("private")
for path in [home / ".hidden/Unrated.flac", Path("/music/Other/Private.flac")]:
    path.parent.mkdir(exist_ok=True)
    copyfile(home / "Café & friends.flac", path)
`);
}

async function playFirstAlbum(page: Page, title: string) {
  const play = page.getByRole('button', { name: `Play ${title}`, exact: true });
  await expect(play).toBeVisible({ timeout: 90000 });
  await play.click();
  // Verify a decoded, advancing audio stream, not just the player's label.
  await expect.poll(() => page.locator('audio').evaluateAll(elements =>
    elements.some(el => el instanceof HTMLAudioElement && !el.paused &&
      el.currentTime >= 1 && el.duration === 30 && !el.error)),
    { timeout: 30000, message: 'First album should play through Navidrome' }).toBe(true);
}

function exportedFiles() {
  // Inspect the same read-only mount slskd sees, excluding ownership markers.
  return compose('exec', '-T', 'slskd', 'find', '/public', '-path', '*/Music/*', '-type', 'f')
    .split('\n').filter(Boolean).map(path => path.split('/Music/').pop());
}

async function checkSharing(api: APIRequestContext) {
  // slskd scans asynchronously, both on a changed share and on cold startup.
  await expect.poll(async () => (await api.get('/api/setup/sources')).json(), { timeout: 60000 })
    .toMatchObject({
      pending: false, enabled: ['slskd', 'archive'],
      soulseek: { username: nickname, connected: true, sharing: true, shared_files: 1 },
    });
  expect(exportedFiles()).toEqual(['Café & friends.flac']);
}

async function createOwner(page: Page) {
  await page.locator('#setup-owner-name').fill(owner.username);
  await page.locator('#setup-owner-password').fill(owner.password);
  await page.locator('#setup-create-owner').click();
  await expect(page.locator('#source-setup')).toBeVisible({ timeout: 60000 });
}

async function accountFree(browser: Browser) {
  const { context } = await start(browser);
  const page = await context.newPage();
  await page.goto('/');
  await createOwner(page);
  await page.locator('#setup-source-archive').click();
  const state = await saveSources(page);
  expect(state.enabled).toEqual(['archive']);
  const firstSearch = page.locator('#first-song-search');
  await firstSearch.fill(wirelessOrchards.title);
  await firstSearch.press('Enter');
  await page.getByRole('tab', { name: 'Albums', exact: true }).click();
  const album = catalogRow(page, wirelessOrchards.title);
  await expect(album).toBeVisible({ timeout: 45000 });
  await downloadAlbumRow(album);
  await openDownloadsPanel(page);
  // A playable file can still be stuck in indexing. Require both outcomes.
  await expect(downloadsPanel(page).getByTestId('transfers-completed'))
    .toContainText(wirelessOrchards.title, { timeout: 180000 });
  await page.keyboard.press('Escape');
  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await playFirstAlbum(page, wirelessOrchards.title);
  expect(exportedFiles()).toEqual([]);
  await context.close();
}

async function firstRun(browser: Browser) {
  const { context } = await start(browser);
  const page = await context.newPage();
  const api = context.request;
  expect(await (await api.get('/api/setup/owner')).json()).toBe(true);
  expect((await api.get('/api/setup/sources')).status()).toBe(401);
  expect((await api.post('/api/auth/login', { data: shippedAdmin })).status()).toBe(403);
  expect((await api.post('/api/auth/register', { data: uniqueUser() })).status()).toBe(403);

  await page.goto('/');
  compose('exec', '-T', 'soulbeet', '/usr/bin/python3', '-c', `
from pathlib import Path
other = Path("/music/Other")
other.mkdir()
(other / "notes.txt").write_text("private")
`);
  await page.locator('#setup-owner-name').fill('Other');
  await page.locator('#setup-owner-password').fill(owner.password);
  await page.locator('#setup-create-owner').click();
  await expect(page.getByText(/Choose another name to keep those files private/)).toBeVisible();
  await createOwner(page);
  expect(await (await api.get('/api/setup/mode')).json()).toBe('FirstRun');
  expect(await (await api.get('/api/auth/me')).json()).toMatchObject({
    username: owner.username, role: 'admin', password_change_required: false, navidrome_status: 'Connected',
  });
  expect(await (await api.get('/api/folder')).json()).toMatchObject({ path: `/music/${owner.username}` });
  await expect(page.locator('#setup-source-slskd')).toHaveAttribute('aria-checked', 'false');
  await page.locator('#setup-more-sources').click();
  await expect(page.getByRole('checkbox', { name: 'YouTube Music' })).toBeVisible();
  await page.reload();
  await expect(page.locator('#source-setup')).toBeVisible();
  const local = await saveSources(page);
  expect(local.youtube_available).toBe(true);
  expect(local.enabled).toEqual([]);
  expect(local.soulseek).toMatchObject({ username: null, connected: false, sharing: false });
  expect(local.direct_available).toBe(false);
  await expect(page.locator('#source-setup')).toBeHidden();
  expect(await (await api.get('/api/backends/enabled')).json()).toEqual([]);

  await expect(page.getByText(`./music/${owner.username}`, { exact: false })).toBeVisible();
  await expect(page.locator('#first-song-search')).toHaveCount(0);
  await page.getByRole('button', { name: 'Scan & review files' }).click();
  await expect(page.getByText('No audio files found', { exact: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Manage music sources' }).click();
  await page.locator('#setup-source-archive').click();
  await page.locator('#setup-source-slskd').click();
  await page.locator('#setup-soulseek-name').fill('occupied');
  await page.locator('#setup-generate-password').click();
  await expect(page.locator('#setup-soulseek-password')).not.toHaveValue('');
  await expect(page.locator('#setup-soulseek-share')).toHaveAttribute('aria-checked', 'false');
  await page.locator('#setup-soulseek-share').click();
  const rejected = await saveSources(page, 'login');
  expect(rejected.soulseek).toMatchObject({ username: null, connected: false, sharing: false });
  expect(exportedFiles()).toEqual([]);
  await expect(page.getByRole('alert').filter({ hasText: /choose another nickname/ })).toBeVisible();
  await expect(page.locator('#setup-soulseek-password')).not.toHaveValue('');
  await page.locator('#setup-soulseek-name').fill(nickname);
  await saveSources(page);
  await expect(page.getByText(/Connected.*Sharing 0 songs/)).toBeVisible({ timeout: 60000 });
  await expect(page.locator('#first-song-search')).toBeVisible();

  // Add files *after* enabling sharing. Only an eligible track may cross the mount.
  await page.getByRole('button', { name: 'New import', exact: true }).click();
  addMusic();
  await page.getByRole('button', { name: 'Scan & review files' }).click();
  const review = page.getByRole('dialog');
  await expect(review.getByRole('radio', { name: /Leave files untouched/ })).toBeChecked();
  await review.getByRole('button', { name: 'Start Import' }).click();
  await playFirstAlbum(page, thimbleHymn.title);
  await checkSharing(api);
  await context.close();
}

async function afterRestart(browser: Browser) {
  const { context, baseURL } = await start(browser);
  const api = context.request;
  expect(await (await api.get('/api/setup/owner')).json()).toBe(false);
  expect((await api.post('/api/setup/owner', {
    headers: { Origin: baseURL },
    data: uniqueUser('second'),
  })).status()).toBe(409);
  const page = await context.newPage();
  await loginViaUi(page, owner);
  expect(await (await api.get('/api/users')).json()).toHaveLength(1);
  expect(await (await api.get('/api/setup/mode')).json()).toBe('Owner');
  await checkSharing(api);
  await playFirstAlbum(page, thimbleHymn.title);
  await manageSources(page);
  await expect(page.locator('#setup-soulseek-status')).toHaveAttribute('data-connected', 'true');
  await expect(page.locator('#setup-soulseek-password')).toHaveCount(0);
  // The editor takes its own snapshot and only refreshes on request. A new scan can
  // already be pending again after checkSharing saw the first completed scan.
  const count = page.locator('#setup-soulseek-sharing');
  const refresh = page.locator('#source-setup').getByRole('button', { name: 'Refresh', exact: true });
  const checking = 'Checking shared music…';
  await expect.poll(async () => {
    const text = await count.innerText();
    if (text === checking && await refresh.isEnabled()) await refresh.click();
    return text;
  }, { timeout: 60000, intervals: [500, 1000, 2000, 5000] }).not.toBe(checking);
  await expect(count).toHaveText('Sharing 1 song');
  const stale = await context.newPage();
  await stale.goto('/');
  await manageSources(stale);
  await expect(stale.locator('#setup-soulseek-share')).toHaveAttribute('aria-checked', 'true');
  // The new nickname needs fresh consent. Cancel can restore the old choice
  // only while that account still has a live grant.
  const change = page.locator('#setup-soulseek-login');
  const sharing = page.locator('#setup-soulseek-share');
  await change.click();
  await expect(sharing).toHaveAttribute('aria-checked', 'false');
  await change.click();
  await expect(sharing).toHaveAttribute('aria-checked', 'true');
  await change.click();
  await page.locator('#setup-soulseek-name').fill('occupied');
  await page.locator('#setup-soulseek-password').fill(uniqueUser().password);
  await sharing.click();
  const refused = await saveSources(page, 'login');
  expect(refused.soulseek).toMatchObject({ username: nickname, connected: true, sharing: false });
  expect(exportedFiles()).toEqual([]);
  await expect(page.getByRole('alert').filter({ hasText: /choose another nickname/ })).toBeVisible();
  await change.click();
  await expect(sharing).toHaveAttribute('aria-checked', 'false');
  await expect(page.locator('#setup-soulseek-sharing')).toHaveText('Sharing is off');
  await expect(page.getByRole('alert').filter({ hasText: /choose another nickname/ })).toBeHidden();
  const changed = await saveSources(stale, 'changed');
  expect(changed.soulseek.sharing).toBe(false);
  await expect(stale.locator('#setup-soulseek-share')).toHaveAttribute('aria-checked', 'false');
  await stale.close();
  await page.bringToFront();
  const stillPrivate = await saveSources(page);
  expect(stillPrivate.soulseek.sharing).toBe(false);
  expect(exportedFiles()).toEqual([]);
  await manageSources(page);
  await sharing.click();
  await saveSources(page);
  await checkSharing(api);
  await manageSources(page);
  await page.locator('#setup-source-archive').click();
  await sharing.click();
  const privateAgain = await saveSources(page);
  expect(privateAgain.enabled).toEqual(['slskd']);
  expect(privateAgain.soulseek).toMatchObject({ username: nickname, connected: true, sharing: false });
  expect(exportedFiles()).toEqual([]);

  const password = uniqueUser('changed').password;
  expect((await api.post('/api/users/password', {
    headers: { Origin: baseURL }, data: { current_password: owner.password, password },
  })).ok()).toBe(true);
  const fresh = await browser.newContext({ baseURL });
  expect((await fresh.request.post('/api/auth/login', { data: owner })).ok()).toBe(false);
  await loginViaApi(fresh, { username: owner.username, password });
  await fresh.close();
  await context.close();
}

copyFileSync(join(e2eRoot, '../compose.yaml'), join(directory, 'compose.yaml'));
expect(docker('compose', 'config', '--images').split('\n')).toContain('docker.io/docccccc/soulbeet:latest-full');
// Both setup and the server use the production image anchor. No .env file.
env.SOULBEET_IMAGE = 'soulbeet';
env.SOULBEET_TAG = 'e2e';
copyFileSync(join(e2eRoot, 'compose.fresh.yml'), join(directory, 'compose.fresh.yml'));
copyFileSync(join(e2eRoot, 'stubs/soulseek-login.py'), join(directory, 'soulseek-login.py'));
if (archive) {
  env.E2E_ROOT = e2eRoot;
  copyFileSync(join(e2eRoot, 'compose.fresh-archive.yml'), join(directory, 'compose.fresh-archive.yml'));
}
const config = JSON.parse(compose('config', '--format', 'json'));
expect(config.networks.default.internal).toBe(true);
expect(config.services.slskd.environment.SLSKD_SLSK_ADDRESS).toBe('soulseek');
expect(config.services.setup.image).toBe('soulbeet:e2e');
expect(config.services.soulbeet.image).toBe('soulbeet:e2e');
const browser = await chromium.launch();
try {
  if (archive) {
    await accountFree(browser);
  } else {
    await firstRun(browser);
    compose('down');
    await afterRestart(browser);
  }
} finally {
  await browser.close();
  compose('down', '-v');
  // Docker created root-owned directories inside this throwaway project.
  docker('run', '--rm', '--network=none', '--entrypoint=/usr/bin/python3', '-v', `${directory}:/work`,
    'soulbeet:e2e', '-c', `
from pathlib import Path
from shutil import rmtree
for child in Path("/work").iterdir():
    if child.is_dir():
        rmtree(child)
`);
  rmSync(directory, { recursive: true });
}
