import { expect, test, type APIRequestContext, type Page, type Route } from '@playwright/test';
import { loginViaApi, registerUser, uniqueUser, type TestUser } from '../helpers/app.js';

const createPath = '**/api/auth/pairing/create';
const statusPath = '**/api/auth/pairing/status*';
const revokePath = '**/api/auth/pairing/revoke';

let user: TestUser;

test.beforeEach(async ({ context, page }) => {
  user = uniqueUser('link');
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  await page.clock.install();
  await page.goto('/settings?tab=account');
});

const dialogOf = (page: Page) => page.getByRole('dialog');
const codeOf = (page: Page) => dialogOf(page).getByTestId('link-device-code');
const button = (page: Page, name: string) => dialogOf(page).getByRole('button', { name, exact: true });
/** Words that are read on the screen, neither kept for their size nor only spoken. */
const seen = (page: Page, words: string | RegExp) =>
  dialogOf(page).locator('p:not([role="status"]), span').and(dialogOf(page).getByText(words)).filter({ visible: true });
const spoken = (page: Page) => dialogOf(page).getByRole('status');
const title = (page: Page, name: string) => dialogOf(page).getByRole('heading', { name, exact: true });

async function openDialog(page: Page) {
  await page.getByRole('button', { name: 'Link a Device', exact: true }).click();
  await expect(title(page, 'Link a Device')).toBeVisible();
}

async function openCode(page: Page): Promise<string> {
  await openDialog(page);
  await expect(codeOf(page)).toBeVisible();
  return (await codeOf(page).textContent())!.trim();
}

/** Counts the codes the page asks for. */
function createdIn(page: Page): () => number {
  let created = 0;
  page.on('request', (request) => {
    if (request.url().endsWith('/api/auth/pairing/create')) created += 1;
  });
  return () => created;
}

/** The middle of a button, to press the same place again whatever is there. */
async function placeOf(page: Page, name: string): Promise<[number, number]> {
  const box = (await button(page, name).boundingBox())!;
  return [box.x + box.width / 2, box.y + box.height / 2];
}

/** Signs in as an app or a TV does, which knows nothing but the code. */
const redeem = (request: APIRequestContext, code: string, name: string) =>
  request.post('/api/auth/pairing/redeem', {
    data: { manual_code: code, device_name: name, platform: 'android' },
  });

/** Ids of the codes the page gave back. */
function revokedIn(page: Page): string[] {
  const ids: string[] = [];
  page.on('request', (request) => {
    if (request.url().endsWith('/api/auth/pairing/revoke')) ids.push(request.postDataJSON().pairing_id);
  });
  return ids;
}

const expectNoCode = async (page: Page) => {
  await expect(codeOf(page)).toHaveCount(0);
  await expect(dialogOf(page).getByRole('img')).toHaveCount(0);
};

test('a code signs one device in and the dialog says which', async ({ page, playwright, baseURL }) => {
  const device = await playwright.request.newContext({ baseURL });
  const code = await openCode(page);
  await expect(dialogOf(page).getByRole('img', { name: 'Device pairing QR code' })).toBeVisible();
  await expect(spoken(page)).toHaveText('Code ready');
  // Read character by character, not as a word.
  await expect(dialogOf(page).getByText([...code.replace('-', '')].join(' '), { exact: true })).toBeAttached();

  const linked = await redeem(device, code, 'Living Room TV');
  expect(linked.status()).toBe(200);
  const session = await linked.json();
  expect(session.username).toBe(user.username);
  expect((await redeem(device, code, 'Another TV')).status()).toBe(409);

  await expect(title(page, 'Device linked')).toBeVisible();
  await expect(seen(page, 'Connected to Living Room TV')).toBeVisible();
  await expectNoCode(page);

  // The device can link the next one, with the checks of every session.
  const headers = { Authorization: `Bearer ${session.auth_token}` };
  const created = await device.post('/api/auth/pairing/create', { headers });
  expect(created.status()).toBe(200);
  const { pairing_id: id } = await created.json();
  const status = await device.get(`/api/auth/pairing/status?id=${id}`, { headers });
  expect(await status.json()).toMatchObject({ state: 'pending', expires_in_secs: expect.any(Number) });

  expect((await device.post('/api/auth/pairing/create')).status()).toBe(401);
  expect((await device.get(`/api/auth/pairing/status?id=${id}`)).status()).toBe(401);
  const stranger = uniqueUser('stranger');
  await registerUser(device, stranger);
  expect((await device.post('/api/auth/login', { data: stranger })).status()).toBe(200);
  expect((await device.get(`/api/auth/pairing/status?id=${id}`)).status()).toBe(409);
  await device.post('/api/auth/pairing/revoke', { data: { pairing_id: id } });
  const still = await page.request.get(`/api/auth/pairing/status?id=${id}`);
  expect(await still.json()).toMatchObject({ state: 'pending' });
  await device.dispose();

  await button(page, 'Done').click();
  await expect(dialogOf(page)).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Link a Device', exact: true })).toBeFocused();
});

