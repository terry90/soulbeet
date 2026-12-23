// The Tracks section of the Library while its songs are on their way. The songs are answered here,
// so every request can be held back, fail or come late.

import { type BrowserContext, expect, type Page, type Route, test } from '@playwright/test';
import { freshSession, loginViaApi, type TestUser } from '../helpers/app.js';

type Query = { query: string | null; sort: string; ascending: boolean; offset: number; limit: number };
type Song = { id: string; title: string; artist: string; album: string };
type Request = { query: Query; answer: (songs: Song[], total?: number) => Promise<void>; fail: () => Promise<void> };

const songs: Song[] = [
  ['kiln', 'Kiln Weather', 'Marrow Choir', 'Copper Season'],
  ['moth', 'Moth Lantern', 'Hollow Pines', 'Night Garden'],
  ['salt', 'Saltwater Hymn', 'Tidal Glass', 'Low Water'],
  ['wren', 'Wren Electric', 'Mira Vale', 'Glasshouse'],
].map(([id, title, artist, album]) => ({ id: id!, title: title!, artist: artist!, album: album! }));
const many = (from: number, to: number): Song[] =>
  Array.from({ length: to - from }, (_, n) => ({ ...songs[(from + n) % 4]!, id: `song-${from + n}`, title: `Song ${from + n}` }));

/** A music server that knows every song of these tests by its id. */
async function connectNavidrome(page: Page): Promise<void> {
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    await route.fulfill({ json: { ...((await response.json()) as object), navidrome } });
  });
  await page.route('http://navidrome.invalid/rest/getSong*', (route) => {
    const id = new URL(route.request().url()).searchParams.get('id')!;
    const song = { ...songs[0]!, id, title: `Song ${id.replace('song-', '')}`, duration: 200 };
    return route.fulfill({
      headers: { 'access-control-allow-origin': '*' },
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', song } },
    });
  });
}

/** Opens the Tracks section. Each request waits in the returned list until a test answers it. */
async function openTracks(
  context: BrowserContext,
  page: Page,
): Promise<{ next: () => Promise<Request>; user: TestUser; waiting: Request[] }> {
  const waiting: Request[] = [];
  await connectNavidrome(page);
  await page.route('**/api/navidrome/library-songs', (route: Route) => {
    const { query } = route.request().postDataJSON() as { query: Query };
    waiting.push({
      query,
      answer: (page, total = page.length) =>
        route.fulfill({
          json: {
            songs: page.map((song) => ({ ...song, starred: false, duration: 200 })),
            total,
            offset: query.offset,
            limit: query.limit,
          },
        }),
      fail: () => route.fulfill({ status: 503, json: { message: 'no answer', code: 503, details: null } }),
    });
  });
  const { user } = await freshSession(context, page, 'songs');
  await page.goto('/library?tab=tracks');
  const next = async () => {
    await expect.poll(() => waiting.length).toBeGreaterThan(0);
    return waiting.shift()!;
  };
  return { next, user, waiting };
}

const field = (page: Page) => page.getByRole('main').getByRole('searchbox');
const button = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name, exact: true });
const line = (page: Page) => page.locator('[data-list-status]');
const player = (page: Page) => page.getByLabel('Audio player');
const nothingPlays = (page: Page) => expect(player(page)).not.toContainText(/Weather|Lantern|Hymn|Electric|Song \d/);

/** Sends an answer nobody waits for any more, and gives the page the time to take it by mistake. */
async function late(page: Page, answer: () => Promise<void>): Promise<void> {
  const arrived = page.waitForResponse('**/api/navidrome/library-songs');
  await answer();
  await (await arrived).finished();
  await page.waitForTimeout(300);
}

