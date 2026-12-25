// Standalone on a Linux Docker host: npm run fixtures, build soulbeet:e2e,
// then npx tsx tests/fresh-stack.ts. Uses no seeded data or external accounts.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { chromium, expect, type APIRequestContext, type Browser, type Page } from '@playwright/test';
import { loginViaApi, openConfigTab, openSettings, shippedAdmin, uniqueUser } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

const scratch = process.env.RUNNER_TEMP ?? join(homedir(), '.cache', 'soulbeet-e2e');
mkdirSync(scratch, { recursive: true });
const directory = mkdtempSync(join(scratch, 'fresh-'));
const env: NodeJS.ProcessEnv = { PATH: process.env.PATH, HOME: homedir() };
const owner = uniqueUser('owner');
const nickname = uniqueUser('listener').username;

function docker(...args: string[]) {
  return execFileSync('docker', args, {
    cwd: directory,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  }).trim();
}

function compose(...args: string[]) {
  return docker('compose', '-f', 'compose.yaml', '-f', 'compose.fresh.yml', ...args);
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

async function saveSources(page: Page) {
  const [response] = await Promise.all([
    page.waitForResponse(
      r => new URL(r.url()).pathname === '/api/setup/sources' && r.request().method() === 'POST',
      { timeout: 90000 },
    ),
    page.locator('#setup-save-sources').click(),
  ]);
  expect(response.status()).toBe(200);
  const state = await response.json();
  expect(state.error).toBeNull();
  expect(state.pending).toBe(false);
  return state;
}

async function manageSources(page: Page) {
  await openSettings(page);
  await openConfigTab(page);
  await page.locator('#manage-music-sources').click();
  await expect(page.locator('#source-setup')).toBeVisible();
}

function seedMusic() {
  const audio = join(e2eRoot, '.fixtures/audio');
  const song = readdirSync(audio).find(name => name.endsWith('.flac'));
  if (!song) throw new Error('Run npm run fixtures first');
  compose('cp', join(audio, song), `soulbeet:/music/${owner.username}/Café & friends.flac`);
  compose('exec', '-T', 'soulbeet', '/usr/bin/python3', '-c', `
from pathlib import Path
from shutil import copyfile
home = Path("/music/${owner.username}")
(home / "notes.txt").write_text("private")
for path in [home / "Discovery/Unrated.flac", Path("/music/Other/Private.flac")]:
    path.parent.mkdir(exist_ok=True)
    copyfile(home / "Café & friends.flac", path)
`);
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

async function firstRun(browser: Browser) {
  const { context } = await start(browser);
  const page = await context.newPage();
  const api = context.request;
  expect(await (await api.get('/api/setup/owner')).json()).toBe(true);
  expect((await api.get('/api/setup/sources')).status()).toBe(401);
  expect((await api.post('/api/auth/login', { data: shippedAdmin })).status()).toBe(403);
  expect((await api.post('/api/auth/register', { data: uniqueUser() })).status()).toBe(403);

  await page.goto('/');
  await page.locator('#setup-owner-name').fill(owner.username);
  await page.locator('#setup-owner-password').fill(owner.password);
  await page.locator('#setup-create-owner').click();
  await expect(page.locator('#source-setup')).toBeVisible({ timeout: 60000 });
  expect(await (await api.get('/api/setup/mode')).json()).toBe('FirstRun');
  expect(await (await api.get('/api/auth/me')).json()).toMatchObject({
    username: owner.username, role: 'admin', password_change_required: false, navidrome_status: 'Connected',
  });
  expect(await (await api.get('/api/folder')).json()).toMatchObject({ path: `/music/${owner.username}` });
  await expect(page.locator('#setup-source-slskd')).toHaveAttribute('aria-checked', 'false');
  const local = await saveSources(page);
  expect(local.enabled).toEqual([]);
  expect(local.soulseek).toMatchObject({ username: null, connected: false, sharing: false });
  expect(local.direct_available).toBe(false);
  await expect(page.locator('#source-setup')).toBeHidden();
  expect(await (await api.get('/api/backends/enabled')).json()).toEqual([]);

  seedMusic();
  await manageSources(page);
  await page.locator('#setup-source-archive').click();
  await page.locator('#setup-source-slskd').click();
  await page.locator('#setup-soulseek-name').fill(nickname);
  await page.locator('#setup-generate-password').click();
  await expect(page.locator('#setup-soulseek-password')).not.toHaveValue('');
  await expect(page.locator('#setup-soulseek-share')).toHaveAttribute('aria-checked', 'false');
  await page.locator('#setup-soulseek-share').click();
  await saveSources(page);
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
  await loginViaApi(context, owner);
  expect(await (await api.get('/api/users')).json()).toHaveLength(1);
  expect(await (await api.get('/api/setup/mode')).json()).toBe('Owner');
  await checkSharing(api);
  const page = await context.newPage();
  await page.goto('/');
  await manageSources(page);
  await expect(page.locator('#setup-soulseek-status')).toHaveAttribute('data-connected', 'true');
  await expect(page.locator('#setup-soulseek-password')).toHaveCount(0);
  await expect(page.locator('#setup-soulseek-sharing')).toContainText('1');
  await page.locator('#setup-source-archive').click();
  await page.locator('#setup-soulseek-share').click();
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
const config = JSON.parse(compose('config', '--format', 'json'));
expect(config.networks.default.internal).toBe(true);
expect(config.services.slskd.environment.SLSKD_SLSK_ADDRESS).toBe('soulseek');
expect(config.services.setup.image).toBe('soulbeet:e2e');
expect(config.services.soulbeet.image).toBe('soulbeet:e2e');
const browser = await chromium.launch();
try {
  await firstRun(browser);
  compose('down');
  await afterRestart(browser);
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
