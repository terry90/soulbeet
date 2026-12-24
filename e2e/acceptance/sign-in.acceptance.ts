// Signing in while Navidrome hangs: it takes the connection and never answers.

import { expect, test } from '@playwright/test';
import { setNavidromeSilent } from '../helpers/control.js';
import { mcpAdminPassword } from '../helpers/env.js';

test.afterEach(() => setNavidromeSilent(false));

test('a Navidrome that never answers keeps nobody out', async ({ page }) => {
  await page.goto('/login');
  await setNavidromeSilent(true);
  await page.getByPlaceholder('Enter username').fill('admin');
  await page.getByPlaceholder('Enter password').fill(mcpAdminPassword);
  await page.getByPlaceholder('Enter password').press('Enter');
  // Well before the page gives up after 20 s.
  await expect(page).toHaveURL(/\/$/, { timeout: 15_000 });
  await expect(page.getByRole('button', { name: 'Open Command Palette' })).toBeVisible();
});

test('a password that Navidrome never judged is not called wrong', async ({ page }) => {
  const alert = page.getByRole('alert');
  const username = page.getByPlaceholder('Enter username');
  const password = page.getByPlaceholder('Enter password');
  await page.goto('/login');
  await setNavidromeSilent(true);
  // The same for an account and for a name nobody has here.
  for (const name of ['nobody-here', 'admin']) {
    await username.fill(name);
    await password.fill('changed-in-navidrome');
    await password.press('Enter');
    await expect(page.getByRole('button', { name: 'Signing in...', exact: true })).toBeVisible();
    await expect(alert).toHaveText('Soulbeet couldn’t sign you in right now. Try again in a moment.', { timeout: 15_000 });
    await expect(password).toHaveValue('changed-in-navidrome');
  }

  await setNavidromeSilent(false);
  await page.getByRole('button', { name: 'Try again', exact: true }).click();
  await expect(alert).toHaveText('Invalid username or password');
  await expect(password).toHaveValue('');
  await password.fill(mcpAdminPassword);
  await password.press('Enter');
  await expect(page).toHaveURL(/\/$/);
});
