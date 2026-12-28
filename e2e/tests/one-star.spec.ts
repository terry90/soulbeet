// One star, for which a rating sync may delete the file: the switch, the line in Stats and the five
// seconds in which it can be taken back. The songs are answered here, so no file is ever at stake.

import { type BrowserContext, expect, type Locator, type Page, type Route, test } from '@playwright/test';
import { answerSilence } from '../helpers/discover.js';
import {
  freshSession, loginViaUi, openLibraryTab, openSettings, untilDeletionCanBeTurnedOn, updateSettings,
} from '../helpers/app.js';

const songs = [
  { id: 'moth', title: 'Moth Lantern', artist: 'Hollow Pines', album: 'Night Garden', rating: 4 },
  { id: 'kiln', title: 'Kiln Weather', artist: 'Marrow Choir', album: 'Copper Season', rating: 3 },
];
const stats = {
  total_tracks: 2, rated_tracks: 2, unrated_tracks: 0, average_rating: 3.5, rating_distribution: [0, 0, 1, 1, 0],
  total_albums: 2, total_artists: 2, genres: [['Folk', 2]], total_plays: 12, total_duration_secs: 400,
  top_played_artists: Array.from({ length: 10 }, (_, n) => [`Artist ${n}`, 20 - n]),
  top_played_tracks: Array.from({ length: 10 }, (_, n) => ({
    song_id: `t${n}`, title: `Song ${n}`, artist: 'Hollow Pines', album: 'Night Garden', play_count: 20 - n, rating: null,
  })),
};

type Ratings = { song_id: string; rating: number }[];

/** A library of two songs. Everything the page rates or saves is listed. */
async function open(context: BrowserContext, page: Page, deletes: boolean) {
  const rated: Ratings = [];
  const saved: unknown[] = [];
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    return route.fulfill({ response, json: { ...(await response.json()), navidrome_status: 'Connected' } });
  });
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    return route.fulfill({ response, json: { ...(await response.json()), navidrome } });
  });
  await page.route('**/api/navidrome/library-stats', (route) => route.fulfill({ json: stats }));
  await page.route('**/api/navidrome/library-songs', (route) => route.fulfill({
    json: { songs: songs.map((song) => ({ ...song, user_rating: song.rating, starred: false, duration: 200 })), total: 2, offset: 0, limit: 50 },
  }));
  await page.route('**/api/curation/rate', (route) => {
    const { req } = route.request().postDataJSON() as { req: Ratings[number] };
    rated.push({ song_id: req.song_id, rating: req.rating });
    return route.fulfill({ json: {
      song_id: req.song_id, action: 'rated', promoted_discovery: false, starred: false, rating: req.rating,
      deleted_from_disk: false, archival_upgrade_queued: false, message: '',
    } });
  });
  page.on('request', (request) => {
    if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/settings') saved.push(request.postDataJSON());
  });
  // The player shows the stars of a song only once it can be heard.
  await page.route('**/rest/stream*', answerSilence);
  await page.route('**/rest/getSong*', (route) => {
    const song = songs.find(({ id }) => id === new URL(route.request().url()).searchParams.get('id'))!;
    const userRating = rated.findLast(({ song_id }) => song_id === song.id)?.rating ?? song.rating;
    return route.fulfill({
      headers: { 'access-control-allow-origin': '*' },
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', song: { id: song.id, title: song.title, userRating } } },
    });
  });
  const { user } = await freshSession(context, page, 'one-star');
  await updateSettings(context, { auto_delete_enabled: deletes });
  return { rated, saved, user };
}

const switches = (page: Page) => page.getByRole('switch', { name: 'Delete library songs I rate one star' });
const player = (page: Page) => page.getByLabel('Audio player');
const notice = (page: Page) => page.locator('[data-undo]');
// The place of the last notice stays for a moment, unseen and unheard, with its words.
const warning = (page: Page) => page.getByRole('paragraph').filter({ hasText: /^One star for/ });
const deletionIs = (page: Page, state: string | RegExp) =>
  page.getByRole('main').getByRole('status').filter({ hasText: state });
