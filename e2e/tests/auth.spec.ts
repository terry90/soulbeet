import type { Page, Route } from '@playwright/test';
import { expect, test } from '@playwright/test';
import { loginViaApi, loginViaUi, openSettings, registerUser, uniqueUser } from '../helpers/app.js';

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

const username = (page: Page) => page.getByPlaceholder('Enter username');
const password = (page: Page) => page.getByPlaceholder('Enter password');

/** Answers as the server does when it turns a request down, with words no listener may read. */
const turnedDown = (status: number) => (route: Route) =>
  route.fulfill({ status, json: { message: 'SQLITE_BUSY at /data/soulbeet.db', code: status } });

/** Where everything on the login page stands. */
const places = (page: Page) =>
  page
    .locator('h1, #login-username, #login-password, #login-submit, #login-other-ways, [role="combobox"]')
    .evaluateAll((all) =>
      all.map((el) => {
        const { x, y, width, height } = el.getBoundingClientRect();
        return [el.id || el.tagName, x, y, width, height];
      }),
    );

test('a failed sign-in says why, empties the password and moves nothing', async ({ page }) => {
  const user = uniqueUser('auth-again');
  await registerUser(page.context().request, user);
  await page.goto('/login');
  await expect(page.getByRole('button', { name: 'Sign in with Stub ID' })).toBeVisible();
  const atRest = await places(page);
  await username(page).fill(user.username);

  // The same words for a wrong password and for a name nobody has.
  for (const name of [user.username, uniqueUser('nobody').username]) {
    await username(page).fill(name);
    await password(page).fill('definitely-wrong');
    await password(page).press('Enter');
    await expect(page.getByRole('alert')).toHaveText('Invalid username or password');
    await expect(password(page)).toHaveValue('');
    await expect(password(page)).toBeFocused();
    await expect(username(page)).toHaveValue(name);
    expect(await places(page)).toEqual(atRest);
  }

  // A server problem is not a wrong password, and its words stay on the server.
  await page.route('**/api/auth/login', turnedDown(503), { times: 1 });
  await username(page).fill(user.username);
  await password(page).fill(user.password);
  await page.getByRole('button', { name: 'Try again', exact: true }).click();
  await expect(page.getByRole('alert')).toHaveText('Soulbeet couldn’t sign you in right now. Try again in a moment.');
  await expect(page.locator('body')).not.toContainText('SQLITE');
  await expect(password(page)).toHaveValue('');
  expect(await places(page)).toEqual(atRest);

  // An empty password asks for one instead of asking the server.
  let sent = 0;
  page.on('request', (request) => {
    if (request.url().endsWith('/api/auth/login')) sent += 1;
  });
  await username(page).focus();
  await page.getByRole('button', { name: 'Try again', exact: true }).click();
  await expect(password(page)).toBeFocused();
  expect(sent).toBe(0);

  await password(page).fill(user.password);
  await password(page).press('Enter');
  await expect(page).toHaveURL(/\/$/);
  expect(sent).toBe(1);
});

test('signs in once however often Enter is pressed', async ({ page }) => {
  let sent = 0;
  let answer = () => {};
  const held = new Promise<void>((resolve) => (answer = resolve));
  await page.route('**/api/auth/login', async (route) => {
    sent += 1;
    await held;
    await turnedDown(401)(route);
  });
  await page.goto('/login');
  await username(page).fill('someone');
  await password(page).fill('something');
  await password(page).press('Enter');
  const button = page.getByRole('button', { name: 'Signing in...', exact: true });
  await expect(button).toHaveAttribute('aria-busy', 'true');
  await password(page).press('Enter');
  await password(page).press('Enter');
  answer();
  await expect(page.getByRole('button', { name: 'Try again', exact: true })).toBeVisible();
  expect(sent).toBe(1);
});

test('loads the other sign-in options again without touching the password form', async ({ page }) => {
  let failing = true;
  const asked: string[] = [];
  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    if (/^\/api\/auth\/(options|login|proxy-login)$/.test(pathname)) asked.push(pathname);
  });
  await page.route('**/api/auth/options', async (route) => {
    if (failing) await turnedDown(503)(route);
    else await route.continue();
  });
  await page.goto('/login');
  await expect(page.getByText('Other sign-in options couldn’t load')).toBeVisible();
  await username(page).fill('someone');
  await password(page).fill('half a passw');
  const before = await places(page);
  asked.length = 0;

  failing = false;
  await page.getByRole('button', { name: 'Retry options' }).click();
  await expect(page.getByRole('button', { name: 'Sign in with Stub ID' })).toBeVisible();
  await expect(page.getByText('Other sign-in options couldn’t load')).toHaveCount(0);
  expect(asked).toEqual(['/api/auth/options']);
  await expect(username(page)).toHaveValue('someone');
  await expect(password(page)).toHaveValue('half a passw');
  expect(await places(page)).toEqual(before);
});

test('a link opened while signed out is kept through a failed sign-in', async ({ page }) => {
  const user = uniqueUser('auth-link');
  await registerUser(page.context().request, user);
  await page.goto('/share-capture?title=Night+Drive');
  await expect(page).toHaveURL(/\/login\/return\?return_to=/);
  await expect(page.getByRole('status').getByText('Sign in to continue')).toBeVisible();

  await username(page).fill(user.username);
  await password(page).fill('definitely-wrong');
  await password(page).press('Enter');
  await expect(page.getByRole('alert')).toHaveText('Invalid username or password');
  await password(page).fill(user.password);
  await password(page).press('Enter');
  await expect(page).toHaveURL(/\/share-capture\?/);
});

test('a sign-in never leads to another site', async ({ page }) => {
  const user = uniqueUser('auth-away');
  await registerUser(page.context().request, user);
  for (const target of ['https://evil.example/', '//evil.example/oauth/authorize', '/\\evil.example']) {
    await page.goto('/login/return?return_to=' + encodeURIComponent(target));
    await expect(page.getByRole('status').getByText('Sign in to continue')).toHaveCount(0);
    await username(page).fill(user.username);
    await password(page).fill(user.password);
    await password(page).press('Enter');
    await expect(page).toHaveURL(new URL('/', page.url()).href);
    await page.context().clearCookies();
  }
});

test('only a session that ended by itself asks to sign in to continue', async ({ page }) => {
  const user = uniqueUser('auth-ended');
  await registerUser(page.context().request, user);
  await loginViaUi(page, user);
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('status').getByText('Sign in to continue')).toHaveCount(0);

  await loginViaUi(page, user);
  // Whatever the page asks first finds the session gone, so its other questions wait for the press.
  let pressed = () => {};
  const press = new Promise<void>((done) => (pressed = done));
  await page.route('**/api/**', async (route) => {
    await press;
    await route.continue();
  });
  await page.context().clearCookies();
  await openSettings(page);
  pressed();
  await expect(page).toHaveURL(/\/login/);
  await expect(page.getByRole('status').getByText('Sign in to continue')).toBeVisible();
});
