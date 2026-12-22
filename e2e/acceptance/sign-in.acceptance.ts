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

test('a wrong password stays wrong while Navidrome never answers', async ({ page }) => {
  await page.goto('/login');
  await setNavidromeSilent(true);
  await page.getByPlaceholder('Enter username').fill('admin');
  await page.getByPlaceholder('Enter password').fill('definitely-wrong');
  await page.getByPlaceholder('Enter password').press('Enter');
  await expect(page.getByRole('alert')).toHaveText('Invalid username or password', { timeout: 15_000 });
});