test('a page of one listener makes no code for another who signed in meanwhile', async ({ context, page }) => {
  await expect(page.getByText(`sign in as ${user.username} on a phone`)).toBeVisible();
  const other = uniqueUser('other');
  await registerUser(context.request, other);
  await loginViaApi(context, other);

  const answered = page.waitForResponse(createPath);
  await page.getByRole('button', { name: 'Link a Device', exact: true }).click();
  await expect(page.getByText(`sign in as ${user.username} on a phone`)).toBeAttached();
  expect((await answered).status()).toBe(403);
  await expect(title(page, "Couldn't create a code")).toBeVisible();
  await expect(seen(page, 'Another account is signed in now. Load this page again.')).toBeVisible();
  await expectNoCode(page);

  await page.reload();
  const code = await openCode(page);
  await expect(seen(page, other.username)).toBeVisible();
  const linked = await redeem(context.request, code, 'Hallway tablet');
  expect((await linked.json()).username).toBe(other.username);
});

test('an app that names no account gets a code, one that names another does not', async ({ page }) => {
  const create = (data?: unknown) => page.request.post('/api/auth/pairing/create', { data });
  const id = (await (await page.request.get('/api/auth/me')).json()).user_id;
  for (const known of [undefined, {}, { expected_user_id: null }, { expected_user_id: id }]) {
    expect((await create(known)).status(), JSON.stringify(known)).toBe(200);
  }
  const refused = await create({ expected_user_id: 'somebody-else' });
  expect(refused.status()).toBe(403);
  expect(JSON.stringify(await refused.json())).toContain('"reason":"other_account"');
});

test('a code is gone when its time is over and a new one takes its place', async ({ page }) => {
  const revoked = revokedIn(page);
  const first = await openCode(page);
  await button(page, 'Copy').focus();
  await page.clock.runFor(59_500);
  await expect(spoken(page)).toHaveText('The code expires in 30 seconds.');
  await page.clock.runFor(31_000);

  await expect(title(page, 'Pairing code expired')).toBeVisible();
  await expectNoCode(page);
  await expect(spoken(page)).toHaveText('Pairing code expired');
  // Copy went away with the focus on it.
  await expect(title(page, 'Pairing code expired')).toBeFocused();
  // Only this page's time went by, so the server still knew the code.
  await expect.poll(() => revoked.length).toBeGreaterThan(0);
  expect(new Set(revoked).size).toBe(1);
  expect((await redeem(page.request, first, 'Late TV')).status()).toBe(409);

  await button(page, 'Generate new code').click();
  await expect(codeOf(page)).toBeVisible();
  await expect(codeOf(page)).not.toHaveText(first);
  await expect(title(page, 'Link a Device')).toBeVisible();
});

test('a press on Cancel as a device links closes the dialog and makes no code', async ({ page }) => {
  const code = await openCode(page);
  const cancel = await placeOf(page, 'Cancel');
  const created = createdIn(page);
  await redeem(page.request, code, 'Living Room TV');
  await expect(title(page, 'Device linked')).toBeVisible();
  await page.mouse.click(...cancel);
  await expect(dialogOf(page)).toHaveCount(0);
  expect(created()).toBe(0);
});

test('a double press on Link another device makes one code and leaves the dialog open', async ({ page }) => {
  const first = await openCode(page);
  await redeem(page.request, first, 'Living Room TV');
  await expect(title(page, 'Device linked')).toBeVisible();
  const created = createdIn(page);
  await page.mouse.dblclick(...(await placeOf(page, 'Link another device')));
  await expect(codeOf(page)).toBeVisible();
  await expect(codeOf(page)).not.toHaveText(first);
  expect(created()).toBe(1);
});

