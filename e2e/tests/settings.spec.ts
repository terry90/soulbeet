import { randomUUID } from 'node:crypto';
import { expect, test, type Locator, type Page, type Request } from '@playwright/test';
import {
  admin,
  loginViaApi,
  openLibraryTab,
  openSettings,
  registerUser,
  shellPositions,
  uniqueUser,
  untilDeletionCanBeTurnedOn,
  updateSettings,
  type TestUser,
} from '../helpers/app.js';
import { musicDirForApp } from '../helpers/env.js';

const historyLabel = 'Include Discovery previews in listening history';

async function settings(page: Page) {
  const response = await page.request.get('/api/settings');
  expect(response.ok()).toBeTruthy();
  return response.json();
}

function isSettingsWrite(request: Request): boolean {
  return request.method() === 'POST' && new URL(request.url()).pathname === '/api/settings';
}

async function save(control: Locator) {
  const [response] = await Promise.all([
    control.page().waitForResponse((response) => isSettingsWrite(response.request())),
    control.click(),
  ]);
  expect(response.ok(), `save settings: ${response.status()}`).toBeTruthy();
  return response.json();
}

let user: TestUser;
let writes: Request[];

test.beforeEach(async ({ context, page }) => {
  user = uniqueUser('settings');
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  writes = [];
  page.on('request', (request) => {
    if (isSettingsWrite(request)) writes.push(request);
  });
  await page.goto('/');
  await openSettings(page);
});