/** The stars that the player shows for its song. */
const stars = (page: Page, rating: number) =>
  player(page).getByRole('button', { name: `Rated ${rating} out of 5 stars` }).filter({ visible: true });

/** Plays both songs, the first one now. */
async function play(page: Page) {
  await page.goto('/library?tab=tracks');
  await page.getByRole('main').getByRole('button', { name: 'Play All', exact: true }).click();
  await expect(player(page)).toContainText('Moth Lantern');
}

test('one star can be taken back for five seconds and nothing is sent', async ({ context, page }) => {
  const { rated } = await open(context, page, true);
  await play(page);
  const before = await page.getByRole('main').boundingBox();
  await page.keyboard.press('1');
  await expect(warning(page)).toHaveText('One star for Moth Lantern. Its file may be deleted at sync.');
  expect(await page.getByRole('main').boundingBox()).toEqual(before);
  await page.waitForTimeout(3_500);
  expect(rated).toEqual([]);
  await notice(page).click();
  await expect(notice(page)).toHaveCount(0);
  await page.waitForTimeout(5_500);
  expect(rated).toEqual([]);
});

test('after five seconds one rating is sent, and a newer one replaces it', async ({ context, page }) => {
  const { rated } = await open(context, page, true);
  await play(page);
  await page.keyboard.press('1');
  await page.keyboard.press('1');
  await expect(notice(page)).toHaveCount(1);
  await expect(notice(page)).toHaveCount(0, { timeout: 7_000 });
  await expect.poll(() => rated).toEqual([{ song_id: 'moth', rating: 1 }]);
  await expect(page.getByText('Couldn’t rate')).toHaveCount(0);

  await page.keyboard.press('4');
  await expect.poll(() => rated.length).toBe(2);
  await page.keyboard.press('1');
  await expect(warning(page)).toBeVisible();
  await page.keyboard.press('3');
  await expect(notice(page)).toHaveCount(0);
  await page.waitForTimeout(5_500);
  expect(rated.map(({ rating }) => rating)).toEqual([1, 4, 3]);
});

test('two songs keep their own five seconds in one notice', async ({ context, page }) => {
  const { rated } = await open(context, page, true);
  await play(page);
  await page.keyboard.press('1');
  await expect(warning(page)).toContainText('Moth Lantern');
  await page.waitForTimeout(2_000);
  await page.keyboard.press('Shift+ArrowRight');
  await expect(player(page)).toContainText('Kiln Weather');
  await page.keyboard.press('1');
  await expect(warning(page)).toContainText('Kiln Weather');
  await expect(notice(page)).toHaveCount(1);
  await expect.poll(() => rated).toEqual([{ song_id: 'moth', rating: 1 }]);
  await notice(page).click();
  await page.waitForTimeout(5_500);
  expect(rated).toEqual([{ song_id: 'moth', rating: 1 }]);
});

test('while one-star deletion is off one star is sent at once', async ({ context, page }) => {
  const { rated } = await open(context, page, false);
  await play(page);
  await page.keyboard.press('1');
  await expect.poll(() => rated).toEqual([{ song_id: 'moth', rating: 1 }]);
  await expect(notice(page)).toHaveCount(0);
});

test('a page that cannot know the setting warns, and does not call it off', async ({ context, page }) => {
  const { rated } = await open(context, page, false);
  let answers = false;
  await page.route('**/api/settings', (route) => (answers ? route.fallback() : route.fulfill({ status: 503 })));
  await play(page);
  await page.keyboard.press('1');
  await expect(warning(page)).toHaveText('One star for Moth Lantern. Its file may be deleted if one-star deletion is on.');
  await notice(page).click();

  await page.goto('/library?tab=stats');
  await expect(page.getByText('Couldn’t check deletion settings')).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText('One-star deletion is off').filter({ visible: true })).toHaveCount(0);
  answers = true;
  await page.getByRole('main').getByRole('button', { name: 'Retry' }).click();
  await expect(page.getByRole('main').getByRole('status').filter({ hasText: 'One-star deletion is off' })).toBeVisible();
  expect(rated).toEqual([]);
});