test('songs of the search before play nothing until the answer is there', async ({ context, page }) => {
  const { next } = await openTracks(context, page);
  await (await next()).answer(songs);
  await expect(page.getByRole('main')).toContainText('4 tracks');
  const first = page.getByRole('main').getByRole('listitem').first();
  const top = (await first.boundingBox())!.y;

  // Before the pause in typing has even sent a request.
  await field(page).pressSequentially('adagio', { delay: 5 });
  await expect(button(page, 'Play All')).toHaveAttribute('aria-disabled', 'true');
  await button(page, 'Play All').click({ force: true });
  await button(page, 'Shuffle').focus();
  await page.keyboard.press('Enter');
  const search = await next();
  expect(search.query.query).toBe('adagio');
  await expect(line(page)).toContainText('Searching for “adagio”…');
  await button(page, 'Play All').click({ force: true });
  await first.getByText('Kiln Weather').click({ force: true });
  await nothingPlays(page);
  expect((await first.boundingBox())!.y).toBe(top);

  await search.answer([]);
  await expect(line(page)).toContainText('0 matching tracks');
  await expect(button(page, 'Play All')).toHaveAttribute('aria-disabled', 'true');
  await field(page).press('Escape');
  await expect(field(page)).toHaveValue('');
  await expect(field(page)).toBeFocused();
  await (await next()).answer(songs);
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(4);
  await nothingPlays(page);
  await button(page, 'Play All').click();
  await expect(player(page)).toContainText('Kiln Weather');
});

test('a slow answer never replaces the one asked for after it', async ({ context, page }) => {
  const { next } = await openTracks(context, page);
  await (await next()).answer(songs);
  await field(page).fill('moth');
  await field(page).press('Enter');
  const slow = await next();
  await field(page).fill('wren');
  await field(page).press('Enter');
  await (await next()).answer([songs[3]!]);
  await expect(line(page)).toContainText('1 matching track');
  await late(page, () => slow.answer([songs[1]!]));
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(1);
  await expect(page.getByRole('main').getByRole('listitem')).toContainText('Wren Electric');

  // Back to a search that is shown already, before the new one has an answer.
  await field(page).fill('moth');
  await field(page).press('Enter');
  const dropped = await next();
  await field(page).fill('wren');
  await expect(button(page, 'Play All')).not.toHaveAttribute('aria-disabled', 'true');
  await late(page, () => dropped.answer([songs[1]!]));
  await expect(page.getByRole('main').getByRole('listitem')).toContainText('Wren Electric');
});

test('a failed search and a failed refresh keep the songs and say which they are', async ({ context, page }) => {
  const { next } = await openTracks(context, page);
  await (await next()).answer(songs);
  await field(page).fill('adagio');
  await (await next()).fail();
  await expect(line(page)).toContainText("Couldn't search for “adagio”");
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(4);
  await expect(button(page, 'Shuffle')).toHaveAttribute('aria-disabled', 'true');
  // Retry is the only way to ask again while it stands there, and clearing stays in the field.
  await expect(button(page, 'Refresh')).toHaveCount(0);
  await expect(line(page).getByRole('button')).toHaveCount(1);
  await line(page).getByRole('button', { name: 'Retry' }).click();
  await expect(line(page)).toBeFocused();
  await expect(button(page, 'Refresh')).toHaveAttribute('aria-disabled', 'true');
  await (await next()).fail();
  // The whole list is still there and needs no answer.
  await button(page, 'Clear track filter').click();
  await expect(line(page)).toContainText('4 tracks');
  await expect(button(page, 'Shuffle')).not.toHaveAttribute('aria-disabled', 'true');

  await button(page, 'Refresh').focus();
  await page.keyboard.press('Enter');
  await (await next()).fail();
  await expect(line(page)).toContainText("Couldn't refresh. Last updated ");
  await expect(line(page)).toBeFocused();
  await expect(button(page, 'Shuffle')).not.toHaveAttribute('aria-disabled', 'true');
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(4);
});

test('the rest of a long list loads once and can be tried again', async ({ context, page }) => {
  const { next } = await openTracks(context, page);
  await (await next()).answer(many(0, 100), 121);
  await button(page, 'Load More Tracks (100 of 121)').click();
  await (await next()).fail();
  await expect(line(page)).toContainText('121 tracks');
  await button(page, 'Retry').focus();
  await page.keyboard.press('Enter');
  const again = await next();
  expect(again.query.offset).toBe(100);
  const main = page.getByRole('main');
  const scrolled = await main.evaluate((element) => element.scrollTop);
  // One song moved over the edge of the page in the meantime.
  await again.answer(many(99, 121), 121);
  await expect(main.getByRole('listitem')).toHaveCount(121);
  await expect(button(page, 'Retry')).toHaveCount(0);
  // The button is gone, so the keyboard goes on at the first song it brought.
  await expect(main.getByRole('listitem').nth(100).locator(':focus')).toHaveCount(1);
  expect(await main.evaluate((element) => element.scrollTop)).toBe(scrolled);
});

