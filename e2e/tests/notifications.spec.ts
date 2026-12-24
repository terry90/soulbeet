// The messages about shared music on a server that answers as told. Dots, count and rows say what the
// server confirmed, the header says once what failed, and nothing moves for either.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Locator, Page, Route, WebSocketRoute } from '@playwright/test';
import { expect, test } from '@playwright/test';
import { freshSession, type TestUser } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

type Message = { id: string; read_at?: string; [key: string]: unknown };
type Answer = 'ok' | 'fail' | 'hold';

const album = (n: number, title: string, read = false): Message => ({
  id: `n-${n}`, kind: 'share_received', title: 'Mina shared an album', body: `${title} · Hollow Pines`,
  payload: {
    batch_id: `b-${n}`, sender_user_id: 'u-mina', sender_username: 'Mina', is_album: true, track_count: 9,
    already_owned_count: 0, lead_title: 'Porch Light', lead_artist: 'Hollow Pines', lead_album: title, lead_song_id: `s-${n}`,
  },
  created_at: new Date(Date.now() - (100 - n) * 600_000).toISOString(),
  ...(read ? { read_at: new Date().toISOString() } : {}),
});

const busy = { status: 503, json: { message: 'error running server function: database is locked', code: 503, details: null } };

/** Answers for the messages. The page is not open yet. */
async function giveInbox(page: Page, messages: Message[]) {
  const server = { messages, read: 'ok' as Answer, dismiss: 'ok' as Answer, list: 'ok' as Answer, writes: [] as unknown[] };
  const sockets: WebSocketRoute[] = [];
  let rev = 100;
  const unread = () => server.messages.filter((message) => !message.read_at).length;
  const answer = async (route: Route, how: Answer, ok: () => unknown) => {
    if (how === 'ok') await route.fulfill({ json: ok() });
    if (how === 'fail') await route.fulfill(busy);
  };
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => { sockets.push(socket); });
  await page.route(/\/api\/notifications(\?|$)/, (route) =>
    answer(route, server.list, () => ({ items: server.messages.slice(0, 50), unread_count: unread(), newest_id: server.messages[0]?.id })));
  await page.route('**/api/notifications/unread-count', (route) => answer(route, 'ok', () => ({ unread_count: unread() })));
  await page.route('**/api/notifications/read', (route) => {
    const asked = route.request().postDataJSON() as { ids: string[]; all: boolean; up_to?: string };
    server.writes.push(asked);
    return answer(route, server.read, () => {
      const from = asked.all ? server.messages.findIndex((message) => message.id === asked.up_to) : 0;
      server.messages = server.messages.map((message, nth) =>
        (asked.all ? nth >= from : asked.ids.includes(message.id)) ? { ...message, read_at: message.read_at ?? 'now' } : message);
      return { unread_count: unread() };
    });
  });
  await page.route('**/api/notifications/dismiss', (route) => {
    const { ids } = route.request().postDataJSON() as { ids: string[] };
    server.writes.push({ dismiss: ids });
    return answer(route, server.dismiss, () => {
      server.messages = server.messages.filter((message) => !ids.includes(message.id));
      return { unread_count: unread() };
    });
  });
  const arrive = (notification: Message) => {
    server.messages = [notification, ...server.messages];
    rev += 1;
    for (const socket of sockets) socket.send(Buffer.from(JSON.stringify({ Notification: { notification, rev } })));
  };
  const bell = page.getByRole('button', { name: /^(Notifications|Benachrichtigungen|Notificaciones|Уведомления)/ });
  return { server, sockets, unread, arrive, bell, drawer: page.getByRole('dialog', { name: 'Notifications', exact: true }) };
}

async function withInbox(page: Page, messages: Message[]) {
  const { server, sockets, unread, arrive, bell, drawer } = await giveInbox(page, messages);
  await page.goto('/');
  await expect(bell).toHaveAccessibleName(unread() ? new RegExp(`\\b${unread()}\\b`) : /^\S+$/);
  await expect.poll(() => sockets.length).toBeGreaterThan(0);
  return { server, arrive, bell, drawer };
}