test('a rating that finds no connection goes back, and one is sent when there is one again', async ({ context, page }) => {
  const { rated } = await open(context, page, true);
  await play(page);
  let tried = 0;
  const offline = (route: Route) => {
    tried += 1;
    return route.abort('internetdisconnected');
  };
  await page.route('**/api/curation/rate', offline);
  await page.keyboard.press('1');
  await expect(warning(page)).toBeVisible();
  expect(tried).toBe(0);
  // The song says that it still has its four stars.
  await expect(page.getByText('Couldn’t rate “Moth Lantern”')).toBeVisible({ timeout: 8_000 });
  await expect(stars(page, 4)).toBeVisible();
  expect(tried).toBe(1);

  await page.keyboard.press('1');
  await expect(warning(page)).toBeVisible();
  await page.unroute('**/api/curation/rate', offline);
  await expect.poll(() => rated, { timeout: 8_000 }).toEqual([{ song_id: 'moth', rating: 1 }]);
  await page.waitForTimeout(5_500);
  expect(rated).toHaveLength(1);
  expect(tried).toBe(1);
});

test('a rating that was stored is not called refused when its answer is lost', async ({ context, page }) => {
  const { rated } = await open(context, page, true);
  await page.route('**/api/curation/rate', (route) => {
    const { req } = route.request().postDataJSON() as { req: Ratings[number] };
    rated.push({ song_id: req.song_id, rating: req.rating });
    return route.fulfill({ status: 502 });
  });
  await play(page);
  await page.keyboard.press('1');
  await expect.poll(() => rated, { timeout: 8_000 }).toEqual([{ song_id: 'moth', rating: 1 }]);
  await page.waitForTimeout(1_500);
  await expect(page.getByText('Couldn’t rate')).toHaveCount(0);
  await expect(stars(page, 1)).toBeVisible();
  expect(rated).toHaveLength(1);
});

test('the same star again takes it back, and a double press does not', async ({ context, page }) => {
  const { rated } = await open(context, page, true);
  await play(page);
  await page.keyboard.press('1');
  await page.keyboard.press('1');
  await expect(notice(page)).toHaveCount(1);
  await expect(stars(page, 1)).toBeVisible();
  await page.waitForTimeout(700);
  await page.keyboard.press('1');
  await expect(notice(page)).toHaveCount(0);
  await expect(stars(page, 4)).toBeVisible();
  await page.waitForTimeout(5_500);
  expect(rated).toEqual([]);
});

test('without the line that tells about changes a star still waits, and the setting shows what was read', async ({ context, page }) => {
  await page.routeWebSocket('**/api/downloads/updates**', (socket) => socket.close());
  const { rated } = await open(context, page, false);
  await play(page);
  await page.keyboard.press('1');
  await expect(warning(page)).toHaveText('One star for Moth Lantern. Its file may be deleted if one-star deletion is on.');
  await notice(page).click();
  expect(rated).toEqual([]);

  const stats = page.getByRole('tab', { name: 'Stats' });
  await stats.click();
  await expect(deletionIs(page, 'One-star deletion is off')).toBeVisible({ timeout: 30_000 });
  // Turned on somewhere else, of which this page hears nothing.
  await updateSettings(context, { auto_delete_enabled: true });
  await page.getByRole('tab', { name: 'Tracks' }).click();
  await stats.click();
  await expect(deletionIs(page, 'One-star deletion is on')).toBeVisible({ timeout: 30_000 });
  await updateSettings(context, { auto_delete_enabled: false });
  await page.getByRole('main').getByRole('button', { name: 'Manage' }).click();
  const row = page.locator('#one-star-deletion-switch');
  await expect(row).toBeFocused();
  await expect(row).toHaveAttribute('aria-checked', 'false');
  await page.waitForTimeout(700);
  await row.click();
  await expect(row).toHaveAttribute('aria-checked', 'true');
  await expect(row).toBeEnabled();
  await page.waitForTimeout(700);
  await row.click();
  await expect(row).toHaveAttribute('aria-checked', 'false');

  // Only a read that failed leaves it open. Then it is no switch, but it keeps the focus.
  await page.route('**/api/settings', (route) => (route.request().method() === 'GET' ? route.abort() : route.continue()));
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  const alert = page.getByRole('main').getByRole('alert').filter({ hasText: 'Couldn’t check deletion settings' });
  await expect(alert).toBeVisible();
  await expect(row).toBeFocused();
  await expect(row).not.toHaveAttribute('aria-checked');
  await expect(row).toHaveAttribute('aria-disabled', 'true');
  await page.unroute('**/api/settings');
  await page.getByRole('main').getByRole('button', { name: 'Retry' }).click();
  await expect(row).toHaveAttribute('aria-checked', 'false');
});

