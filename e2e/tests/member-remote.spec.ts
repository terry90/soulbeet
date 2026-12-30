// The two listeners have different music under the same song ID and devices with the
// same ID. Only the libraries are fixtures. The sessions, grants and Connect sockets are real.
import { type APIRequestContext, expect, type Page, test } from '@playwright/test';
import { registerUser, uniqueUser } from '../helpers/app.js';
import { openLibrary } from '../helpers/library.js';

const devices = (page: Page) => page.locator('#soulbeet-devices');
const player = (page: Page) => page.getByLabel('Audio player');
const heard = (page: Page) =>
  page.evaluate(() => Array.from(document.querySelectorAll('audio')).some((audio) => !audio.paused));

async function listen(page: Page, title: string) {
  await page.addInitScript(() => {
    sessionStorage.setItem('soulbeet.connect.device_id', 'same-browser');
    localStorage.setItem('soulbeet.connect.device_name', 'Kitchen');
  });
  const library = await openLibrary(page.context(), page, title);
  const { user_id, username }: { user_id: string; username: string } = await (await page.request.get('/api/auth/me')).json();
  await page.goto('/album/night');
  await page.getByRole('button', { name: `Play track 2, ${title} by Hollow Pines` }).click();
  await expect(player(page)).toContainText(title);
  await expect.poll(() => heard(page)).toBe(true);
  return { account: user_id, username, library };
}

type SharedPlayer = { grant_id: string; session: string; position_ms: number; volume: number | null };

async function sharedWith(request: APIRequestContext, account: string): Promise<SharedPlayer[]> {
  const response = await request.get('/api/connect/players', { params: { account } });
  expect(response.ok()).toBe(true);
  expect(response.headers()['cache-control']).toContain('no-store');
  return response.json();
}