test('views and updates the personal music library folder', async ({ page }) => {
  await openLibraryTab(page);

  // Registration auto-provisions the user's single personal library folder.
  await expect(page.getByText(`${musicDirForApp}/${user.username}`, { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Edit', exact: true }).click();

  const updatedPath = `${musicDirForApp}/settings-vault-${randomUUID().slice(0, 8)}`;
  await page.getByPlaceholder('My Music').fill('Vault');
  await page.getByPlaceholder('/music/alice').fill(updatedPath);
  await page.getByRole('button', { name: 'Save Changes' }).click();

  await expect(page.getByText('Music library folder saved.')).toBeVisible();
  await expect(page.getByText('Vault', { exact: true })).toBeVisible();
  await expect(page.getByText(updatedPath, { exact: true })).toBeVisible();

  // Persisted across reload.
  await page.reload();
  await openLibraryTab(page);
  await expect(page.getByText('Vault', { exact: true })).toBeVisible();
  await expect(page.getByText(updatedPath, { exact: true })).toBeVisible();
});

test('creates another user account', async ({ context, page }) => {
  // Only an admin may create users.
  await context.clearCookies();
  await loginViaApi(context, admin);
  await page.reload();
  await expect(page.getByRole('tablist').getByRole('tab')).toHaveText([
    'General', 'My Library', 'Discovery', 'Account', 'Advanced', 'Users & Libraries', 'Connections', 'System',
  ]);
  await page.getByRole('tab', { name: 'Users & Libraries', exact: true }).click();

  const name = `made-in-ui-${Date.now()}`;
  await page.getByRole('button', { name: 'Add user', exact: true }).click();
  await page.getByLabel('New Username', { exact: true }).fill(name);
  await page.getByLabel('New Password', { exact: true }).fill('a-decent-password');
  await page.getByRole('button', { name: 'Create user' }).click();

  await expect(page.getByText(`User '${name}' created successfully`)).toBeVisible();
  await expect(page.getByText(name, { exact: true })).toBeVisible();
});

test('a non-admin sees only their own account', async ({ page }) => {
  await page.getByRole('tab', { name: 'Account', exact: true }).click();

  await expect(page.getByRole('heading', { name: 'Sign-in', exact: true })).toBeVisible();
  await expect(page.getByRole('tab', { name: 'Users & Libraries', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Add user' })).toHaveCount(0);
});

test('a new password takes the current one', async ({ context, page }) => {
  await page.getByRole('tab', { name: 'Account', exact: true }).click();

  // A session left open is not enough to give the account a new password.
  await page.getByRole('button', { name: 'Change password', exact: true }).click();
  const change = page.getByRole('button', { name: 'Save password', exact: true });
  await page.getByLabel('Current password', { exact: true }).fill('not-the-password');
  await page.getByLabel('New password', { exact: true }).fill('a-new-password');
  await page.getByLabel('Confirm new password', { exact: true }).fill('a-new-password');
  await change.click();
  await expect(page.getByText('Wrong password.')).toBeVisible();

  await page.getByLabel('Current password', { exact: true }).fill(user.password);
  await change.click();
  await expect(page.getByText('Password updated')).toBeVisible();
  // This browser stays signed in, and the new password opens the account.
  expect((await page.request.get('/api/auth/me')).status()).toBe(200);
  await context.clearCookies();
  await loginViaApi(context, { ...user, password: 'a-new-password' });
});

test('listeners can reach personal settings and service status without opening administration', async ({ page }) => {
  const adminRequests: string[] = [];
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname;
    if (['/api/users', '/api/config'].includes(path)) adminRequests.push(path);
  });

  const tabs = page.getByRole('tablist').getByRole('tab');
  await expect(tabs).toHaveText(['General', 'My Library', 'Discovery', 'Account', 'Advanced']);
  const general = page.getByRole('tab', { name: 'General' });
  const advanced = page.getByRole('tab', { name: 'Advanced' });
  await general.press('ArrowUp');
  await expect(advanced).toBeFocused();
  await expect(advanced).toHaveAttribute('aria-selected', 'true');
  await advanced.press('Home');
  await expect(general).toBeFocused();
  await expect(page.locator('[role="tab"][tabindex="0"]')).toHaveCount(1);

  for (const tab of ['users', 'connections', 'unknown']) {
    await page.goto(`/settings?tab=${tab}`);
    await expect(general).toHaveAttribute('aria-selected', 'true');
  }
  await page.goto('/settings?tab=system');
  await expect(page.getByRole('tab', { name: 'Account' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByRole('region', { name: 'Service status' })).toBeFocused();
  await expect(page.getByRole('button', { name: 'Re-check' })).toBeVisible();
  expect(adminRequests).toEqual([]);
  expect(writes).toHaveLength(0);
});

test('healthy service status has even margins before and after showing details', async ({ page }) => {
  const report = {
    overall: 'ready',
    checked_at: '2026-01-01T00:00:00Z',
    checks: [{ id: 'downloads', title: 'Music Downloads', severity: 'ready', summary: 'Online' }],
  };
  await page.route('**/api/system/readiness', (route) => route.fulfill({ json: report }));
  await page.getByRole('tab', { name: 'Account' }).click();
  const status = page.getByRole('region', { name: 'Service status' });
  const show = status.getByRole('button', { name: 'Show details' });
  const recheck = status.getByRole('button', { name: 'Re-check' });
  const checkSpacing = async () => {
    await expect(show).toBeVisible();
    const margins = await recheck.evaluate((button) => {
      const card = button.closest('section')!;
      const frame = card.getBoundingClientRect();
      const title = card.querySelector('h2')!.getBoundingClientRect();
      const label = button.querySelector('span')!.getBoundingClientRect();
      return {
        top: title.top - frame.top, bottom: frame.bottom - title.bottom,
        left: title.left - frame.left, right: frame.right - label.right,
      };
    });
    expect(margins.bottom).toBeCloseTo(margins.top, 0);
    expect(margins.right).toBeCloseTo(margins.left, 0);
  };
  await checkSpacing();
  const width = await show.evaluate((button) => button.getBoundingClientRect().width);
  await show.click();
  await expect(status.getByText('Music Downloads')).toBeVisible();
  const hide = status.getByRole('button', { name: 'Hide details' });
  expect(await hide.evaluate((button) => button.getBoundingClientRect().width)).toBe(width);
  await hide.click();
  await checkSpacing();
});

test('switching settings sections keeps the navigation in place and starts at the top', async ({ page }) => {
  const main = page.getByRole('main');
  const tabs = page.getByRole('tablist');
  const top = () => tabs.evaluate((el) => el.getBoundingClientRect().top);
  const initial = await top();
  await openLibraryTab(page);
  await expect(page.getByRole('switch', { name: 'Accept shared music' })).toBeVisible();
  await main.evaluate((el) => el.scrollTo(0, 350));
  expect(await main.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
  for (const name of ['Discovery', 'Advanced', 'Account', 'General']) {
    await tabs.getByRole('tab', { name, exact: true }).click();
    await expect(page.getByRole('tabpanel')).toHaveAccessibleName(name);
    await expect.poll(() => main.evaluate((el) => el.scrollTop)).toBe(0);
    await expect.poll(top).toBe(initial);
  }
});

test('opening personal settings requires no saves and says once what counts for what', async ({ page }) => {
  const panel = page.getByRole('tabpanel');
  await expect(panel.getByRole('switch', { name: 'Keep volume consistent' })).toBeVisible();
  for (const name of ['General', 'My Library', 'Discovery', 'Account', 'Advanced']) {
    await page.getByRole('tab', { name, exact: true }).click();
    await expect(panel).toHaveAccessibleName(name);
    const scopes = panel.getByText(/^(Your account|This browser|This device)$/);
    if (name === 'My Library') {
      await expect(scopes).toHaveText(['Your account']);
      await expect(panel.getByRole('region', { name: 'Lyrics' }).getByText('Your account', { exact: true })).toBeVisible();
    } else {
      await expect(scopes).toHaveText(name === 'General' ? ['This browser', 'Your account'] : []);
    }
  }
  await expect(panel.locator('#settings-focus-history')).toBeVisible();
  await expect(panel.locator('#settings-focus-mixes')).toHaveCount(0);
  expect(writes).toHaveLength(0);
});

test('the language menu reaches Russian in short windows and remembers the selection', async ({ page }) => {
  const language = page.getByRole('combobox', { name: 'Display language' });
  const menu = page.getByRole('listbox', { name: 'Display language' });
  const russian = menu.getByRole('option', { name: 'Русский' });
  for (const [width, height] of [[1280, 500], [390, 620]] as const) {
    await page.setViewportSize({ width, height });
    const positions = await shellPositions(page);
    await language.click();
    // The page can scroll under the pointer, and an entry that comes under it takes the highlight.
    await page.mouse.move(0, 0);
    // Test the pointer target before clicking. Playwright can scroll a clipped
    // ancestor and reach a choice a listener can't actually see.
    await expect(menu).toBeVisible();
    await page.keyboard.press('End');
    const reachable = () => russian.evaluate((el) => {
      const { x, y, width, height } = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(x + width / 2, y + height / 2));
    });
    await expect.poll(reachable, { message: `Russian option at ${width}×${height}` }).toBe(true);
    expect(await shellPositions(page)).toEqual(positions);
    if (width === 1280) {
      await page.keyboard.press('Escape');
      await expect(menu).toBeHidden();
    }
  }
  expect(await save(russian)).toMatchObject({ locale: 'ru' });
  await expect(page.locator('html')).toHaveAttribute('lang', 'ru');
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('lang', 'ru');
  await expect(page.getByRole('combobox', { name: 'Язык интерфейса' })).toContainText('Русский');
});

test('Discovery shows neutral mix names and opens one inline editor without saving', async ({ page }) => {
  await page.getByRole('tab', { name: 'Discovery' }).click();
  const panel = page.getByRole('tabpanel', { name: 'Discovery' });
  for (const name of ['Discovery mixes', 'Seasonal mixes', 'Skip live recordings']) {
    await expect(panel.getByRole('switch', { name, exact: true })).toBeChecked();
  }
  const heading = page.getByRole('heading', { name: 'Settings', exact: true });
  const primary = await heading.evaluate((el) => getComputedStyle(el).color);
  await expect(panel.getByText(historyLabel, { exact: true })).toHaveCSS('color', primary);
  for (const name of ['Comfort Zone', 'Fresh Picks', 'Deep Cuts']) {
    const row = panel.getByRole('button', { name, exact: true });
    await expect(row).toHaveAttribute('aria-expanded', 'false');
    await expect(row.getByText(name, { exact: true })).toHaveCSS('color', primary);
    await expect(row).toHaveAccessibleDescription(/10 songs.*7 days/);
  }
  await expect(panel.getByRole('spinbutton')).toHaveCount(0);
  await expect(panel.locator('#discovery-playlist-name')).toHaveCount(0);
  const initial = await settings(page);
  expect(initial.discovery_profiles.split(',').sort()).toEqual(['Adventurous', 'Balanced', 'Conservative']);
  expect(JSON.parse(initial.discovery_track_count)).toEqual({ Conservative: 10, Balanced: 10, Adventurous: 10 });
  expect(JSON.parse(initial.discovery_lifetime_days)).toEqual({ Conservative: 7, Balanced: 7, Adventurous: 7 });
  const mix = panel.getByRole('button', { name: 'Fresh Picks', exact: true });
  const positions = await shellPositions(page);
  await mix.click();
  await expect(mix).toHaveAttribute('aria-expanded', 'true');
  await expect(page).toHaveURL(/\/settings\?tab=discovery&focus=mix-Balanced$/);
  await expect(panel.locator('#discovery-tracks')).toHaveValue('10');
  await expect(panel.locator('#discovery-days')).toHaveValue('7');
  await expect(panel.locator('#discovery-playlist-name')).toHaveValue('Fresh Picks');
  expect(await shellPositions(page)).toEqual(positions);
  await mix.click();
  await expect(panel.getByRole('spinbutton')).toHaveCount(0);
  expect(await shellPositions(page)).toEqual(positions);
  expect(writes).toHaveLength(0);
});

test('old mix bookmarks still open the right editor in Discovery', async ({ page }) => {
  await page.goto('/settings?tab=advanced&focus=mixes');
  await expect(page.locator('#settings-focus-mixes')).toBeFocused();
  await page.goto('/settings?tab=advanced&focus=mix-Balanced');
  const panel = page.getByRole('tabpanel', { name: 'Discovery' });
  await expect(panel.locator('#settings-focus-mix-Balanced')).toBeFocused();
  await expect(panel.locator('#discovery-playlist-name')).toHaveValue('Fresh Picks');
  expect(writes).toHaveLength(0);
});

test('editing one mix keeps other drafts and the saved values of disabled mixes', async ({ page, context }) => {
  const names = { Conservative: 'Morning', Balanced: 'Late night', Adventurous: 'Friday' };
  const counts = { Conservative: 3, Balanced: 21, Adventurous: 8 };
  const days = { Conservative: 9, Balanced: 12, Adventurous: 20 };
  await updateSettings(context, {
    discovery_profiles: 'Conservative,Balanced',
    discovery_playlist_name: JSON.stringify(names),
    discovery_track_count: JSON.stringify(counts),
    discovery_lifetime_days: JSON.stringify(days),
    endless_batch_size: 11,
  });
  await page.goto('/settings?tab=discovery&focus=mix-Balanced');
  const panel = page.getByRole('tabpanel', { name: 'Discovery' });
  const title = panel.locator('#discovery-playlist-name');
  const count = panel.locator('#discovery-tracks');
  const review = panel.locator('#discovery-days');
  const morning = panel.getByRole('button', { name: 'Morning', exact: true });
  const night = panel.getByRole('button', { name: 'Late night', exact: true });
  await expect(night).toHaveAttribute('aria-expanded', 'true');
  await expect(title).toHaveValue('Late night');
  await title.fill('Night train');
  await count.fill('14');
  await review.fill('17');
  await morning.click();
  await expect(night).toHaveAttribute('aria-expanded', 'false');
  await expect(title).toHaveValue('Morning');
  await review.fill('2');
  await expect(panel.getByText(/A shorter review period can delete/)).toBeVisible();
  await panel.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(morning).toHaveAttribute('aria-expanded', 'false');
  await morning.click();
  await expect(review).toHaveValue('9');
  await night.click();
  await expect(title).toHaveValue('Night train');
  await expect(count).toHaveValue('14');
  await expect(review).toHaveValue('17');
  expect(writes).toHaveLength(0);
  await save(panel.getByRole('button', { name: 'Save', exact: true }));
  await page.reload();
  await expect(title).toHaveValue('Night train');
  await expect(panel.getByRole('button', { name: 'Night train' })).toHaveAccessibleDescription(/14 songs.*17 days/);
  const stored = await settings(page);
  expect(JSON.parse(stored.discovery_playlist_name)).toEqual({ ...names, Balanced: 'Night train' });
  expect(JSON.parse(stored.discovery_track_count)).toEqual({ ...counts, Balanced: 14 });
  expect(JSON.parse(stored.discovery_lifetime_days)).toEqual({ ...days, Balanced: 17 });
  expect(stored.discovery_profiles).toBe('Conservative,Balanced');
  expect(stored.endless_batch_size).toBe(11);
  expect(writes).toHaveLength(1);
});

test('mix removal names the affected playlists and only saves after confirmation', async ({ page }) => {
  await page.getByRole('tab', { name: 'Discovery' }).click();
  const dialog = page.getByRole('dialog');
  for (const label of ['Discovery mixes', 'Seasonal mixes', 'Enable Fresh Picks playlist']) {
    const toggle = page.getByRole('switch', { name: label, exact: true });
    await toggle.click();
    await expect(dialog).toContainText(label === 'Seasonal mixes' ? label : 'Fresh Picks');
    await expect(dialog).toContainText(/removes.*playlist/);
    await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
    await expect(toggle).toBeChecked();
  }
  expect(writes).toHaveLength(0);
  await page.getByRole('switch', { name: 'Enable Fresh Picks playlist' }).click();
  const turnOff = dialog.getByRole('button', { name: 'Turn off', exact: true });
  await expect(turnOff).toBeVisible();
  // A press right after the question opened is no answer to it.
  await page.waitForTimeout(600);
  const result = await save(turnOff);
  expect(result.discovery_profiles.split(',').sort()).toEqual(['Adventurous', 'Conservative']);
  expect(result.discovery_enabled).toBe(true);
  expect(writes).toHaveLength(1);
});

test('one-star deletion stays visible and independent in all four ratings states', async ({ page }) => {
  await openLibraryTab(page);
  const ratings = page.getByRole('switch', { name: 'Use ratings from other apps' });
  const deletion = page.getByRole('switch', { name: 'Delete library songs I rate one star' });
  await expect(page.getByRole('switch', { name: 'Accept shared music' })).toBeChecked();
  await expect(deletion).toHaveAccessibleDescription(/can permanently delete files/);
  await expect(deletion).not.toBeChecked();
  await expect(ratings).not.toBeChecked();
  for (const [control, sync, remove] of [
    [deletion, false, true],
    [ratings, true, true],
    [deletion, true, false],
    [deletion, true, true],
    [ratings, false, true],
  ] as const) {
    if (control === deletion) await untilDeletionCanBeTurnedOn(deletion);
    expect(await save(control)).toMatchObject({
      external_rating_sync_enabled: sync,
      auto_delete_enabled: remove,
      discovery_promote_threshold: 3,
    });
    await expect(deletion).toBeVisible();
    await expect(deletion).toBeChecked({ checked: remove });
    await expect(ratings).toBeChecked({ checked: sync });
  }
  await page.reload();
  await expect(deletion).toBeChecked();
  await expect(ratings).not.toBeChecked();
  await save(deletion);
  await page.getByRole('button', { name: 'Edit rating rule' }).click();
  await expect(page.locator('#settings-focus-ratings')).toBeFocused();
  await expect(page.getByRole('radio', { name: '3★+' })).toBeChecked();
});

test('new accounts can restrict automatic replacements without changing other choices', async ({ page }) => {
  await openLibraryTab(page);
  const quality = page.getByRole('radiogroup', { name: 'Improve audio quality automatically' });
  await expect(quality.getByRole('radio', { name: 'All eligible songs' })).toBeChecked();
  await expect(page.getByText(/replaces the old files/)).toBeVisible();
  for (const [label, mode] of [['Favorites and kept songs', 'kept_only'], ['Off', 'off']] as const) {
    const choice = quality.getByRole('radio', { name: label, exact: true });
    expect(await save(choice)).toMatchObject({
      archival_upgrade_mode: mode,
      lossy_fallback: 'ask',
      auto_delete_enabled: false,
      external_rating_sync_enabled: false,
    });
    await page.reload();
    await expect(choice).toBeChecked();
  }
});

test('volume belongs to this browser while variety changes on the account', async ({ browser, page }) => {
  const playback = page.locator('#settings-focus-playback');
  const volume = playback.getByRole('switch', { name: 'Keep volume consistent' });
  await expect(volume).toBeChecked();
  const variety = playback.getByRole('radiogroup', { name: 'Music variety' });
  await expect(variety.getByRole('radio', { name: 'Balanced' })).toBeChecked();
  await playback.getByRole('button', { name: 'Volume', exact: true }).click();
  await expect(page.locator('#settings-focus-volume')).toBeFocused();
  const album = page.getByRole('radio', { name: 'By album' });
  await album.click();
  const level = page.getByRole('slider', { name: 'Volume adjustment in decibels' });
  await level.press('ArrowLeft');
  await expect(level).toHaveValue('-0.5');
  await page.getByRole('tab', { name: 'General' }).click();
  await volume.click();
  await page.reload();
  await expect(volume).not.toBeChecked();
  await volume.click();
  await playback.getByRole('button', { name: 'Volume', exact: true }).click();
  await expect(album).toBeChecked();
  await expect(level).toHaveValue('-0.5');
  expect(writes).toHaveLength(0);

  await page.getByRole('tab', { name: 'General' }).click();
  await save(variety.getByRole('radio', { name: 'Adventurous' }));
  const other = await browser.newContext();
  try {
    await loginViaApi(other, user);
    const second = await other.newPage();
    await second.goto('/settings');
    await expect(second.getByRole('tabpanel').getByRole('radio', { name: 'Adventurous' })).toBeChecked();
    await second.goto('/settings?tab=advanced&focus=volume');
    await expect(second.getByRole('radio', { name: 'By song' })).toBeChecked();
    await expect(second.getByRole('slider', { name: 'Volume adjustment in decibels' })).toHaveValue('0');
  } finally {
    await other.close();
  }
  expect(writes).toHaveLength(1);
});

test('turning continuing off and a save that fails move nothing in Playback', async ({ page }) => {
  const playback = page.locator('#settings-focus-playback');
  const keep = playback.getByRole('switch', { name: 'Keep playing when the queue ends' });
  const variety = playback.getByRole('radiogroup', { name: 'Music variety' });
  await expect(variety.getByRole('radio', { name: 'Balanced' })).toBeChecked();
  const places = async () => {
    const { x, y, width, height } = (await playback.boundingBox())!;
    const inside = [keep, variety, playback.getByRole('button', { name: 'Queue and radio' })];
    const boxes = await Promise.all(inside.map(async (part) => (await part.boundingBox())!));
    return [{ width, height }, ...boxes.map((box) => ({ ...box, x: box.x - x, y: Math.round(box.y - y) }))];
  };
  for (const width of [320, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    const before = await places();
    await save(keep);
    await expect(keep).not.toBeChecked();
    expect(await places()).toEqual(before);
    // The choice is kept and a press on another one does nothing.
    const sent = writes.length;
    await variety.getByRole('radio', { name: 'Adventurous' }).click({ force: true });
    await expect(variety.getByRole('radio', { name: 'Balanced' })).toBeChecked();
    expect(writes).toHaveLength(sent);
    await save(keep);
    await expect(keep).toBeChecked();

    await page.route('**/api/settings', (route) => route.request().method() === 'POST' ? route.fulfill({ status: 503 }) : route.fallback());
    await variety.getByRole('radio', { name: 'Adventurous' }).click();
    await expect(playback.getByRole('alert')).toContainText('Couldn’t save.');
    expect(await places()).toEqual(before);
    await keep.click();
    await expect(playback.getByRole('alert')).toHaveCount(2);
    expect(await places()).toEqual(before);
    await page.unroute('**/api/settings');
    await save(playback.getByRole('button', { name: 'Retry' }).first());
    await expect(playback.getByRole('alert')).toHaveCount(1);
    await save(keep);
    // The variety says so until it is saved itself.
    await save(playback.getByRole('button', { name: 'Retry' }));
    await expect(playback.getByRole('alert')).toHaveCount(0);
    await expect(variety.getByRole('radio', { name: 'Adventurous' })).toBeChecked();
    await save(variety.getByRole('radio', { name: 'Balanced' }));
    await expect(variety.getByRole('radio', { name: 'Balanced' })).toBeChecked();
  }
});

test('queue reset changes only timing after confirmation and preserves both preview choices', async ({ page, context }) => {
  const initial = await settings(page);
  await updateSettings(context, {
    expected_user_id: initial.user_id,
    expected_scrobble_discovery_generation: initial.scrobble_discovery_generation,
    scrobble_discovery_previews: true,
    endless_batch_size: 11,
    endless_feel: 'tight',
    endless_trigger_remaining: 4,
    endless_include_discovery: true,
  });
  await page.goto('/settings?tab=advanced');
  await expect(page.locator('#settings-focus-ratings')).toBeVisible();
  const changed = page.getByRole('switch', { name: 'Show changed settings' });
  await changed.click();
  await expect(changed).toBeChecked();
  await expect(page.locator('#settings-focus-ratings')).toBeHidden();
  await expect(page.locator('#settings-focus-history')).toBeVisible();
  await page.locator('#settings-focus-queue').click();
  const reset = page.getByRole('button', { name: 'Restore defaults', exact: true });
  await reset.click();
  await expect(page.locator('#settings-editor-queue').getByRole('listitem')).toHaveCount(2);
  await page.getByRole('button', { name: 'Cancel', exact: true }).click();
  expect(writes).toHaveLength(0);
  await reset.click();
  expect(await save(reset)).toMatchObject({
    endless_batch_size: 5,
    endless_trigger_remaining: 2,
    endless_include_discovery: true,
    endless_feel: 'tight',
    scrobble_discovery_previews: true,
  });
  expect(writes).toHaveLength(1);
  const update = writes[0]!.postDataJSON().update;
  expect(update).not.toHaveProperty('scrobble_discovery_previews');
  expect(update).not.toHaveProperty('endless_include_discovery');
});

test('the palette opens preview history without giving consent and a failed revoke can be retried', async ({ page }) => {
  const before = await settings(page);
  await expect(page.getByRole('tabpanel').getByRole('switch', { name: 'Keep playing when the queue ends' })).toBeVisible();
  await page.keyboard.press('Control+k');
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('textbox').fill('scrobble');
  await dialog.getByRole('option', { name: /Listening history/ }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator('#settings-focus-history')).toBeFocused();
  const consent = page.getByRole('switch', { name: historyLabel });
  await expect(consent).not.toBeChecked();
  await expect(consent).toHaveAccessibleDescription(/drop the song later.*linked services.*won’t remove previous plays/);
  expect(writes).toHaveLength(0);
  await save(consent);
  expect(writes).toHaveLength(1);
  expect(writes[0]!.postDataJSON().update).toEqual({
    expected_user_id: before.user_id,
    expected_scrobble_discovery_generation: before.scrobble_discovery_generation,
    scrobble_discovery_previews: true,
  });
  await page.reload();
  await expect(consent).toBeChecked();

  await page.route('**/api/settings', async (route) => {
    if (isSettingsWrite(route.request())) await route.fulfill({ status: 503 });
    else await route.continue();
  });
  await consent.click();
  await expect(page.getByText(/Other devices may still be counting previews/)).toBeVisible();
  expect((await settings(page)).scrobble_discovery_previews).toBe(true);
  await page.unroute('**/api/settings');
  await save(page.locator('#settings-editor-history').getByRole('button'));
  await expect(consent).not.toBeChecked();
  await page.reload();
  await expect(consent).not.toBeChecked();
  expect(writes).toHaveLength(3);
});

test('an older server cannot offer an unsupported preview history switch', async ({ page }) => {
  await page.route('**/api/settings', async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    delete json.supports_settings_preconditions;
    delete json.scrobble_discovery_previews;
    delete json.scrobble_discovery_generation;
    await route.fulfill({ response, json });
  });
  await page.goto('/settings?tab=advanced&focus=history');
  await expect(page.getByText('Update your server to change this setting.')).toBeVisible();
  await expect(page.getByRole('switch', { name: historyLabel })).toHaveCount(0);
  await page.getByRole('tab', { name: 'Discovery' }).click();
  await expect(page.getByRole('switch', { name: 'Discovery mixes' })).toBeDisabled();
  await expect(page.getByRole('button', { name: historyLabel })).toHaveCount(0);
  await openLibraryTab(page);
  // It is neither on nor off, so it is no switch yet.
  await expect(page.getByRole('button', { name: 'Delete library songs I rate one star' })).toBeDisabled();
  expect(writes).toHaveLength(0);
});

test('a failed settings read leaves the existing deletion policy untouched until retry', async ({ context, page }) => {
  await updateSettings(context, { auto_delete_enabled: true });
  await page.route('**/api/settings', (route) => route.fulfill({ status: 503 }));
  await page.goto('/settings?tab=library');
  const panel = page.getByRole('tabpanel');
  const deletion = panel.getByRole('switch', { name: 'Delete library songs I rate one star' });
  await expect(panel.getByRole('alert')).toContainText('Couldn’t load your settings');
  await expect(deletion).toHaveCount(0);
  await page.unroute('**/api/settings');
  await panel.getByRole('alert').getByRole('button').click();
  await expect(deletion).toBeChecked();
  expect(writes).toHaveLength(0);
});

test('shared music alerts ask only when the listener turns them on, and say how to undo a denial', async ({ page }) => {
  await page.addInitScript(() => {
    let permission = sessionStorage.getItem('permission') ?? 'default';
    Object.defineProperty(Notification, 'permission', { get: () => permission });
    Object.defineProperty(Notification, 'requestPermission', {
      value: () => {
        const root = document.documentElement;
        root.dataset.asked = `${root.dataset.asked ?? ''}${navigator.userActivation.isActive ? 'pressed ' : 'by itself '}`;
        return new Promise((answer) => {
          (window as never as { answer: (value: string) => void }).answer = (value) => {
            permission = value;
            sessionStorage.setItem('permission', value);
            answer(value);
          };
        });
      },
    });
  });
  await page.reload();
  const alerts = page.getByRole('switch', { name: 'Browser notifications for shared music' });
  const status = page.locator('#shared-alert-status');
  const again = page.getByRole('button', { name: 'Check again' });
  await expect(alerts).toBeEnabled();
  await expect(alerts).not.toBeChecked();
  await expect(again).toHaveCount(0);
  const card = await alerts.locator('xpath=ancestor::section[1]').boundingBox();
  await expect(page.locator('html')).not.toHaveAttribute('data-asked');

  await alerts.focus();
  await page.keyboard.press('Space');
  await expect(status).toHaveText('Waiting for your answer in the browser…');
  await page.keyboard.press('Space');
  await expect(page.locator('html')).toHaveAttribute('data-asked', 'pressed ');

  await page.evaluate(() => (window as never as { answer: (value: string) => void }).answer('denied'));
  await expect(status).toHaveText('Allow notifications for this site in your browser settings.');
  await expect(alerts).toHaveCount(0);
  await expect(again).toBeFocused();
  expect(await again.locator('xpath=ancestor::section[1]').boundingBox()).toEqual(card);

  await again.click();
  await expect(status).toHaveText('Allow notifications for this site in your browser settings.');
  await expect(page.locator('html')).toHaveAttribute('data-asked', 'pressed ');

  await page.evaluate(() => (window as never as { answer: (value: string) => void }).answer('granted'));
  await again.click();
  await expect(alerts).toBeFocused();
  await expect(alerts).not.toBeChecked();
  await expect(status).toHaveText('Notify me in this browser when someone shares music.');
  await expect(page.locator('html')).toHaveAttribute('data-asked', 'pressed ');
  expect(writes).toHaveLength(0);
});

test('a stale settings tab cannot turn history on for a different listener', async ({ context, page }) => {
  await page.goto('/settings?tab=advanced&focus=history');
  const consent = page.getByRole('switch', { name: historyLabel });
  await expect(consent).toBeEnabled();

  // Another tab signs in under a different name while this editor is still open.
  const second = uniqueUser('second');
  await context.clearCookies();
  await registerUser(context.request, second);
  await loginViaApi(context, second);
  const [response] = await Promise.all([
    page.waitForResponse((reply) => isSettingsWrite(reply.request())),
    consent.click(),
  ]);
  expect(response.status()).toBe(403);
  await expect(page).toHaveURL(/\/$/);
  await page.goto('/settings?tab=advanced&focus=history');
  await expect(consent).toBeVisible();
  await expect(consent).not.toBeChecked();
  expect((await settings(page)).scrobble_discovery_generation).toBe(0);
});