test('signing out forgets what was not sent, also for the one who signs in again', async ({ context, page }) => {
  const { rated, user } = await open(context, page, true);
  await play(page);
  await page.keyboard.press('1');
  await expect(notice(page)).toBeVisible();
  await page.getByRole('button', { name: 'Sign out', exact: true }).first().click();
  await expect(player(page)).toHaveCount(0);
  await loginViaUi(page, user);
  await page.waitForTimeout(5_500);
  await expect(notice(page)).toHaveCount(0);
  expect(rated).toEqual([]);
});

test('a page that is closed sends the one star that waits', async ({ context, page }) => {
  await page.addInitScript(() => {
    const send = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (url, body) => {
      if (String(url).includes('/api/curation/rate?')) sessionStorage.setItem('sent', String(Number(sessionStorage.getItem('sent')) + 1));
      return String(url).includes('/api/curation/rate?') || send(url, body);
    };
  });
  const { rated } = await open(context, page, true);
  await play(page);
  await page.keyboard.press('1');
  await expect(notice(page)).toBeVisible();
  await page.goto('/settings');
  expect(await page.evaluate(() => sessionStorage.getItem('sent'))).toBe('1');
  await page.waitForTimeout(5_500);
  expect(rated).toEqual([]);
});

test('Manage leads to the switch without a change, and Back to the same place', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 700 });
  const { saved } = await open(context, page, true);
  saved.length = 0;
  await page.goto('/library?tab=stats');
  const main = page.getByRole('main');
  const manage = main.getByRole('button', { name: 'Manage' });
  await expect(main.getByRole('status').filter({ hasText: 'One-star deletion is on' })).toBeVisible({ timeout: 30_000 });
  await manage.scrollIntoViewIfNeeded();
  const top = await main.evaluate((el) => el.scrollTop);
  await manage.click();

  await expect(switches(page)).toBeFocused();
  await expect(switches(page)).toBeChecked();
  // In the middle, as far as the page is long enough for it.
  await expect.poll(async () => {
    const [row, pane] = [await switches(page).boundingBox(), await main.boundingBox()];
    return row!.y > pane!.y + 60 && row!.y + row!.height < pane!.y + pane!.height - 60;
  }).toBe(true);
  expect(saved).toEqual([]);

  await page.goBack();
  await expect(manage).toBeVisible();
  await expect.poll(() => main.evaluate((el) => el.scrollTop)).toBe(top);
});

test('a refused change shows what is saved, says so in its place and can be tried again', async ({ context, page }) => {
  const { saved } = await open(context, page, false);
  saved.length = 0;
  await openSettings(page);
  await openLibraryTab(page);
  const row = switches(page);
  await expect(row).not.toBeChecked();
  await row.evaluate((el) => el.scrollIntoView({ block: 'center' }));
  await expect(row).toHaveAccessibleDescription(/Rating sync can permanently delete files.*A song stays while/);
  const place = async () => [await row.boundingBox(), await page.getByRole('heading', { name: 'Sharing and ratings' }).boundingBox()];
  const before = await place();

  let refuse: () => void = () => {};
  await page.route('**/api/settings', async (route) => {
    if (route.request().method() !== 'POST') return route.fallback();
    await new Promise<void>((resolve) => { refuse = resolve; });
    return route.fulfill({ status: 503 });
  });
  await untilDeletionCanBeTurnedOn(row);
  await row.click();
  const said = page.getByRole('status').filter({ hasText: 'Saving...' });
  await expect(said).toHaveCount(1);
  await expect(row).not.toBeChecked();
  await row.click();
  expect(await place()).toEqual(before);
  refuse();
  const alert = page.getByRole('alert').filter({ hasText: 'Couldn’t save.' });
  await expect(alert).toBeVisible();
  await expect(row).not.toBeChecked();
  expect(await place()).toEqual(before);
  expect(saved).toHaveLength(1);

  await page.unroute('**/api/settings');
  const retry = page.getByRole('button', { name: 'Retry' });
  await untilDeletionCanBeTurnedOn(retry);
  await retry.click();
  await expect(row).toBeChecked();
  await expect(alert).toHaveCount(0);
  expect(saved).toHaveLength(2);
  expect(saved[1]).toMatchObject({ update: { auto_delete_enabled: true } });
});

