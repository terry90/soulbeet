// The seeded admin's shipped password signs in only to choose a new one. This
// spec runs first on the freshly seeded instance, completes the forced
// password change to the suite's admin password, and verifies that another
// admin cannot reset the seeded admin back to the shipped default password.

import { expect, test } from '@playwright/test';
import { admin, loginViaApi, shippedAdmin, uniqueUser } from '../helpers/app.js';

const SEEDED_ADMIN_ID = '00000000-0000-0000-0000-000000000000';

test('the shipped admin password signs in only to choose a new one', async ({ browser, page }) => {
  // While the shipped password is in place the connection endpoints say
  // they are closed, not why.
  const closed = await page.request.get('/.well-known/oauth-protected-resource/mcp');
  expect(closed.status()).toBe(503);
  expect(await closed.json()).toEqual({
    error: 'mcp_unavailable',
    message: 'MCP access stays off until the security checks in Settings pass',
  });
  expect(closed.headers()['cache-control']).toBe('no-store');

  await page.goto('/login');
  await page.getByPlaceholder('Enter username').fill(shippedAdmin.username);
  await page.getByPlaceholder('Enter password').fill(shippedAdmin.password);
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();

  await expect(page.getByRole('heading', { name: 'Choose a new password' })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Settings' })).toHaveCount(0);
  // The server refuses the session everything else, not just the page.
  expect((await page.request.get('/api/users')).status()).toBe(403);
  // A code would sign another device in, so the refusal says what to do first.
  const code = await page.request.post('/api/auth/pairing/create');
  expect(code.status()).toBe(403);
  expect(JSON.stringify(await code.json())).toContain('"reason":"choose_password"');

  await page.getByPlaceholder('Current password', { exact: true }).fill(shippedAdmin.password);
  await page.getByPlaceholder('New password', { exact: true }).fill(admin.password);
  await page.getByPlaceholder('Repeat new password', { exact: true }).fill(admin.password);
  await page.getByRole('button', { name: 'Change Password' }).click();

  await expect(page).toHaveURL(/\/$/);
  await expect(page.getByRole('link', { name: 'Settings' })).toBeVisible();
  expect((await page.request.get('/api/users')).ok()).toBeTruthy();
  const settings = await page.request.get('/api/settings');
  expect(settings.ok()).toBeTruthy();
  expect(await settings.json()).toMatchObject({
    discovery_enabled: true,
    external_rating_sync_enabled: false,
    archival_upgrade_mode: 'all_lossy',
    scrobble_discovery_previews: false,
  });

  // Another admin must also be refused from resetting the seeded admin back
  // to the shipped default password.
  const second = uniqueUser('second-admin');
  const helper = await browser.newContext();
  try {
    await loginViaApi(helper, admin);
    const created = await helper.request.post('/api/users/create', { data: second });
    expect(created.ok(), `create ${second.username}: ${created.status()}`).toBeTruthy();
    const { id } = (await created.json()) as { id: string };
    const promoted = await helper.request.post('/api/users/role', {
      data: { user_id: id, role: 'admin' },
    });
    expect(promoted.ok(), `make ${second.username} admin: ${promoted.status()}`).toBeTruthy();
    await helper.clearCookies();
    await loginViaApi(helper, second);

    const refused = await helper.request.post('/api/users/password/set', {
      data: { user_id: SEEDED_ADMIN_ID, password: shippedAdmin.password },
    });
    expect(refused.status()).toBe(409);
  } finally {
    await helper.close();
  }
});
