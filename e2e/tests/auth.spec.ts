import { expect, test } from '@playwright/test';
import { loginViaApi, loginViaUi, registerUser, uniqueUser } from '../helpers/app.js';

test('unauthenticated visitors are redirected to login', async ({ page }) => {
  await page.goto('/');
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeVisible();

  await page.goto('/settings?tab=advanced&focus=history');
  await expect(page).toHaveURL(/\/login$/);
});

test('rejects wrong credentials with a visible error', async ({ page }) => {
  await page.goto('/login');
  await page.getByPlaceholder('Enter username').fill('admin');
  await page.getByPlaceholder('Enter password').fill('definitely-wrong');
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();

  await expect(page.getByText('Invalid username or password')).toBeVisible();
  await expect(page).toHaveURL(/\/login$/);
});

test('logs a registered user in and out through the UI', async ({ page }) => {
  const user = uniqueUser('auth');
  await registerUser(page.context().request, user);

  await loginViaUi(page, user);
  await expect(page.getByRole('button', { name: 'Open Command Palette' })).toBeVisible();

  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);

  // Session is actually gone, not just the page swapped.
  await page.goto('/dashboard');
  await expect(page).toHaveURL(/\/login$/);
});

test('a page opened by its address stays open for a signed-in user', async ({ page }) => {
  const user = uniqueUser('auth');
  await registerUser(page.context().request, user);
  await loginViaApi(page.context(), user);

  await page.goto('/settings');
  await expect(page.getByRole('heading', { name: 'Settings', exact: true })).toBeVisible();
  await expect(page).toHaveURL(/\/settings$/);
  await expect(page.getByRole('tab', { name: 'General', exact: true })).toHaveAttribute('aria-selected', 'true');
  await page.goto('/settings?tab=advanced&focus=history');
  await expect(page.locator('#settings-focus-history')).toBeFocused();
  await page.goBack();
  await expect(page.getByRole('tab', { name: 'General', exact: true })).toHaveAttribute('aria-selected', 'true');
  await page.goForward();
  await expect(page.locator('#settings-focus-history')).toHaveAttribute('aria-expanded', 'true');
});

test('submits the login form with the Enter key', async ({ page }) => {
  const user = uniqueUser('auth-enter');
  await registerUser(page.context().request, user);

  await page.goto('/login');
  await page.getByPlaceholder('Enter username').fill(user.username);
  await page.getByPlaceholder('Enter password').fill(user.password);
  await page.getByPlaceholder('Enter password').press('Enter');

  await expect(page).toHaveURL(/\/$/);
});