test('a press on the new code button within half a second of the last one does not count', async ({ page }) => {
  const first = await openCode(page);
  const created = createdIn(page);
  const place = await placeOf(page, 'Generate new code');
  // The page's time stands still, so the new code is there at once for it.
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1_000);
  await page.mouse.click(...place);
  await expect(codeOf(page)).not.toHaveText(first);
  const second = (await codeOf(page).textContent())!;
  await page.clock.runFor(400);
  await page.mouse.click(...place);
  await expect(codeOf(page)).toHaveText(second);
  await page.clock.runFor(500);
  await page.mouse.click(...place);
  await expect(codeOf(page)).not.toHaveText(second);
  expect(created()).toBe(2);
});

test('after sleep or a clock change the code is hidden until the server knows it', async ({ page }) => {
  let hold = false;
  const held: Route[] = [];
  await page.route(statusPath, (route) => {
    if (hold) held.push(route);
    else void route.continue();
  });
  const code = await openCode(page);
  const now = () => page.evaluate(() => Date.now());

  // Only the clock on the wall moves: a computer that slept, or one whose clock was set.
  for (const away of [20 * 60_000, -60 * 60_000]) {
    hold = true;
    await page.clock.setSystemTime((await now()) + away);
    await expectNoCode(page);
    await expect(title(page, 'Link a Device')).toBeVisible();
    hold = false;
    await expect.poll(() => held.length).toBeGreaterThan(0);
    for (const route of held.splice(0)) await route.continue();
    await expect(codeOf(page)).toHaveText(code);
  }

  // The same, but the code was used up meanwhile.
  await redeem(page.request, code, 'Kitchen phone');
  await page.clock.setSystemTime((await now()) + 20 * 60_000);
  await expect(seen(page, 'Connected to Kitchen phone')).toBeVisible();
  await expectNoCode(page);
});

test('a lid that was closed for an hour never shows an old code', async ({ page }) => {
  await openCode(page);
  await page.route(statusPath, (route) => route.abort());
  await page.clock.fastForward('01:00:00');
  await expect(title(page, 'Pairing code expired')).toBeVisible();
  await expectNoCode(page);
});

test('a code that cannot be checked stays until its time is over and is revoked on closing', async ({ page }) => {
  const revoked = revokedIn(page);
  await openCode(page);
  let answers = false;
  await page.route(statusPath, (route) => (answers ? route.continue() : route.abort()));
  await expect(seen(page, "Couldn't check this code.")).toBeVisible({ timeout: 15_000 });
  await expect(codeOf(page)).toBeVisible();
  answers = true;
  await button(page, 'Check again').click();
  await expect(button(page, 'Check again')).toHaveCount(0);
  await expect(title(page, 'Link a Device')).toBeFocused();
  await expect(codeOf(page)).toBeVisible();

  expect(revoked).toHaveLength(0);
  await button(page, 'Cancel').click();
  await expect(dialogOf(page)).toHaveCount(0);
  await expect.poll(() => revoked.length).toBe(1);
  const status = await page.request.get(`/api/auth/pairing/status?id=${revoked[0]}`);
  expect(await status.json()).toEqual({ state: 'revoked' });
});

test('a code that arrives after closing is revoked and not shown', async ({ page }) => {
  let release = () => {};
  const closed = new Promise<void>((resolve) => { release = resolve; });
  await page.route(createPath, async (route) => {
    const response = await route.fetch();
    await closed;
    await route.fulfill({ response });
  });
  const revoked = page.waitForResponse(revokePath);
  await openDialog(page);
  await expect(button(page, 'Generate new code')).toHaveAttribute('aria-disabled', 'true');
  await page.keyboard.press('Escape');
  await expect(dialogOf(page)).toHaveCount(0);
  release();
  expect((await revoked).status()).toBe(200);
  await expect(dialogOf(page)).toHaveCount(0);
});

test('a code made on a second page ends the first one, which says so', async ({ context, page }) => {
  const first = await openCode(page);
  const other = await context.newPage();
  await other.goto('/settings?tab=account');
  const second = await openCode(other);
  await expect(title(page, 'Pairing code cancelled')).toBeVisible();
  await expectNoCode(page);
  expect((await redeem(page.request, first, 'Late TV')).status()).toBe(409);
  expect((await redeem(page.request, second, 'Hallway tablet')).status()).toBe(200);
  await expect(seen(other, 'Connected to Hallway tablet')).toBeVisible();
});