/** The two songs of n-2, once `when` is over. */
async function giveSongs(page: Page, when = Promise.resolve()) {
  await page.route('**/api/shares/batch**', async (route) => {
    await when;
    await route.fulfill({ json: {
      batch_id: 'b-2', sender_username: 'Mina', recipient_usernames: [], is_recipient: true, created_at: new Date().toISOString(),
      is_album: true, album_name: 'Night Garden', album_id: null, cover_art_id: null, already_owned_count: 0, indexing_count: 0,
      tracks: [1, 2].map((n) => ({
        share_id: `t-${n}`, song_id: `s-${n}`, title: `Porch Light ${n}`, artist: 'Hollow Pines', album: 'Night Garden', duration_s: 200,
        album_id: null, cover_art_id: null, status: 'ready',
      })),
    } });
  });
}

const dots = (drawer: Locator) => drawer.getByTestId('unread-dot');
const badge = (page: Page) => page.getByTestId('notifications-unread-badge');
const box = async (target: Locator) => (await target.boundingBox())!;
/** What the app says in a language. */
const texts = (locale: string): Record<string, string> =>
  Object.assign({}, ...['notifications', 'library'].map((file) =>
    JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, `${file}.json`), 'utf8')) as object));
/** The list slides in from the right. */
const atRest = (drawer: Locator) =>
  drawer.evaluate((panel) => Promise.all(panel.getAnimations().map((slide) => slide.finished.catch(() => undefined))).then(() => undefined));

test.use({ viewport: { width: 390, height: 844 } });
let user: TestUser;
test.beforeEach(async ({ context, page }) => { ({ user } = await freshSession(context, page, 'shared-with-me')); });

test('a refused Mark all read keeps the dots and the count until the retry is confirmed', async ({ page }) => {
  const { server, bell, drawer } = await withInbox(page, [album(3, 'Night Garden'), album(2, 'Copper Season'), album(1, 'Tin Weather', true)]);
  await bell.click();
  const close = drawer.getByRole('button', { name: 'Close notifications' });
  await expect(close).toBeFocused();
  await expect(dots(drawer)).toHaveCount(2);
  await atRest(drawer);
  const places = async () => [await box(drawer.getByRole('heading', { name: 'Notifications' })), await box(close), await box(drawer.getByText('Copper Season'))];
  const before = await places();

  server.read = 'fail';
  await drawer.getByRole('button', { name: 'Mark all read' }).focus();
  await page.keyboard.press('Enter');
  const retry = drawer.getByRole('button', { name: 'Retry' });
  await expect(retry).toBeFocused();
  await expect(drawer.getByRole('status')).toHaveText(/^Couldn’t mark all as read\.$/);
  await expect(dots(drawer)).toHaveCount(2);
  await expect(badge(page)).toHaveText('2');
  expect(server.writes).toEqual([{ ids: [], all: true, up_to: 'n-3' }]);
  expect(await places()).toEqual(before);
  await expect(drawer.getByText(/locked|503/)).toHaveCount(0);

  await page.keyboard.press('Escape');
  await expect(bell).toBeFocused();
  await bell.click();
  await atRest(drawer);
  await expect(retry).toBeVisible();
  await expect(dots(drawer)).toHaveCount(2);

  server.read = 'ok';
  // Retry stands where Mark all read was, so it takes no press right after that one.
  await page.waitForTimeout(600);
  await retry.click();
  await expect(dots(drawer)).toHaveCount(0);
  await expect(badge(page)).toHaveCount(0);
  await expect(drawer.getByRole('button', { name: /Retry|Mark all read/ })).toHaveCount(0);
  await expect(close).toBeFocused();
  expect(server.writes).toHaveLength(2);
  expect(await places()).toEqual(before);
});

