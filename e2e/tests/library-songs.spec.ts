// The Tracks section of the Library while its songs are on their way. The songs are answered here,
// so every request can be held back, fail or come late.

import { type BrowserContext, expect, type Page, type Route, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';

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

/** Opens the Tracks section. Each request waits in the returned list until a test answers it. */
async function openTracks(context: BrowserContext, page: Page): Promise<() => Promise<Request>> {
  const waiting: Request[] = [];
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    await route.fulfill({ json: { ...((await response.json()) as object), navidrome } });
  });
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
  await freshSession(context, page, 'songs');
  await page.goto('/library?tab=tracks');
  return async () => {
    await expect.poll(() => waiting.length).toBeGreaterThan(0);
    return waiting.shift()!;
  };
}

const field = (page: Page) => page.getByRole('main').getByRole('searchbox');
const button = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name, exact: true });
const line = (page: Page) => page.locator('[data-list-status]');
const nothingPlays = (page: Page) => expect(page.getByLabel('Audio player')).not.toContainText(/Weather|Lantern|Hymn|Electric|Song \d/);

test('songs of the search before play nothing until the answer is there', async ({ context, page }) => {
  const next = await openTracks(context, page);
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
  await expect(page.getByLabel('Audio player')).toContainText('Kiln Weather');
});

test('a slow answer never replaces the one asked for after it', async ({ context, page }) => {
  const next = await openTracks(context, page);
  await (await next()).answer(songs);
  await field(page).fill('moth');
  await field(page).press('Enter');
  const slow = await next();
  await field(page).fill('wren');
  await field(page).press('Enter');
  await (await next()).answer([songs[3]!]);
  await expect(line(page)).toContainText('1 matching track');
  await slow.answer([songs[1]!]);
  await page.waitForLoadState('networkidle');
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(1);
  await expect(page.getByRole('main').getByRole('listitem')).toContainText('Wren Electric');

  // Back to a search that is shown already, before the new one has an answer.
  await field(page).fill('moth');
  await field(page).press('Enter');
  const dropped = await next();
  await field(page).fill('wren');
  await expect(button(page, 'Play All')).not.toHaveAttribute('aria-disabled', 'true');
  await dropped.answer([songs[1]!]);
  await expect(page.getByRole('main').getByRole('listitem')).toContainText('Wren Electric');
});

test('a failed search and a failed refresh keep the songs and say which they are', async ({ context, page }) => {
  const next = await openTracks(context, page);
  await (await next()).answer(songs);
  await field(page).fill('adagio');
  await (await next()).fail();
  await expect(line(page)).toContainText("Couldn't search for “adagio”");
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(4);
  await expect(button(page, 'Shuffle')).toHaveAttribute('aria-disabled', 'true');
  await line(page).getByRole('button', { name: 'Retry' }).click();
  await expect(line(page)).toBeFocused();
  await (await next()).fail();
  // The whole list is still there and needs no answer.
  await line(page).getByRole('button', { name: 'Clear filter' }).click();
  await expect(line(page)).toContainText('4 tracks');
  await expect(button(page, 'Shuffle')).not.toHaveAttribute('aria-disabled', 'true');

  await field(page).press('Enter');
  await (await next()).fail();
  await expect(line(page)).toContainText("Couldn't refresh. Last updated ");
  await expect(button(page, 'Shuffle')).not.toHaveAttribute('aria-disabled', 'true');
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(4);
});

test('the rest of a long list loads once and can be tried again', async ({ context, page }) => {
  const next = await openTracks(context, page);
  await (await next()).answer(many(0, 100), 121);
  await button(page, 'Load More Tracks (showing 100 of 121)').click();
  await (await next()).fail();
  await expect(line(page)).toContainText('121 tracks');
  await button(page, 'Retry').click();
  const again = await next();
  expect(again.query.offset).toBe(100);
  // One song moved over the edge of the page in the meantime.
  await again.answer(many(99, 121), 121);
  await expect(page.getByRole('main').getByRole('listitem')).toHaveCount(121);
  await expect(button(page, 'Retry')).toHaveCount(0);
});