test('too many codes say when the next one is possible', async ({ page }) => {
  for (let made = 0; made < 15; made += 1) {
    expect((await page.request.post('/api/auth/pairing/create')).status()).toBe(200);
  }
  // The server's own answer with another time, far from the minute a page assumes without one.
  await page.route(createPath, async (route) => {
    const response = await route.fetch();
    expect(response.status()).toBe(429);
    const body = (await response.text()).replace(/"reason":"wait","seconds":\d+/, '"reason":"wait","seconds":23');
    await route.fulfill({ response, body });
  });
  await page.getByRole('button', { name: 'Link a Device', exact: true }).click();
  await expect(title(page, "Couldn't create a code")).toBeVisible();
  await expect(seen(page, /^Too many codes in a short time\. You can try again in 0:(2[0-3]|1\d)\.$/)).toBeVisible();
  await expect(button(page, 'Try again')).toHaveAttribute('aria-disabled', 'true');
  await page.clock.runFor(24_000);
  await expect(seen(page, 'Too many codes in a short time. You can try again now.')).toBeVisible();
  await expect(button(page, 'Try again')).not.toHaveAttribute('aria-disabled', 'true');
});

test('a clipboard that says no leaves the code to select', async ({ page }) => {
  const code = await openCode(page);
  await page.evaluate(() => {
    const refuse = () => Promise.reject(new Error('denied'));
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: refuse } });
  });
  // The older way still works over plain http, also inside the dialog.
  await button(page, 'Copy').click();
  await expect(button(page, 'Copied')).toBeVisible();
  await expect(spoken(page)).toHaveText('Copied');

  await page.evaluate(() => { document.execCommand = () => false; });
  await expect(button(page, 'Copy')).toBeVisible();
  // What was said before is not said again.
  await expect(spoken(page)).toHaveText('');
  await button(page, 'Copy').click();
  await expect(seen(page, 'Select and copy the code manually.')).toBeVisible();
  await expect(button(page, 'Copy')).toBeFocused();
  await expect(codeOf(page)).toHaveText(code);
});

const languages = {
  en: { open: 'Link a Device', cancel: 'Cancel', next: 'Generate new code', expired: 'Pairing code expired', retry: 'Try again', linked: 'Device linked' },
  de: { open: 'Gerät verknüpfen', cancel: 'Abbrechen', next: 'Neuen Code erstellen', expired: 'Code abgelaufen', retry: 'Erneut versuchen', linked: 'Gerät verknüpft' },
  fr: { open: 'Associer un appareil', cancel: 'Annuler', next: 'Générer un nouveau code', expired: 'Code expiré', retry: 'Réessayer', linked: 'Appareil associé' },
};

/** Where the window, its title and its three buttons are. */
const places = (page: Page) =>
  dialogOf(page).evaluate((dialog) => {
    const of = (element: Element | null | undefined) => {
      const box = element!.getBoundingClientRect();
      return [box.x, box.y, box.width, box.height].map((n) => Math.round(n * 10) / 10);
    };
    const buttons = Array.from(dialog.querySelectorAll('button'));
    return {
      window: of(dialog.querySelector('h2')!.closest('.shadow-2xl')),
      title: of(dialog.querySelector('h2')).slice(0, 2),
      close: of(buttons[0]),
      cancel: of(buttons.at(-2)),
      next: of(buttons.at(-1)),
    };
  });

/** What reaches over the window or hides a part of itself. */
const cut = (page: Page) =>
  dialogOf(page).evaluate((dialog) => {
    const right = dialog.querySelector('h2')!.closest('.shadow-2xl')!.getBoundingClientRect().right;
    return Array.from(dialog.querySelectorAll('h2, p:not(.sr-only), span:not(.sr-only), button, img'))
      .filter((it) => it.getBoundingClientRect().right > right || (getComputedStyle(it).overflowX !== 'visible' && it.scrollWidth > it.clientWidth + 1))
      .map((it) => it.textContent);
  });