test('sharing controls leaves both libraries and the member’s player alone and revocation ends control', async ({
  baseURL, browser, context, page, request,
}) => {
  const owner = await browser.newPage({ baseURL, locale: 'en-US' });
  try {
    const sent: string[] = [];
    const commands: string[] = [];
    const incoming: string[] = [];
    page.on('websocket', (ws) => {
      if (!ws.url().includes('/api/ws/connect')) return;
      ws.on('framesent', ({ payload }) => {
        const { type } = JSON.parse(payload.toString());
        sent.push(type);
      });
      ws.on('framereceived', ({ payload }) => {
        if (payload.toString().includes('Living room song')) incoming.push('private snapshot');
      });
    });
    const [alice, bob] = await Promise.all([listen(owner, 'Living room song'), listen(page, 'My song')]);
    page.on('request', (req) => {
      if (req.url().endsWith('/api/connect/control')) commands.push(req.postDataJSON().action.type);
    });
    await owner.getByRole('button', { name: 'Devices', exact: true }).click();
    const manage = devices(owner);
    const share = manage.getByRole('button', { name: 'Share controls' });
    await expect(share).toBeVisible();
    expect(await sharedWith(context.request, bob.account)).toEqual([]);
    await share.click();
    await manage.getByLabel('Choose a device').selectOption({ value: 'same-browser' });
    await manage.getByLabel('Member username').fill(bob.username);
    await manage.getByRole('button', { name: 'Allow control' }).click();
    const remove = manage.getByRole('button', { name: `Remove access · ${bob.username} · Kitchen`, exact: true });
    await expect(remove).toBeVisible();

    await page.getByRole('button', { name: 'Devices', exact: true }).click();
    const shared = devices(page).locator('[data-member-player]');
    await expect(shared).toContainText(alice.username);
    await expect(devices(page).getByText('No other device is online', { exact: true }).filter({ visible: true })).toHaveCount(0);
    await shared.click();
    const remote = devices(page).locator('[data-member-remote]');
    await expect(remote).toContainText('Living room song');
    await expect(remote.getByRole('button', { name: /Favorite|Drop|Queue|Transfer|Move|Keep/ })).toHaveCount(0);

    const currentPlayer = async () => {
      const players = await sharedWith(context.request, bob.account);
      expect(players).toHaveLength(1);
      return players[0]!;
    };
    // During a transition there may briefly be no player to report.
    const waitForReport = (check: (value: SharedPlayer) => void) =>
      expect(async () => check(await currentPlayer())).toPass({ timeout: 10_000 });
    const current = await currentPlayer();
    expect(current).toEqual({
      owner: alice.username, device_name: 'Kitchen', title: 'Living room song', artist: 'Hollow Pines',
      playing: true, position_ms: expect.any(Number), duration_ms: 60_000, volume: expect.any(Number),
      grant_id: expect.any(String), session: expect.any(String),
    });
    const target = { grant_id: current.grant_id, session: current.session };
    const outsider = uniqueUser();
    await registerUser(request, outsider);
    expect((await request.post('/api/auth/login', { data: outsider })).ok()).toBe(true);
    const { user_id: other } = await (await request.get('/api/auth/me')).json();
    expect(await sharedWith(request, other)).toEqual([]);
    const denied = await request.post('/api/connect/control', {
      data: { account: other, ...target, action: { type: 'pause' } },
    });
    expect(denied.status()).toBe(409);

    await remote.getByRole('slider', { name: 'Volume' }).fill('33');
    await waitForReport((report) => expect(report.volume).toBeCloseTo(0.33));
    const pause = remote.getByRole('button', { name: 'Pause', exact: true });
    await expect(pause).toBeEnabled();
    const pauseBox = await pause.boundingBox();
    await pause.click();
    await expect.poll(() => heard(owner)).toBe(false);
    await expect.poll(() => heard(page)).toBe(true);
    const resume = remote.getByRole('button', { name: 'Play', exact: true });
    await expect(resume).toBeVisible();
    await expect.poll(() => resume.boundingBox()).toEqual(pauseBox);
    expect(await currentPlayer()).toMatchObject({ title: 'Living room song', playing: false, volume: null });
    const skip = remote.getByRole('button', { name: 'Next track', exact: true });
    await expect(skip).toBeDisabled();
    const previous = remote.getByRole('button', { name: 'Previous track', exact: true });
    await expect(previous).toBeDisabled();
    await expect(remote.getByRole('slider', { name: 'Volume' })).toHaveCount(0);
    await remote.getByRole('slider', { name: 'Seek playback position' }).fill('20000');
    await waitForReport((report) => expect(report.position_ms).toBeCloseTo(20_000, -2));
    await resume.click();
    await expect.poll(() => heard(owner)).toBe(true);
    await expect(pause).toBeVisible();
    // Previous restarts the current song once it has played for three seconds.
    await waitForReport((report) => expect(report.position_ms).toBeGreaterThan(19_000));
    await previous.click();
    await waitForReport((report) => expect(report.position_ms).toBeLessThan(10_000));
    await expect(player(owner)).toContainText('Living room song');
    const beforeSkip = await currentPlayer();

    // The local player becomes ineligible while the next file loads. The remote must
    // survive an empty refresh without showing the previous song as still playable.
    const thirdSong = (url: URL) => url.pathname.includes('/rest/stream') && url.searchParams.get('id') === 's3';
    let release!: () => void;
    const loading = new Promise<void>((resolve) => { release = resolve; });
    await owner.route(thirdSong, async (route) => {
      await loading;
      return route.fallback();
    });
    try {
      await Promise.all([
        owner.waitForRequest((req) => thirdSong(new URL(req.url())), { timeout: 10_000 }),
        skip.click(),
      ]);
      await Promise.all([owner.waitForTimeout(1_800), expect(remote).toHaveCount(0)]);
      await expect(devices(page)).not.toContainText('Living room song');
    } finally {
      release();
    }
    await expect(player(owner)).toContainText('Song 3');
    await expect.poll(() => heard(owner)).toBe(true);
    await expect(remote).toContainText('Song 3');

    const control = (session: string) => context.request.post('/api/connect/control', {
      data: { account: bob.account, grant_id: target.grant_id, session, action: { type: 'next' } },
    });
    expect((await control(beforeSkip.session)).status(), 'skip for the previous song').toBe(409);
    const next = await currentPlayer();
    await remove.click();
    await expect(remove).toHaveCount(0);
    expect((await control(next.session)).status(), 'skip after revocation').toBe(409);
    await expect(remote).toHaveCount(0);
    await expect(devices(page)).toContainText('Shared player unavailable');
    await expect(shared).toHaveCount(0);
    expect(await sharedWith(context.request, bob.account)).toEqual([]);

    await expect(player(owner)).toContainText('Song 3');
    await expect(player(page)).toContainText('My song');
    await expect.poll(() => heard(page)).toBe(true);
    expect(commands).toEqual(['volume', 'pause', 'seek', 'play', 'previous', 'next']);
    expect(sent).toContain('update_state');
    expect(sent.filter((type) => ['claim_active', 'transfer_to', 'send_command'].includes(type))).toEqual([]);
    expect(incoming).toEqual([]);
    expect(await page.evaluate(() => [localStorage, sessionStorage].some((storage) =>
      Object.values(storage).some((value) => value.includes('Living room song')),
    ))).toBe(false);
    expect(alice.library.calls).toEqual([]);
    expect(bob.library.calls).toEqual([]);
  } finally {
    await owner.close();
  }
});