test('more songs wait for a refresh and come right after it', async ({ context, page }) => {
  const { next } = await openTracks(context, page);
  await (await next()).answer(many(0, 100), 121);
  await button(page, 'Refresh').click();
  const refresh = await next();
  await button(page, 'Load More Tracks (100 of 121)').click();
  await expect(button(page, 'Loading more...')).toHaveAttribute('aria-busy', 'true');
  await refresh.answer(many(0, 100), 121);
  const more = await next();
  expect(more.query.offset).toBe(100);
  await more.answer(many(100, 121), 121);
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(121);
});

for (const width of [1280, 390]) {
  const scrollTo = (page: Page, top: number) => page.getByRole('main').evaluate((main, to) => main.scrollTo(0, to), top);
  const scrolled = (page: Page) => page.getByRole('main').evaluate((main) => main.scrollTop);

  test(`a refresh that fails leaves the page where it was scrolled to, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    const { next } = await openTracks(context, page);
    await (await next()).answer(many(0, 100));
    await button(page, 'Refresh').click();
    const refresh = await next();
    await scrollTo(page, 2500);
    await refresh.fail();
    await expect(line(page)).toBeFocused();
    await expect(line(page)).toContainText("Couldn't refresh.");
    expect(await scrolled(page)).toBe(2500);
  });

  test(`a last page without songs leaves the page where it was scrolled to, ${width} wide`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    const { next } = await openTracks(context, page);
    await (await next()).answer(many(0, 100), 121);
    await button(page, 'Load More Tracks (100 of 121)').click();
    const more = await next();
    await scrollTo(page, 2500);
    await more.answer([], 100);
    // The line above the list is far away, so the keyboard goes on at the last song.
    await expect(page.getByRole('main').getByRole('listitem').last().getByRole('button').first()).toBeFocused();
    await expect(page.getByRole('main').getByRole('button', { name: /^Load/ })).toHaveCount(0);
    expect(await scrolled(page)).toBe(2500);
  });
}

test('the keyboard stays in the list when a first load works at last', async ({ context, page }) => {
  const { next } = await openTracks(context, page);
  await (await next()).fail();
  await button(page, 'Retry').focus();
  await page.keyboard.press('Enter');
  await (await next()).answer(songs);
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(4);
  await expect(line(page)).toBeFocused();
});

test('a late Play All never replaces a song started after it on another device', async ({ baseURL, browser, context, page }) => {
  const { next, user, waiting } = await openTracks(context, page);
  await (await next()).answer(many(0, 100), 300);
  const kitchen = await browser.newContext({ baseURL: baseURL! });
  const there = await kitchen.newPage();
  await connectNavidrome(there);
  await loginViaApi(kitchen, user);
  await there.goto('/');
  try {
    await page.getByRole('button', { name: 'Devices', exact: true }).click();
    const devices = page.getByRole('dialog', { name: 'Devices' });
    const other = devices.getByRole('button', { name: /Nothing playing$/ });
    await expect(other).toBeVisible();
    // A press right after the other device appeared does not count.
    await page.waitForTimeout(600);
    await other.click();
    await expect(devices.getByText('You control it from here').filter({ visible: true })).toBeVisible();
    await page.keyboard.press('Escape');

    await button(page, 'Play All').click();
    const collecting = await next();
    expect(collecting.query).toMatchObject({ offset: 0, limit: 200 });
    await expect(button(page, 'Play All')).toHaveAttribute('aria-busy', 'true');
    await page.getByRole('main').getByText('Song 3', { exact: true }).click();
    await expect(player(there)).toContainText('Song 3');
    await expect(button(page, 'Play All')).not.toHaveAttribute('aria-busy', 'true');
    await late(page, () => collecting.answer(many(0, 200), 300));
    expect(waiting, 'nobody asks for the rest').toHaveLength(0);
    await expect(player(there)).toContainText('Song 3');
    await expect(player(page)).toContainText('Song 3');

    // Nothing was started after this one.
    await button(page, 'Play All').click();
    await (await next()).answer(many(0, 200), 300);
    await (await next()).answer(many(200, 300), 300);
    await expect(player(there)).toContainText('Song 0');
  } finally {
    await kitchen.close();
  }
});