test('the spinner stands where the check was while messages are being marked', async ({ page }) => {
  const { server, bell, drawer } = await withInbox(page, [album(2, 'Night Garden'), album(1, 'Tin Weather')]);
  await bell.click();
  await atRest(drawer);
  const command = drawer.getByRole('button', { name: /^(Mark all read|Marking…)$/ });
  // The icon itself turns, its cell does not.
  const cell = command.locator('svg').locator('..');
  const [check, words] = [await box(cell), await box(command)];

  server.read = 'hold';
  await command.click();
  await expect(command).toHaveAccessibleName('Marking…');
  await expect(command).toHaveAttribute('aria-busy', 'true');
  expect(await box(cell)).toEqual(check);
  expect(await box(command)).toEqual(words);
  await expect(dots(drawer)).toHaveCount(2);
});

test('the keyboard stays in the list, and Escape closes More before the list', async ({ page }) => {
  const { bell, drawer } = await withInbox(page, [album(2, 'Night Garden'), album(1, 'Tin Weather')]);
  await bell.click();
  await expect(drawer.getByRole('button', { name: 'Close notifications' })).toBeFocused();
  for (const key of ['Tab', 'Shift+Tab']) {
    for (let presses = 0; presses < 9; presses += 1) {
      await page.keyboard.press(key);
      expect(await drawer.evaluate((panel) => panel.contains(document.activeElement)), `${key} ${presses}`).toBe(true);
    }
  }
  const more = drawer.getByRole('button', { name: /More.*Night Garden/ });
  await more.click();
  await expect(page.getByRole('menuitem', { name: 'Dismiss' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menuitem')).toHaveCount(0);
  await expect(drawer).toBeVisible();
  await expect(more).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(drawer).toHaveCount(0);
  await expect(bell).toBeFocused();
});

test('a message that could not be dismissed comes back to its place', async ({ page }) => {
  const { server, bell, drawer } = await withInbox(page, [album(3, 'Night Garden'), album(2, 'Copper Season'), album(1, 'Tin Weather')]);
  await bell.click();
  const titles = drawer.getByRole('listitem');
  await expect(titles).toHaveCount(3);
  server.dismiss = 'fail';
  const dismiss = async () => {
    await drawer.getByRole('button', { name: /More.*Copper Season/ }).click();
    await page.getByRole('menuitem', { name: 'Dismiss' }).click();
  };
  await dismiss();
  await expect(drawer.getByRole('status')).toHaveText(/^Couldn’t dismiss it\.$/);
  await expect(titles.nth(1)).toContainText('Copper Season');
  await expect(badge(page)).toHaveText('3');

  server.dismiss = 'ok';
  await page.waitForTimeout(600);
  await drawer.getByRole('button', { name: 'Retry' }).click();
  await expect(titles).toHaveCount(2);
  await expect(badge(page)).toHaveText('2');
  expect(server.writes).toEqual([{ dismiss: ['n-2'] }, { dismiss: ['n-2'] }]);

  // The keyboard goes on with the row that took the place.
  await drawer.getByRole('button', { name: /More.*Night Garden/ }).focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('menuitem', { name: 'Dismiss' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(titles).toHaveCount(1);
  await expect(drawer.getByRole('button', { name: /^Unread.*Tin Weather/ })).toBeFocused();
});

test('opening shared music marks it read once its songs are there, and a refusal leaves Play alone', async ({ page }) => {
  const { server, bell, drawer } = await withInbox(page, [album(2, 'Night Garden'), album(1, 'Tin Weather')]);
  let showSongs = () => {};
  const songs = new Promise<void>((resolve) => { showSongs = resolve; });
  await giveSongs(page, songs);
  server.read = 'fail';
  await bell.click();
  await drawer.getByRole('button', { name: /^Unread.*Night Garden/ }).click();
  const shared = page.getByRole('dialog').filter({ hasText: 'Mina' });
  await expect(page.getByText('Preparing preview')).toBeVisible();
  expect(server.writes).toEqual([]);
  showSongs();
  await expect(shared.getByText('Porch Light 2')).toBeVisible();
  await expect.poll(() => server.writes).toEqual([expect.objectContaining({ ids: ['n-2'], all: false })]);
  await expect(badge(page)).toHaveText('2');
  await expect(shared.getByRole('button', { name: 'Play All' })).toBeEnabled();

  await page.keyboard.press('Escape');
  await expect(bell).toBeFocused();
  await bell.click();
  await expect(drawer.getByRole('status')).toHaveText(/^Couldn’t mark it as read\.$/);
  await expect(dots(drawer)).toHaveCount(2);
  server.read = 'ok';
  await drawer.getByRole('button', { name: 'Retry' }).click();
  await expect(dots(drawer)).toHaveCount(1);
  await expect(badge(page)).toHaveText('1');
});

for (const signedIn of [true, false]) {
  test(`a link to shared music shows its songs ${signedIn ? 'at once' : 'after the sign-in'}`, async ({ context, page }) => {
    const { server } = await giveInbox(page, [album(2, 'Night Garden'), album(1, 'Tin Weather')]);
    await giveSongs(page);
    if (!signedIn) await context.clearCookies();
    await page.goto('/shared/b-2?notif=n-2');
    if (!signedIn) {
      await page.getByPlaceholder('Enter username').fill(user.username);
      await page.getByPlaceholder('Enter password').fill(user.password);
      await page.keyboard.press('Enter');
    }
    const shared = page.getByRole('dialog').filter({ hasText: 'Mina' });
    await expect(shared.getByText('Porch Light 2')).toBeVisible();
    await expect(page).toHaveURL('/');
    await expect(badge(page)).toHaveText('1');
    expect(server.writes).toEqual([expect.objectContaining({ ids: ['n-2'], all: false })]);
    await page.keyboard.press('Escape');
    await expect(shared).toHaveCount(0);
  });
}

test('only the title of the music is ever cut, on the card and after three rows', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  const long = 'The Long Way Home Through the Orchard, Past the Mill and Over the Frozen River, Pt. 2 (Live)';
  const { arrive, bell, drawer } = await withInbox(page, [album(1, 'Tin Weather')]);
  const from = (message: Message, sender: string) => ({ ...message, payload: { ...(message.payload as object), sender_username: sender } });
  arrive(from(album(2, long), 'Maximiliana Featherstonehaugh-Cholmondeley of the Upper Orchard'));
  const lines = page.getByTestId('live-notification-toast').locator('p');
  await expect(lines).toHaveCount(2);
  const rows = (line: Locator) => line.evaluate((el) => {
    const height = parseFloat(getComputedStyle(el).lineHeight);
    return { shown: Math.round(el.clientHeight / height), said: Math.round(el.scrollHeight / height) };
  });
  const [sentence, music] = [await rows(lines.nth(0)), await rows(lines.nth(1))];
  expect(sentence.said).toBeGreaterThan(2);
  expect(sentence.shown).toBe(sentence.said);
  expect(music.shown).toBe(3);
  expect(music.said).toBeGreaterThan(3);

  await bell.click();
  await atRest(drawer);
  const row = (title: string) => drawer.getByRole('listitem').filter({ hasText: title });
  const title = row(long).getByText(long, { exact: true });
  expect((await rows(title)).shown).toBeGreaterThan(2);
  expect(await title.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  expect((await box(row(long))).height).toBeGreaterThan(87);
  expect((await box(row('Tin Weather'))).height).toBe(87);
});

test('a new message waits above a list that was scrolled', async ({ page }) => {
  const { arrive, bell, drawer } = await withInbox(page, Array.from({ length: 30 }, (_, nth) => album(30 - nth, `Album ${30 - nth}`)));
  await bell.click();
  arrive(album(31, 'Moth Lantern'));
  await expect(drawer.getByRole('listitem').first()).toContainText('Moth Lantern');

  const row = drawer.getByText('Album 22', { exact: true });
  await drawer.getByRole('listitem').nth(8).evaluate((item) => { item.closest('.overflow-y-auto')!.scrollTop = 400; });
  await page.waitForTimeout(200);
  const before = await box(row);
  arrive(album(32, 'Salt Radio'));
  await expect(bell).toHaveAccessibleName(/\b32\b/);
  expect(await box(row)).toEqual(before);
});

for (const locale of ['de', 'ru', 'es', 'fr', 'en']) {
  test.describe(`the card for new messages in ${locale}`, () => {
    test.use({ locale, viewport: { width: 320, height: 640 } });

    test('is as high as its words', async ({ page }) => {
      const { arrive } = await withInbox(page, []);
      const card = page.getByTestId('live-notification-toast');
      const uncut = () => card.locator('p').evaluateAll((lines) => lines.map((line) => line.scrollHeight <= line.clientHeight && line.scrollWidth <= line.clientWidth));
      arrive(album(2, 'Moth Lantern'));
      await expect(card).toContainText('Moth Lantern');
      expect(await uncut()).toEqual([true, true]);
      const open = card.getByRole('button', { name: texts(locale)['notifications.view']!, exact: true });
      expect(await box(open)).toMatchObject({ width: 44, height: 44 });
      expect(await box(open.locator('span').first())).toMatchObject({ width: 32, height: 32 });
      arrive(album(3, 'Salt Radio'));
      await expect(card).toContainText(texts(locale)['notifications.toast.ready_to_preview']!);
      expect(await uncut()).toEqual([true, true]);
      const around = await box(card);
      expect([around.x, around.width]).toEqual([16, 288]);
    });
  });
}

for (const [locale, width, shows] of [['de', 320, 'a sign'], ['de', 390, 'a sign'], ['ru', 390, 'its words'], ['en', 320, 'its words']] as const) {
  test.describe(`what failed in ${locale} at ${width}`, () => {
    test.use({ locale, viewport: { width, height: 640 } });

    test(`shows ${shows} and a round Retry beside the title`, async ({ page }) => {
      const say = texts(locale);
      const { server, bell } = await withInbox(page, [album(2, 'Night Garden'), album(1, 'Tin Weather')]);
      server.read = 'fail';
      await bell.click();
      const drawer = page.getByRole('dialog', { name: say['notifications.title']!, exact: true });
      const header = drawer.locator('div', { has: page.getByRole('heading') }).first();
      const [title, close] = [header.getByRole('heading'), header.getByRole('button', { name: say['notifications.close_aria']!, exact: true })];
      await expect(close).toBeFocused();
      await atRest(drawer);
      const before = [await box(title), await box(close)];
      await header.getByRole('button', { name: say['notifications.mark_all_read']!, exact: true }).click();
      const retry = header.getByRole('button', { name: say['modal.retry']!, exact: true });
      await expect(retry).toBeVisible();
      const failed = say['notifications.mark_all_failed']!;
      const sign = header.getByRole('img', { name: failed, exact: true });
      const words = header.locator('.text-beet-gold', { hasText: failed });
      await expect(shows === 'a sign' ? sign : words).toBeVisible();
      await expect(shows === 'a sign' ? words : sign).toHaveCount(0);

      expect([await box(title), await box(close)]).toEqual(before);
      const [at, said] = [await box(retry), await box(shows === 'a sign' ? sign : words)];
      expect(said.x).toBeGreaterThanOrEqual(before[0]!.x + before[0]!.width + 12);
      expect(at.x - said.x - said.width).toBeGreaterThanOrEqual(12);
      expect(at.x + at.width).toBeLessThanOrEqual(before[1]!.x + 0.5);
      expect((await box(header)).height).toBe(68);
      expect(await header.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);

      // The finger has 44 px, 12 more than the circle shows.
      await page.waitForTimeout(600);
      await page.mouse.click(at.x + at.width - 43, at.y + 1);
      await expect.poll(() => server.writes.length).toBe(2);
    });
  });
}