for (const [locale, words] of Object.entries(languages)) {
  test.describe(`nothing moves in ${locale}`, () => {
    test.use({ locale });
    for (const width of [320, 390, 1280]) {
      test(`from the first moment to the end of a code at ${width}`, async ({ page }) => {
        await page.setViewportSize({ width, height: 844 });
        let release = () => {};
        const hold = new Promise<void>((resolve) => { release = resolve; });
        await page.route(createPath, async (route) => {
          await hold;
          await route.continue();
        });
        await page.getByRole('button', { name: words.open, exact: true }).click();
        await expect(button(page, words.next)).toBeVisible();
        const waiting = await places(page);
        release();
        await expect(codeOf(page)).toBeVisible();
        expect(await places(page)).toEqual(waiting);
        expect(await cut(page)).toEqual([]);

        await page.clock.runFor(90_000);
        await expect(title(page, words.expired)).toBeVisible();
        expect(await places(page)).toEqual(waiting);

        await page.unroute(createPath);
        await page.route(createPath, (route) => route.abort());
        await button(page, words.next).click();
        await expect(button(page, words.retry)).toBeVisible();
        expect(await places(page)).toEqual(waiting);
        await expect(button(page, words.cancel)).toBeVisible();

        await page.unroute(createPath);
        await page.clock.runFor(600);
        await button(page, words.retry).click();
        const code = (await codeOf(page).textContent())!.trim();
        await redeem(page.request, code, 'TV');
        await expect(title(page, words.linked)).toBeVisible();
        expect(await places(page)).toEqual(waiting);
      });
    }
  });
}

test('a code without squares keeps every place', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  let release = () => {};
  const hold = new Promise<void>((resolve) => { release = resolve; });
  await page.route(createPath, async (route) => {
    await hold;
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), qr_svg: '' } });
  });
  await page.getByRole('button', { name: 'Link a Device', exact: true }).click();
  await expect(button(page, 'Generate new code')).toBeVisible();
  const waiting = await places(page);
  release();
  await expect(codeOf(page)).toBeVisible();
  await expect(dialogOf(page).getByText('It works once and until you make a new one.', { exact: true }).filter({ visible: true })).toHaveCount(1);
  expect(await places(page)).toEqual(waiting);
});

for (const [locale, open, widths] of [
  ['de', 'Gerät verknüpfen', [375, 390]],
  ['ru', 'Привязать устройство', [375, 390]],
  ['fr', 'Associer un appareil', [320]],
] as const) {
  test.describe(`right button in ${locale}`, () => {
    test.use({ locale });
    for (const width of widths) {
      test(`all its words keep one line at ${width} with 6 px less room`, async ({ page }) => {
        await page.setViewportSize({ width, height: 844 });
        await page.getByRole('button', { name: open, exact: true }).click();
        await expect(codeOf(page)).toBeVisible();
        const lines = await dialogOf(page).locator('button').last().evaluate((it) => {
          const row = it.parentElement!;
          row.style.width = `${row.clientWidth - 6}px`;
          const walker = document.createTreeWalker(it, NodeFilter.SHOW_TEXT);
          const found: Record<string, number> = {};
          for (let node = walker.nextNode(); node; node = walker.nextNode()) {
            const range = document.createRange();
            range.selectNodeContents(node);
            found[node.textContent!] = range.getClientRects().length;
          }
          return found;
        });
        expect(Object.keys(lines)).toHaveLength(3);
        expect(lines).toEqual(Object.fromEntries(Object.keys(lines).map((words) => [words, 1])));
      });
    }
  });
}

test.describe('narrow phone in ru', () => {
  test.use({ locale: 'ru' });
  test('a button never breaks a word in two', async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 640 });
    const broken = () =>
      dialogOf(page).locator('button').evaluateAll((buttons) =>
        buttons.flatMap((it) => {
          const walker = document.createTreeWalker(it, NodeFilter.SHOW_TEXT);
          const found: string[] = [];
          for (let node = walker.nextNode(); node; node = walker.nextNode()) {
            for (const word of node.textContent!.matchAll(/\S+/g)) {
              const range = document.createRange();
              range.setStart(node, word.index);
              range.setEnd(node, word.index + word[0].length);
              if (range.getClientRects().length > 1) found.push(word[0]);
            }
          }
          return found;
        }),
      );
    await page.getByRole('button', { name: 'Привязать устройство', exact: true }).click();
    const code = (await codeOf(page).textContent())!.trim();
    expect(await broken()).toEqual([]);

    await redeem(page.request, code, 'TV');
    await expect(title(page, 'Устройство привязано')).toBeVisible();
    expect(await broken()).toEqual([]);
    expect(await cut(page)).toEqual([]);
  });
});
