import type { Page, Route } from '@playwright/test';
import { expect, test } from '@playwright/test';
import {
  gapBetween,
  loginViaApi,
  loginViaUi,
  openSettings,
  registerUser,
  uniqueUser,
} from '../helpers/app.js';
import { slowConnection } from '../helpers/late-answers.js';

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

test('a failed sign-in says why, empties a refused password and moves nothing', async ({ page }) => {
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
  // Nobody judged the password, so it stays for the next try.
  await expect(password(page)).toHaveValue(user.password);
  expect(await places(page)).toEqual(atRest);

  // An empty password asks for one instead of asking the server.
  await password(page).fill('');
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

test('a server that does not answer leaves the password where it is', async ({ page }) => {
  await page.clock.install();
  await page.goto('/login');
  await expect(page.getByRole('button', { name: 'Sign in with Stub ID' })).toBeVisible();
  const atRest = await places(page);
  await username(page).fill('someone');
  await password(page).fill('something');
  const silent = 'Soulbeet isn’t answering. Check your connection and try again.';

  // No connection at all.
  await page.route('**/api/auth/login', (route) => route.abort('connectionrefused'));
  await password(page).press('Enter');
  await expect(page.getByRole('alert')).toHaveText(silent);
  await expect(password(page)).toHaveValue('something');
  expect(await places(page)).toEqual(atRest);

  // A connection that never brings an answer.
  await page.unroute('**/api/auth/login');
  let sent = 0;
  await page.route('**/api/auth/login', () => {
    sent += 1;
  });
  await page.getByRole('button', { name: 'Try again', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Signing in...', exact: true })).toBeVisible();
  await expect.poll(() => sent).toBe(1);
  await page.clock.fastForward(19_000);
  await expect(page.getByRole('button', { name: 'Signing in...', exact: true })).toBeVisible();
  await page.clock.fastForward(1_000);
  await expect(page.getByRole('alert')).toHaveText(silent);
  await expect(password(page)).toHaveValue('something');
  await expect(page.getByRole('button', { name: 'Try again', exact: true })).toBeVisible();
  expect(await places(page)).toEqual(atRest);
});

const signedInAs = (page: Page) =>
  page.evaluate(async () => {
    const response = await fetch('/api/auth/me');
    return response.ok ? ((await response.json()) as { username: string } | null)?.username : undefined;
  });

test('an answer that comes after the page gave up signs nobody in', async ({ page }) => {
  const user = uniqueUser('auth-late');
  await registerUser(page.context().request, user);
  await page.context().clearCookies();
  const slow = await slowConnection(['/api/auth/login']);
  try {
    await page.clock.install();
    await page.goto(`${slow.url}/login`);
    await username(page).fill(user.username);
    await password(page).fill(user.password);
    await password(page).press('Enter');
    const late = await slow.answer();
    await page.clock.fastForward(20_000);
    await expect(page.getByRole('alert')).toHaveText('Soulbeet isn’t answering. Check your connection and try again.');

    await expect.poll(() => late.abandoned).toBe(true);
    await late.release();
    await page.waitForTimeout(500);
    expect(await signedInAs(page)).toBeUndefined();
    expect(await page.context().cookies()).toEqual([]);
    // Like any other call of the page: some login proxies answer by this header.
    expect(late.accept).toBe('*/*');
    await expect(page).toHaveURL(/\/login$/);
  } finally {
    slow.close();
  }
});

test('an answer that comes too late never replaces who signed in since', async ({ page }) => {
  const [first, second] = [uniqueUser('auth-first'), uniqueUser('auth-second')];
  await registerUser(page.context().request, first);
  await registerUser(page.context().request, second);
  await page.context().clearCookies();
  const slow = await slowConnection(['/api/auth/login']);
  try {
    await page.clock.install();
    await page.goto(`${slow.url}/login`);
    await username(page).fill(first.username);
    await password(page).fill(first.password);
    await password(page).press('Enter');
    const late = await slow.answer();
    await page.clock.fastForward(20_000);
    await expect(page.getByRole('alert')).toBeVisible();
    await expect.poll(() => late.abandoned).toBe(true);

    slow.speedUp();
    await username(page).fill(second.username);
    await password(page).fill(second.password);
    await password(page).press('Enter');
    await expect(page).toHaveURL(`${slow.url}/`);
    await late.release();
    await page.waitForTimeout(500);
    expect(await signedInAs(page)).toBe(second.username);
  } finally {
    slow.close();
  }
});

test('a sign-in ends with the page it was sent from', async ({ page }) => {
  const user = uniqueUser('auth-left');
  await registerUser(page.context().request, user);
  await page.context().clearCookies();
  const slow = await slowConnection(['/api/auth/login']);
  try {
    await page.goto(`${slow.url}/login/error/denied`);
    await username(page).fill(user.username);
    await password(page).fill(user.password);
    await password(page).press('Enter');
    const late = await slow.answer();
    // Another page of the app, without loading it anew.
    await page.evaluate(() => {
      history.pushState(null, '', '/login');
      dispatchEvent(new PopStateEvent('popstate'));
    });
    await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeVisible();
    await expect.poll(() => late.abandoned).toBe(true);
    await late.release();
    await page.waitForTimeout(500);
    expect(await signedInAs(page)).toBeUndefined();
  } finally {
    slow.close();
  }
});

test('both reverse proxy sign-ins are taken back when no answer comes', async ({ page }) => {
  const slow = await slowConnection(['/api/auth/proxy-login']);
  try {
    await page.clock.install();
    await page.route('**/api/auth/options', (route) =>
      route.fulfill({ json: { sso_provider: null, proxy_auth_enabled: true } }),
    );
    // The first starts by itself, the second with the button.
    await page.goto(`${slow.url}/login`);
    for (const nth of [0, 1]) {
      const late = await slow.answer(nth);
      await page.clock.fastForward(20_000);
      await expect(page.getByRole('alert')).toHaveText('Soulbeet isn’t answering. Check your connection and try again.');
      await expect.poll(() => late.abandoned).toBe(true);
      if (nth === 0) await page.getByRole('button', { name: 'Try again', exact: true }).click();
    }
  } finally {
    slow.close();
  }
});

test('sign-in options that never come can be asked for again', async ({ page }) => {
  await page.clock.install();
  await page.route('**/api/auth/options', () => {});
  await page.goto('/login');
  await expect(page.getByText('Loading sign-in options...')).toBeVisible();
  await page.clock.fastForward(20_000);
  await expect(page.getByRole('button', { name: 'Retry options' })).toBeVisible();
  await expect(page.getByRole('status').getByText('Other sign-in options couldn’t load')).toBeVisible();
});

test('a retry of the sign-in options never loses the keyboard', async ({ page }) => {
  let answer: { status: number; json: object } = { status: 503, json: {} };
  await page.route('**/api/auth/options', (route) => route.fulfill(answer));
  await page.goto('/login');
  const retry = page.getByRole('button', { name: 'Retry options' });
  await retry.focus();
  await page.keyboard.press('Enter');
  await expect(retry).toBeFocused();

  // There is no other way after all.
  answer = { status: 200, json: { sso_provider: null } };
  await page.keyboard.press('Enter');
  await expect(retry).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeFocused();

  answer = { status: 503, json: {} };
  await page.reload();
  await retry.focus();
  answer = { status: 200, json: { sso_provider: 'House Login' } };
  await page.keyboard.press('Enter');
  await expect(page.getByRole('button', { name: 'Sign in with House Login' })).toBeFocused();
});

test('a reverse proxy signs in by itself once, and never after a password was sent', async ({ page }) => {
  const calls: string[] = [];
  let answerOptions = () => {};
  const held = new Promise<void>((resolve) => (answerOptions = resolve));
  await page.route('**/api/auth/options', async (route) => {
    await held;
    await route.fulfill({ json: { sso_provider: null, proxy_auth_enabled: true } });
  });
  await page.route('**/api/auth/login', async (route) => {
    calls.push('login');
    await turnedDown(401)(route);
  });
  await page.route('**/api/auth/proxy-login', async (route) => {
    calls.push('proxy');
    await turnedDown(409)(route);
  });
  await page.goto('/login');
  await username(page).fill('someone');
  await password(page).fill('something');
  await password(page).press('Enter');
  await expect(page.getByRole('alert')).toHaveText('Invalid username or password');
  answerOptions();
  const proxied = page.getByRole('button', { name: 'Sign in with Single Sign-On' });
  await expect(proxied).toBeVisible();
  await expect(page.getByRole('alert')).toHaveText('Invalid username or password');
  expect(calls).toEqual(['login']);

  // On a page where nobody typed anything it does, and tells why it failed at its own button.
  calls.length = 0;
  await page.reload();
  const alert = page.getByRole('alert');
  await expect(alert).toHaveText('Soulbeet can’t sign you in here. Ask the person who runs this server.');
  expect(calls).toEqual(['proxy']);
  const again = page.getByRole('button', { name: 'Try again', exact: true });
  await expect(again).toHaveCount(1);
  await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeVisible();
  await expect.poll(() => gapBetween(alert, again)).toBe(8);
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
  await page.goto('/login');
  const home = new URL('/', page.url()).href;
  for (const target of ['https://evil.example/', '//evil.example/oauth/authorize', '/\\evil.example']) {
    await page.goto('/login/return?return_to=' + encodeURIComponent(target));
    await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeVisible();
    await expect(page.getByRole('status').getByText('Sign in to continue')).toHaveCount(0);
    await username(page).fill(user.username);
    await password(page).fill(user.password);
    await password(page).press('Enter');
    await expect(page).toHaveURL(home);
    await page.context().clearCookies();
  }
});

test('only a session that ended by itself asks to sign in to continue', async ({ page }) => {
  const user = uniqueUser('auth-ended');
  await registerUser(page.context().request, user);
  await loginViaUi(page, user);
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('button', { name: 'Sign in', exact: true })).toBeVisible();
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