test('a change that was stored is not called refused when its answer is lost', async ({ context, page }) => {
  await open(context, page, false);
  await page.goto('/settings?tab=library');
  const row = switches(page);
  await expect(row).not.toBeChecked({ timeout: 30_000 });
  await page.route('**/api/settings', async (route) => {
    if (route.request().method() !== 'POST') return route.fallback();
    expect((await route.fetch()).ok()).toBe(true);
    return route.fulfill({ status: 502 });
  });
  await untilDeletionCanBeTurnedOn(row);
  await row.click();
  await expect(row).toBeChecked();
  await page.waitForTimeout(1_000);
  await expect(page.getByText('Couldn’t save.')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
});

test('a press on another switch while one is saved is sent after it', async ({ context, page }) => {
  const { saved } = await open(context, page, true);
  await page.goto('/settings?tab=library');
  const row = switches(page);
  await expect(row).toBeChecked({ timeout: 30_000 });
  await untilDeletionCanBeTurnedOn(row);
  saved.length = 0;
  let go: () => void = () => {};
  await page.route('**/api/settings', async (route) => {
    if (route.request().method() === 'POST' && saved.length === 1) await new Promise<void>((resolve) => { go = resolve; });
    return route.fallback();
  });
  await row.click();
  const shares = page.getByRole('switch', { name: /shared music/i });
  const accepts = await shares.isChecked();
  await shares.click();
  await page.waitForTimeout(300);
  expect(saved).toHaveLength(1);
  go();
  await expect(row).not.toBeChecked();
  await expect(shares).toBeChecked({ checked: !accepts });
  expect(saved).toMatchObject([{ update: { auto_delete_enabled: false } }, { update: { accept_shares: !accepts } }]);
});

/** Presses without waiting for the page to come to rest, as a listener does. */
async function pressAtOnce(page: Page, control: Locator, times = 1) {
  const box = (await control.boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2, { clickCount: times, delay: 30 });
}

test('only a press that was meant for the switch turns deletion on', async ({ context, page }) => {
  const { saved } = await open(context, page, false);
  saved.length = 0;
  await page.goto('/settings?tab=library');
  const row = switches(page);
  const nothing = async (why: string) => {
    await page.waitForTimeout(700);
    expect(saved, why).toEqual([]);
  };
  await expect(row).not.toBeChecked({ timeout: 30_000 });
  // Keep the heading and switch in view together. Clicking a clipped heading can scroll
  // the switch behind the player and send the immediate press to the wrong control.
  const ratings = page.getByRole('region', { name: 'Sharing and ratings' });
  const centerRatings = () => ratings.evaluate((el) => el.scrollIntoView({ block: 'center', behavior: 'instant' }));
  await centerRatings();
  await pressAtOnce(page, row);
  await nothing('the page has only just moved');
  await page.getByRole('heading', { name: 'Sharing and ratings' }).click();
  await pressAtOnce(page, row);
  await nothing('something else was pressed just before');
  await page.getByRole('heading', { name: 'Sharing and ratings' }).evaluate((el) => { el.style.paddingTop = '30px'; });
  await pressAtOnce(page, row);
  await nothing('what stands above it has changed');
  await page.getByRole('tab', { name: 'Discovery' }).click();
  await openLibraryTab(page);
  await row.evaluate((el: HTMLElement) => { el.focus(); el.click(); });
  await nothing('the page has only just opened');

  // A key held down counts once, and the second half of a double press does not take it back.
  await row.focus();
  for (let n = 0; n < 6; n += 1) await page.keyboard.down('Enter');
  await page.keyboard.up('Enter');
  await expect(row).toBeChecked();
  expect(saved).toHaveLength(1);
  await centerRatings();
  await untilDeletionCanBeTurnedOn(row);
  await page.getByRole('heading', { name: 'Sharing and ratings' }).click();
  await pressAtOnce(page, row, 2);
  await expect(row).not.toBeChecked();
  await page.waitForTimeout(700);
  expect(saved.map((body) => (body as { update: { auto_delete_enabled: boolean } }).update.auto_delete_enabled)).toEqual([true, false]);
  await pressAtOnce(page, row, 2);
  await expect(row).toBeChecked();
  await page.waitForTimeout(700);
  expect(saved).toHaveLength(3);
});

test('Retry of a refused change turns deletion on only once it has stood there', async ({ context, page }) => {
  const { saved } = await open(context, page, false);
  await page.goto('/settings?tab=library');
  const row = switches(page);
  await expect(row).not.toBeChecked({ timeout: 30_000 });
  await untilDeletionCanBeTurnedOn(row);
  saved.length = 0;
  const refuse = (route: Route) => (route.request().method() === 'POST' ? route.fulfill({ status: 503 }) : route.fallback());
  await page.route('**/api/settings', refuse);
  await row.click();
  const retry = page.getByRole('button', { name: 'Retry' });
  await expect(retry).toBeVisible();
  await pressAtOnce(page, retry);
  await page.waitForTimeout(700);
  expect(saved).toHaveLength(1);
  await page.unroute('**/api/settings', refuse);
  await pressAtOnce(page, retry, 2);
  await expect(row).toBeChecked();
  await page.waitForTimeout(700);
  expect(saved).toHaveLength(2);
  await expect(row).toBeChecked();
});

test.describe('on a phone', () => {
  test.use({ hasTouch: true, viewport: { width: 390, height: 844 } });

  test('a touch on the first star is held back too, over the page and without moving it', async ({ context, page }) => {
    const { rated } = await open(context, page, true);
    await page.goto('/library?tab=tracks');
    await page.getByRole('main').getByRole('button', { name: 'Play All', exact: true }).tap();
    await player(page).getByText('Moth Lantern').first().tap();
    const sheet = page.getByRole('dialog');
    const star = sheet.getByRole('radio').first();
    const place = await star.boundingBox();
    await star.tap();
    await expect(sheet.locator('[data-undo]')).toBeVisible();
    // Pressed, the star is smaller for a moment.
    await expect.poll(() => star.boundingBox()).toEqual(place);
    expect(rated).toEqual([]);
    await sheet.getByRole('button', { name: 'One-star deletion' }).tap();
    await expect(sheet).toHaveCount(0);
    await expect(switches(page)).toBeFocused();
    await notice(page).tap();
    await page.waitForTimeout(5_500);
    expect(rated).toEqual([]);
  });

  test('turning deletion off moves nothing, and a second press hits no other switch', async ({ context, page }) => {
    const { saved } = await open(context, page, true);
    await page.goto('/settings?tab=library');
    const row = switches(page);
    await expect(row).toBeChecked({ timeout: 30_000 });
    await expect(page.getByRole('heading', { name: 'Deletion checks' })).toBeVisible();
    await expect(page.getByText('No song with one star was kept.')).toBeVisible();
    await row.evaluate((el) => el.scrollIntoView({ block: 'center' }));
    await untilDeletionCanBeTurnedOn(row);
    saved.length = 0;
    const place = await row.boundingBox();
    await pressAtOnce(page, row);
    await expect(row).not.toBeChecked();
    await page.waitForTimeout(700);
    expect(await row.boundingBox()).toEqual(place);
    await pressAtOnce(page, row, 2);
    await page.waitForTimeout(700);
    for (const body of saved) expect(Object.keys((body as { update: object }).update)).toContain('auto_delete_enabled');
    expect(saved).toHaveLength(2);
  });
});

for (const { language, saving, failed, reason, again, all } of [
  { language: 'de', saving: 'Wird gespeichert', failed: 'Nicht gespeichert.', reason: 'Der Server ist nicht erreichbar.', again: 'Erneut versuchen', all: 'Alle abspielen' },
  { language: 'ru', saving: 'Сохран', failed: 'Не сохранено.', reason: 'Не удалось подключиться к серверу.', again: 'Повторить', all: 'Слушать все' },
]) {
  test.describe(`on the smallest phone in ${language}`, () => {
    test.use({ hasTouch: true, viewport: { width: 320, height: 640 }, locale: language });

    test('what became of a change stands in the row that was pressed and moves nothing', async ({ context, page, baseURL }) => {
      await context.addCookies([{ name: 'soulbeet_locale', value: language, url: baseURL! }]);
      await open(context, page, false);
      await page.goto('/settings?tab=library');
      const row = page.locator('#one-star-deletion-switch');
      await expect(row).not.toBeChecked({ timeout: 30_000 });
      await row.evaluate((el) => el.scrollIntoView({ block: 'center' }));
      const card = row.locator('xpath=ancestor::div[contains(@class, "bg-beet-crimson-surface")][1]');
      const place = async () => [await card.boundingBox(), await page.getByRole('switch').first().boundingBox()];
      const before = await place();
      let refuse: () => void = () => {};
      await page.route('**/api/settings', async (route) => {
        if (route.request().method() !== 'POST') return route.fallback();
        await new Promise<void>((resolve) => { refuse = resolve; });
        return route.fulfill({ status: 503 });
      });
      await untilDeletionCanBeTurnedOn(row);
      await row.tap();
      await expect(card.getByRole('status').filter({ hasText: saving })).toBeVisible();
      expect(await place()).toEqual(before);
      refuse();
      const reason = card.getByRole('alert').filter({ hasText: failed });
      await expect(reason).toBeInViewport({ ratio: 1 });
      expect(await place()).toEqual(before);
      // All of it is seen, and nothing lies on top of it or of the other switches.
      const inside = await reason.evaluate((el) => {
        const [text, box] = [el.getBoundingClientRect(), el.closest('.grid')!.getBoundingClientRect()];
        return text.top >= box.top - 1 && text.bottom <= box.bottom + 1 && text.right <= box.right + 1;
      });
      expect(inside).toBe(true);
      const covered = await page.getByRole('switch').evaluateAll((all) => all.filter((el) => {
        const { x, y, width, height } = el.getBoundingClientRect();
        const top = document.elementFromPoint(x + width / 2, y + height / 2);
        return top !== null && !el.contains(top) && y > 0 && y < innerHeight;
      }).length);
      expect(covered).toBe(0);
    });

    test('the link of the notice has the same room below as beside it', async ({ context, page, baseURL }) => {
      await context.addCookies([{ name: 'soulbeet_locale', value: language, url: baseURL! }]);
      await open(context, page, true);
      await page.goto('/library?tab=tracks');
      await page.getByRole('main').getByRole('button', { name: all, exact: true }).click();
      await page.getByLabel(/^(Audioplayer|Audio-Player|Аудиоплеер)$/).getByText('Moth Lantern').first().tap();
      await page.getByRole('dialog').getByRole('radio').first().tap();
      await expect(notice(page)).toBeVisible();
      await page.waitForTimeout(300);
      const room = await notice(page).evaluate((undo) => {
        const link = undo.previousElementSibling!;
        const card = undo.closest('.beet-undo-in')!;
        const [words, word] = [document.createRange(), document.createRange()];
        words.selectNodeContents(link);
        word.selectNodeContents(Array.from(link.querySelector('span')!.childNodes).find((node) => node.nodeType === Node.TEXT_NODE)!);
        const pen = document.createElement('canvas').getContext('2d')!;
        pen.font = getComputedStyle(link).font;
        const { fontBoundingBoxDescent, actualBoundingBoxDescent } = pen.measureText(word.toString());
        const lettersEnd = word.getBoundingClientRect().bottom - fontBoundingBoxDescent + actualBoundingBoxDescent;
        return {
          lines: word.getBoundingClientRect().top - words.getClientRects()[0]!.top > 9 ? 2 : 1,
          below: card.querySelector('.beet-countdown-rail')!.getBoundingClientRect().top - lettersEnd,
          beside: link.getBoundingClientRect().left - card.getBoundingClientRect().left - card.clientLeft,
        };
      });
      expect(room.lines).toBe(2);
      expect(Math.abs(room.below - room.beside), JSON.stringify(room)).toBeLessThanOrEqual(2);
    });

    test('a long reason under shared music needs no more lines than what stood there', async ({ context, page, baseURL }) => {
      await context.addCookies([{ name: 'soulbeet_locale', value: language, url: baseURL! }]);
      await open(context, page, false);
      await page.goto('/settings?tab=library');
      const words = page.locator('#accept-shares-description');
      const shares = page.locator('[aria-describedby="accept-shares-description"]');
      const below = page.locator('#external-ratings-description');
      await expect(shares).toBeEnabled({ timeout: 30_000 });
      await shares.evaluate((el) => el.scrollIntoView({ block: 'center' }));
      const place = async () => [await shares.boundingBox(), await words.boundingBox(), await below.boundingBox()];
      const before = await place();
      await page.route('**/api/settings', (route) => (route.request().method() === 'POST' ? route.abort() : route.fallback()));
      await shares.tap();
      const said = page.getByRole('alert').filter({ hasText: failed });
      await expect(said).toBeVisible();
      await page.waitForTimeout(300);
      expect(await place()).toEqual(before);
      const retry = page.getByRole('main').getByRole('button', { name: again });
      const room = before[1]!;
      for (const part of [said, retry]) {
        const box = (await part.boundingBox())!;
        expect(box.y).toBeGreaterThanOrEqual(room.y - 2);
        expect(box.y + box.height).toBeLessThanOrEqual(room.y + room.height + 2);
      }
      // The first sentence of the reason stays. The second, which says what to do, needs a line more.
      await expect(said).toContainText(reason);
    });
  });
}

for (const { language, checking, unknown, on } of [
  { language: 'en', checking: 'Checking one-star deletion…', unknown: 'Couldn’t check deletion settings', on: 'One-star deletion is on' },
  { language: 'de', checking: 'Löschen bei einem Stern wird geprüft…', unknown: 'Löscheinstellung ließ sich nicht prüfen', on: 'Löschen bei einem Stern ist an' },
  { language: 'es', checking: 'Comprobando el borrado por una estrella…', unknown: 'No se pudo comprobar el borrado', on: 'El borrado por una estrella está activado' },
]) {
  test.describe(`Stats on the smallest phone in ${language}`, () => {
    test.use({ viewport: { width: 320, height: 640 }, locale: language });

    test('nothing below the chart moves when the setting becomes known', async ({ context, page, baseURL }) => {
      await context.addCookies([{ name: 'soulbeet_locale', value: language, url: baseURL! }]);
      await open(context, page, true);
      let works = false;
      let fail: () => void = () => {};
      const failed = new Promise<void>((resolve) => { fail = resolve; });
      await page.route('**/api/settings', async (route) => {
        if (works) return route.fallback();
        await failed;
        return route.fulfill({ status: 503 });
      });
      await page.goto('/library?tab=stats');
      // Every sentence lies in the row in every state, only one of them is seen.
      const words = page.getByRole('main').getByRole('status').filter({ hasText: unknown });
      const row = words.locator('xpath=..');
      const seen = (sentence: string) => expect(words.getByText(sentence).filter({ visible: true }).first()).toBeVisible({ timeout: 30_000 });
      const height = async () => (await row.boundingBox())!.height;
      await seen(checking);
      const before = await height();
      fail();
      await seen(unknown);
      expect(await height()).toBe(before);
      works = true;
      await row.getByRole('button').click();
      await seen(on);
      expect(await height()).toBe(before);
    });
  });
}
