// How Search stands while its answer comes in parts, and what Music keeps while the listener is in
// Sources. The catalog is made up here, so each part and each picture can be late, fail or be gone.

import { type BrowserContext, expect, type Locator, type Page, type Route, test } from '@playwright/test';
import { catalogRow, freshSession, noticeCard, openSoulseekSearch, performSearch } from '../helpers/app.js';

const CATALOG = '**/api/metadata/search/unified';
const COVERS = 'http://covers.invalid';

const song = (title: string, over: object = {}) => ({
  id: `song:${title}`, title, artist: 'Static Harbor', artist_id: 'artist:1', album_id: 'album:1',
  album_title: 'Driftwood Codes', duration_secs: 245, provider: 'deezer', ...over,
});
const album = (title: string, over: object = {}) => ({
  id: `album:${title}`, title, artist: 'Static Harbor', artist_id: 'artist:1', release_date: '2019-05-10',
  release_types: ['Album'], track_count: 3, provider: 'deezer', ...over,
});
const artist = (name: string) => ({ id: `artist:${name}`, name, provider: 'deezer' });
const many = (count: number, over: (at: number) => object = () => ({})) =>
  Array.from({ length: count }, (_, at) => song(`Wave ${at}`, over(at)));

type Asked = { query: string; seen: number };
type Answer = object | ((route: Route) => Promise<void>);

/** The catalog gives these answers one after the other, and the last one from then on. */
async function answerCatalog(page: Page, ...answers: Answer[]): Promise<Asked[]> {
  const asked: Asked[] = [];
  await page.route(CATALOG, async (route) => {
    const { input } = route.request().postDataJSON() as { input: { query: string; seen?: number } };
    asked.push({ query: input.query, seen: input.seen ?? 0 });
    const answer = answers.length > 1 ? answers.shift()! : answers[0]!;
    if (typeof answer === 'function') return answer(route);
    await route.fulfill({
      json: { query: input.query, provider: 'deezer', tracks: [], albums: [], artists: [], ...answer },
    });
  });
  return asked;
}

/** Something to wait for, and what ends the waiting. */
function gate(): [Promise<void>, () => void] {
  let open = () => {};
  return [new Promise<void>((resolve) => { open = resolve; }), () => open()];
}

/** An answer that waits for `held`. */
const late = (held: Promise<void>, answer: object) => async (route: Route) => {
  await held;
  await route.fulfill({
    json: { query: 'wave', provider: 'deezer', tracks: [], albums: [], artists: [], ...answer },
  });
};

const field = (page: Page) => page.locator('#search-query');
const choice = (page: Page, name: string) => page.getByRole('main').getByRole('radio', { name, exact: true });
const button = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name, exact: true });
const headings = (page: Page) => page.getByRole('tabpanel').getByRole('heading', { level: 3 });
const scrolled = (page: Page) => page.getByRole('main').evaluate((main) => main.scrollTop);
const overflow = (page: Page) => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
const placeOf = async (page: Page, title: string) => Math.round((await catalogRow(page, title).boundingBox())!.y);

/** Every song, album and artist from the top, and where it and its heading stand. */
const standing = (page: Page) => page.getByRole('tabpanel').evaluate((panel) => {
  const top = (part: Element) => Math.round(part.getBoundingClientRect().top);
  return Array.from(panel.querySelectorAll<HTMLElement>('[role=listitem], .grid > button'))
    .filter((row) => row.offsetParent)
    .map((row) => {
      const heading = row.parentElement!.previousElementSibling!.querySelector('h3')!;
      const texts = Array.from(row.querySelectorAll('p, button')).map((part) => part.textContent);
      return `${heading.textContent} ${top(heading)}: ${texts.find((text) => text)} ${top(row)}`;
    });
});
/** The headings, and the first row and the number of rows under each. */
const outline = (rows: string[]) => {
  const parts: [string, number][] = [];
  let last = '';
  for (const row of rows) {
    const [, heading, title] = /^(\w+ -?\d+): (.*) -?\d+$/.exec(row)!;
    if (heading !== last) parts.push([`${heading!.split(' ')[0]}: ${title}`, 0]);
    parts.at(-1)![1] += 1;
    last = heading!;
  }
  return parts.map(([what, count]) => `${what} +${count - 1}`);
};

test.describe('back in Music', () => {
  for (const viewport of [{ width: 390, height: 700 }, { width: 1280, height: 700 }]) {
    test(`everything is where it was left, at ${viewport.width} px`, async ({ context, page }) => {
      await page.setViewportSize(viewport);
      const asked = await answerCatalog(page, { tracks: many(40), albums: [album('Glasshouse')] });
      await freshSession(context, page, 'rows-return');
      await performSearch(page, 'wave', 'ALL');
      await page.getByRole('tab', { name: 'Tracks', exact: true }).click();
      await catalogRow(page, 'Wave 25').scrollIntoViewIfNeeded();
      await page.waitForTimeout(100);
      const [top, place] = [await scrolled(page), await placeOf(page, 'Wave 25')];
      expect(top).toBeGreaterThan(300);

      // By keyboard, as the selector is out of sight.
      const music = choice(page, 'Music');
      const scrollBack = () => page.getByRole('main').evaluate((main, to) => { main.scrollTop = to; }, top);
      await music.evaluate((radio) => (radio as HTMLElement).focus({ preventScroll: true }));
      await scrollBack();
      await page.waitForTimeout(100);
      await page.keyboard.press('ArrowRight');
      await expect(choice(page, 'Sources')).toBeChecked();
      await expect(catalogRow(page, 'Wave 25')).toBeHidden();
      await expect(field(page)).toHaveValue('wave');
      await expect(choice(page, 'Files / Tracks')).toBeChecked();
      await field(page).fill('something else');

      await choice(page, 'Music').click();
      await expect(field(page)).toHaveValue('wave');
      await expect(page.getByRole('tab', { name: 'Tracks', exact: true })).toHaveAttribute('aria-selected', 'true');
      await expect.poll(() => scrolled(page)).toBe(top);
      expect(await placeOf(page, 'Wave 25')).toBe(place);
      expect(asked).toHaveLength(1);
    });
  }

  for (const viewport of [{ width: 390, height: 700 }, { width: 1280, height: 700 }]) {
    test(`the way back from what a row opened leads to its place, at ${viewport.width} px`, async ({ context, page }) => {
      await page.setViewportSize(viewport);
      const [records, choirs] = [
        Array.from({ length: 12 }, (_, at) => album(`Record ${at}`)), Array.from({ length: 4 }, (_, at) => artist(`Choir ${at}`)),
      ];
      const asked = await answerCatalog(
        page, { tracks: many(12), pending: ['albums', 'artists'], stage: 1 },
        { tracks: many(12), albums: records, artists: choirs, stage: 2 },
      );
      await page.route('**/api/metadata/album/detail', (route) =>
        route.fulfill({ json: { album: album('Record 3'), tracks: many(2) } }));
      await page.route('**/api/metadata/artist', (route) => route.fulfill({
        json: { artist: artist('Choir 0'), provider: 'deezer', albums: records, top_tracks: [] },
      }));
      await freshSession(context, page, 'rows-way-back');
      await openSoulseekSearch(page);
      await field(page).fill('wave');
      await expect.poll(() => asked.length).toBe(2);
      const inTitle = page.getByRole('tabpanel').getByRole('heading', { level: 2 });
      const back = (name: string) => page.getByRole('button', { name, exact: true });
      /** Opens it from a line of the screen, and what it opens starts at its head. */
      const open = async (what: Locator, line: number, title: string) => {
        await what.evaluate((row, to) => {
          row.closest('main')!.scrollTop += row.getBoundingClientRect().top - to;
        }, line);
        await page.waitForTimeout(100);
        const left = [await scrolled(page), (await what.boundingBox())!.y];
        expect(left[0]).toBeGreaterThan(100);
        await what.click();
        await expect(inTitle).toHaveText(title);
        await expect(inTitle).toBeInViewport({ ratio: 1 });
        await page.waitForTimeout(100);
        return async (name: string) => {
          await back(name).click();
          await expect(what).toBeFocused();
          expect([await scrolled(page), (await what.boundingBox())!.y]).toEqual(left);
        };
      };
      const row = (title: string) => page.getByRole('tabpanel').getByRole('button', { name: title, exact: true });

      await (await open(row('Wave 9'), 300, 'Record 3'))('Back to results');
      await (await open(row('Record 3'), 420, 'Record 3'))('Back to results');
      const fromChoir = await open(page.getByRole('tabpanel').getByRole('button', { name: /^Choir 0/ }), 350, 'Choir 0');
      const fromRecord = await open(row('Record 3'), 400, 'Record 3');
      await fromRecord('Back to Choir 0');
      await fromChoir('Back to results');

      // Other words start anew.
      await open(row('Record 3'), 420, 'Record 3');
      await field(page).fill('waves');
      await expect(row('Wave 0')).toBeVisible();
      expect(await scrolled(page)).toBe(0);
    });
  }

  test('an open album stays open, and its songs are not asked for again', async ({ context, page }) => {
    await answerCatalog(page, { albums: [album('Glasshouse')] });
    let opened = 0;
    await page.route('**/api/metadata/album/detail', (route) => {
      opened += 1;
      return route.fulfill({ json: { album: album('Glasshouse'), tracks: many(3) } });
    });
    await freshSession(context, page, 'rows-open-album');
    await performSearch(page, 'wave', 'ALL');
    await catalogRow(page, 'Glasshouse').getByRole('button', { name: 'Glasshouse', exact: true }).click();
    const songs = page.getByRole('tabpanel').getByRole('listitem');
    await expect(songs).toHaveCount(3);
    await choice(page, 'Sources').click();
    await expect(songs).toHaveCount(0);
    await expect(choice(page, 'Folders / Albums')).toBeChecked();
    await choice(page, 'Music').click();
    await expect(page.getByRole('heading', { name: 'Glasshouse', exact: true })).toBeVisible();
    await expect(songs).toHaveCount(3);
    expect(opened).toBe(1);
  });
});

// The release test of the catalog: a song that was never looked up, its artist, one edition with
// its songs in order, and when that edition is gone the way to Sources and back.
test('from a song to the exact edition, and through Sources back to the same results', async ({ context, page }) => {
  const edition = (id: string, over: object) => ({
    id, title: 'Driftwood Codes', year: '2009', country: 'GB', track_count: 3, format: '2xCD', ...over,
  });
  const [first, gone] = ['49cb7f86-ab04-4108-a527-3b73e2961584', '5cb7f86a-ab04-4108-a527-3b73e2961585'];
  const discs = [[1, 1], [1, 2], [2, 1]].map(([disc, position]) =>
    song(`Side ${disc}.${position}`, { disc, position, key: `mb:track:${disc}:${position}` }));
  const asked = await answerCatalog(page, { tracks: [song('Tidal Memory')], artists: [artist('Static Harbor')] });
  await page.route('**/api/metadata/artist', (route) => route.fulfill({
    json: { artist: artist('Static Harbor'), provider: 'deezer', albums: [album('Driftwood Codes')], top_tracks: [] },
  }));
  await page.route('**/api/metadata/editions', (route) => route.fulfill({
    json: [
      edition(first, { disambiguation: 'Remaster', date: '2009-09-09', barcode: '0724' }),
      edition(gone, { disambiguation: 'Remaster', date: '2009-10-01', barcode: '0731' }),
    ],
  }));
  await page.route('**/api/metadata/album/detail', (route) => {
    const { input } = route.request().postDataJSON() as { input: { id: string } };
    if (input.id !== first) return route.fulfill({ json: { album: album('Driftwood Codes'), tracks: many(3) } });
    return route.fulfill({
      json: {
        album: album('Driftwood Codes', {
          id: first, mbid: first, first_release_date: '1997', release_date: '2009-09-09', country: 'GB', format: '2xCD',
          edition: 'Remaster', provider: 'musicbrainz',
        }),
        tracks: discs,
      },
    });
  });
  const acquired: { key?: string; disc?: number; position?: number }[] = [];
  await page.route('**/api/acquire-and-play', (route) => {
    acquired.push((route.request().postDataJSON() as { req: object }).req);
    return route.fulfill({ json: { request_id: 'r', status: { kind: 'started', batch_id: 'b', job_id: 'j', backend_ids: ['slskd'] } } });
  });
  await freshSession(context, page, 'rows-release');
  await performSearch(page, 'tidal', 'ALL');
  await page.getByRole('tabpanel').getByRole('button', { name: /^Static Harbor/ }).first().click();
  await page.getByRole('tabpanel').getByRole('button', { name: 'Driftwood Codes', exact: true }).click();
  await page.getByRole('main').getByRole('button', { name: 'More options for Driftwood Codes' }).click();
  await page.getByRole('menuitem', { name: 'Choose album edition' }).click();

  // They differ only by their date.
  const picker = page.getByRole('dialog');
  await expect(picker.getByRole('option')).toHaveCount(2);
  const days = await picker.getByRole('option').allInnerTexts();
  expect(days[0]).not.toBe(days[1]);
  await picker.getByRole('option').first().click();

  await expect(headings(page)).toHaveText(['Disc 1', 'Disc 2']);
  await expect(page.getByText('2009 · GB · 2xCD · Remaster', { exact: true })).toBeVisible();
  const songs = page.getByRole('tabpanel').getByRole('listitem');
  await expect(songs).toHaveCount(3);
  await expect(songs).toContainText(['Side 1.1', 'Side 1.2', 'Side 2.1']);
  expect((await songs.allInnerTexts()).map((text) => text.split('\n')[0])).toEqual(['1', '2', '1']);
  await songs.last().getByRole('button', { name: /^Download and play/ }).click();
  await expect.poll(() => acquired.length).toBe(1);
  expect(acquired[0]).toMatchObject({ key: 'mb:track:2:1', disc: 2, position: 1 });

  await choice(page, 'Sources').click();
  await expect(field(page)).toHaveValue('tidal');
  await expect(choice(page, 'Folders / Albums')).toBeChecked();
  await choice(page, 'Music').click();
  await expect(headings(page)).toHaveText(['Disc 1', 'Disc 2']);
  expect(asked).toHaveLength(1);
});

test('an edition that is gone keeps its name and leads to the others', async ({ context, page }) => {
  await answerCatalog(page, { albums: [album('Glasshouse')] });
  await page.route('**/api/metadata/album/detail', (route) => {
    const details = {
      code: 'metadata_not_found', stage: 'metadata', message: 'gone', cause: null, retry: 'not_retryable',
      retry_after_seconds: null, user_action: null,
    };
    return route.fulfill({
      status: 500, json: { message: 'gone', code: 500, data: { ServerError: { message: 'gone', code: 500, details } } },
    });
  });
  await page.route('**/api/metadata/editions', (route) => route.fulfill({
    json: [{ id: 'e', title: 'Glasshouse (Deluxe)', track_count: 12 }],
  }));
  await freshSession(context, page, 'rows-gone');
  await performSearch(page, 'glass', 'ALL');
  await catalogRow(page, 'Glasshouse').getByRole('button', { name: 'Glasshouse', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Glasshouse', exact: true })).toBeVisible();
  await noticeCard(page).getByRole('button', { name: 'Other editions' }).click();
  await expect(page.getByRole('dialog')).toContainText('Glasshouse (Deluxe)');
});

test.describe('later rows stand below all that are there', () => {
  const songs = (count: number) => ({ tracks: many(count) });
  const albums = (count: number) => ({ albums: Array.from({ length: count }, (_, at) => album(`Record ${at}`)) });
  const artists = (count: number) => ({ artists: Array.from({ length: count }, (_, at) => artist(`Choir ${at}`)) });
  // With a catalog on the server the first part has something of each kind, else they come one by one.
  const answers: Record<string, [object, string[]][]> = {
    'a part of each kind': [
      [{ ...songs(2), ...albums(3), pending: ['tracks', 'albums', 'artists'] }, ['Tracks: Wave 0 +1', 'Albums: Record 0 +2']],
      [
        { ...songs(5), ...albums(3), pending: ['albums', 'artists'] },
        ['Tracks: Wave 0 +1', 'Albums: Record 0 +2', 'Tracks: Wave 2 +2'],
      ],
      [
        { ...songs(5), ...albums(4), pending: ['artists'] },
        ['Tracks: Wave 0 +1', 'Albums: Record 0 +2', 'Tracks: Wave 2 +2', 'Albums: Record 3 +0'],
      ],
      [
        { ...songs(5), ...albums(4), ...artists(3) },
        ['Tracks: Wave 0 +1', 'Albums: Record 0 +2', 'Tracks: Wave 2 +2', 'Albums: Record 3 +0', 'Artists: Choir 0 +2'],
      ],
    ],
    'one kind after the other': [
      [{ pending: ['tracks', 'albums', 'artists'] }, []],
      [{ ...songs(3), pending: ['albums', 'artists'] }, ['Tracks: Wave 0 +2']],
      [{ ...songs(3), ...albums(2), pending: ['artists'] }, ['Tracks: Wave 0 +2', 'Albums: Record 0 +1']],
      [
        { ...songs(3), ...albums(2), ...artists(3) },
        ['Tracks: Wave 0 +2', 'Albums: Record 0 +1', 'Artists: Choir 0 +2'],
      ],
    ],
  };

  for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 800 }]) {
    for (const [name, stages] of Object.entries(answers)) {
      test(`${name}, at ${viewport.width} px`, async ({ context, page }) => {
        await page.setViewportSize(viewport);
        const gates = stages.map(gate);
        const parts = stages.map(([part], at) => late(gates[at]![0], { ...part, stage: at + 1 }));
        const asked = await answerCatalog(page, ...parts);
        await freshSession(context, page, 'rows-below');
        await openSoulseekSearch(page);
        await field(page).fill('wave');
        let before: string[] = [];
        for (const [at, [, shows]] of stages.entries()) {
          gates[at]![1]();
          await expect.poll(async () => outline(await standing(page))).toEqual(shows);
          await expect.poll(() => asked.length).toBe(Math.min(at + 2, stages.length));
          const now = await standing(page);
          expect(now.slice(0, before.length)).toEqual(before);
          if (at === 1) {
            await catalogRow(page, 'Wave 1').scrollIntoViewIfNeeded();
            await page.mouse.move(viewport.width / 2, 400);
            await page.mouse.wheel(0, 60);
            await page.waitForTimeout(200);
          }
          before = await standing(page);
        }

        // An album and its way back, and a look at Sources, change nothing.
        const record = catalogRow(page, 'Record 1').getByRole('button', { name: 'Record 1', exact: true });
        await record.focus();
        const [left, top] = [await standing(page), await scrolled(page)];
        await page.route('**/api/metadata/album/detail', (route) =>
          route.fulfill({ json: { album: album('Record 1'), tracks: many(3) } }));
        await page.keyboard.press('Enter');
        await expect(page.getByRole('heading', { name: 'Record 1', exact: true })).toBeVisible();
        await page.getByRole('button', { name: 'Back to results' }).click();
        await expect(record).toBeFocused();
        await expect(record).toBeInViewport({ ratio: 1 });
        expect(await scrolled(page)).toBe(top);
        expect(await standing(page)).toEqual(left);
        await page.waitForTimeout(100);
        await choice(page, 'Sources').evaluate((radio) => (radio as HTMLElement).click());
        await expect(catalogRow(page, 'Record 1')).toBeHidden();
        await choice(page, 'Music').evaluate((radio) => (radio as HTMLElement).click());
        await expect.poll(() => standing(page)).toEqual(left);

        await page.getByRole('tab', { name: 'Tracks', exact: true }).click();
        const count = (stages.at(-1)![0] as { tracks: object[] }).tracks.length;
        await expect.poll(async () => outline(await standing(page))).toEqual([`Tracks: Wave 0 +${count - 1}`]);
        expect(asked).toHaveLength(stages.length);
      });
    }
  }
});

for (const [viewport, most] of [[{ width: 390, height: 844 }, 6], [{ width: 1280, height: 800 }, 8]] as const) {
  test(`the first artists leave room for songs, at ${viewport.width} px`, async ({ context, page }) => {
    await page.setViewportSize(viewport);
    const choirs = Array.from({ length: 20 }, (_, at) => artist(`Choir ${at}`));
    const asked = await answerCatalog(page, { artists: choirs, tracks: many(10), albums: [album('Glasshouse')] });
    await freshSession(context, page, 'rows-artists');
    await openSoulseekSearch(page);
    await field(page).fill('choir');
    await expect(catalogRow(page, 'Wave 0')).toBeInViewport({ ratio: 1 });
    expect(outline(await standing(page))[0]).toBe(`Artists: Choir 0 +${most - 1}`);
    const cards = page.getByRole('tabpanel').getByRole('button', { name: /^Choir \d+/ });
    const last = (await cards.nth(most - 1).boundingBox())!;
    const grid = (await page.getByRole('tabpanel').locator('.grid').boundingBox())!;
    expect(last.x + last.width, 'the last line is full').toBeCloseTo(grid.x + grid.width, 0);

    const showAll = page.getByRole('button', { name: 'Show all', exact: true });
    await expect(showAll).toHaveAccessibleDescription('Artists');
    expect((await showAll.boundingBox())!.height).toBeGreaterThanOrEqual(44);
    await cards.first().focus();
    await page.keyboard.press('Shift+Tab');
    await expect(showAll).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('tab', { name: 'Artists', exact: true })).toHaveAttribute('aria-selected', 'true');
    await expect(field(page)).toHaveValue('choir');
    await expect(cards).toHaveCount(20);
    await expect(showAll).toBeHidden();
    await expect(page.getByRole('heading', { name: 'Catalog', exact: true })).toBeFocused();
    expect(asked).toHaveLength(1);
  });
}

test.describe('an answer that comes in parts', () => {
  test.use({ viewport: { width: 390, height: 844 } });

  const inPlace = ['Tracks', 'Artists', 'Albums'];
  for (const [name, end, order] of [
    ['has them', { artists: [artist('Low Tide'), artist('High Tide'), artist('Slack Water')] }, inPlace],
    ['has none', {}, inPlace],
    // What can be tried again stands below all rows.
    ['fails', { unanswered: ['artists'] }, ['Tracks', 'Albums', 'Artists']],
  ] as const) {
    test(`no row moves when the slow part ${name}`, async ({ context, page }) => {
      const [held, letItCome] = gate();
      const songs = { tracks: many(4) };
      const asked = await answerCatalog(
        page,
        { ...songs, pending: ['artists', 'albums'], stage: 1 },
        late(held, { ...songs, albums: [album('Glasshouse')], stage: 2, ...end }),
      );
      await freshSession(context, page, 'rows-parts');
      await openSoulseekSearch(page);
      await field(page).fill('wave');
      await expect(headings(page)).toHaveText(inPlace);
      const title = catalogRow(page, 'Wave 1').getByRole('button', { name: 'Wave 1', exact: true });
      await title.focus();
      const place = await placeOf(page, 'Wave 1');
      letItCome();
      await expect(catalogRow(page, 'Glasshouse')).toBeVisible();
      expect(await placeOf(page, 'Wave 1')).toBe(place);
      await expect(title).toBeFocused();
      await expect(headings(page)).toHaveText([...order]);
      expect(asked.map(({ seen }) => seen)).toEqual([0, 1]);
    });
  }

  test('no row moves at the end of the page when nothing more is found', async ({ context, page }) => {
    const [held, letItCome] = gate();
    const found = { tracks: many(20), albums: [album('Glasshouse')], artists: [artist('Low Tide')] };
    await answerCatalog(
      page, { ...found, pending: ['tracks', 'albums', 'artists'], stage: 1 }, late(held, { ...found, stage: 2 }),
    );
    await freshSession(context, page, 'rows-end');
    await openSoulseekSearch(page);
    await field(page).fill('wave');
    await expect(headings(page)).toHaveText(['Artists', 'Tracks', 'Albums', 'Tracks', 'Albums', 'Artists']);
    await page.getByRole('main').evaluate((main) => { main.scrollTop = main.scrollHeight; });
    await page.waitForTimeout(100);
    const [top, place] = [await scrolled(page), await placeOf(page, 'Wave 19')];
    letItCome();
    await expect(headings(page)).toHaveText(['Artists', 'Tracks', 'Albums']);
    expect([await scrolled(page), await placeOf(page, 'Wave 19')]).toEqual([top, place]);

    // The room under them goes with the listener's own scroll.
    await page.getByRole('main').evaluate((main) => { main.scrollTop = 0; });
    await page.waitForTimeout(100);
    await page.getByRole('main').evaluate((main) => { main.scrollTop = main.scrollHeight; });
    await page.waitForTimeout(100);
    expect(await scrolled(page)).toBeLessThan(top);
  });

  test('no row moves when the same words are sent again', async ({ context, page }) => {
    const all = { tracks: many(6), albums: [album('Glasshouse')], artists: [artist('Low Tide')] };
    const asked = await answerCatalog(
      page, { ...all, tracks: many(3), pending: ['tracks'], stage: 1 }, { ...all, stage: 2 },
      { ...all, tracks: many(3), pending: ['tracks'], stage: 1 }, { ...all, stage: 2 }, all,
    );
    await freshSession(context, page, 'rows-same-words');
    await openSoulseekSearch(page);
    await field(page).fill('wave');
    const places = ['Artists: Low Tide +0', 'Tracks: Wave 0 +2', 'Albums: Glasshouse +0', 'Tracks: Wave 3 +2'];
    await expect.poll(async () => outline(await standing(page))).toEqual(places);
    const before = await standing(page);
    for (const count of [4, 5]) {
      await field(page).press('Enter');
      await expect.poll(() => asked.length).toBe(count);
      await expect(choice(page, 'Music')).toBeChecked();
      await page.waitForTimeout(300);
      expect(await standing(page)).toEqual(before);
    }
  });

  for (const [name, end] of [['comes', {}], ['fails', { albums: [], artists: [], unanswered: ['albums', 'artists'] }]] as const) {
    test(`rows that are asked for again stay until the slow part ${name}`, async ({ context, page }) => {
      const all = { tracks: many(12), albums: [album('Glasshouse')], artists: [artist('Low Tide')] };
      const [held, letItCome] = gate();
      const asked = await answerCatalog(
        page, all, { tracks: many(12), pending: ['albums', 'artists'], stage: 1 }, late(held, { ...all, stage: 2, ...end }),
      );
      await freshSession(context, page, 'rows-again');
      await performSearch(page, 'wave', 'ALL');
      await expect(catalogRow(page, 'Glasshouse')).toBeVisible();
      await page.getByRole('main').evaluate((main) => { main.scrollTop = main.scrollHeight; });
      await page.waitForTimeout(100);
      const [before, place] = [outline(await standing(page)), await placeOf(page, 'Glasshouse')];
      await field(page).evaluate((input) => input.focus({ preventScroll: true }));
      await page.keyboard.press('Enter');
      await expect.poll(() => asked.length).toBe(3);
      await page.waitForTimeout(200);
      expect([outline(await standing(page)), await placeOf(page, 'Glasshouse')]).toEqual([before, place]);
      letItCome();
      await expect(page.getByRole('tabpanel').locator('.animate-pulse')).toHaveCount(0);
      await page.waitForTimeout(200);
      expect([outline(await standing(page)), await placeOf(page, 'Glasshouse')]).toEqual([before, place]);
    });
  }

  test('a part that failed is asked again in its place', async ({ context, page }) => {
    const songs = { tracks: many(20) };
    const [held, letItCome] = gate();
    const asked = await answerCatalog(
      page, { ...songs, unanswered: ['albums'] }, { ...songs, pending: ['albums'], stage: 1 },
      late(held, { ...songs, albums: [album('Glasshouse')], stage: 2 }),
    );
    await freshSession(context, page, 'rows-failed');
    await performSearch(page, 'wave', 'ALL');
    await expect(page.getByText('Albums couldn’t be loaded.', { exact: true })).toBeVisible();
    await button(page, 'Try again').scrollIntoViewIfNeeded();
    await page.waitForTimeout(100);
    const place = await placeOf(page, 'Wave 19');
    await button(page, 'Try again').click();
    await expect(button(page, 'Try again')).toHaveCount(0);
    await expect(headings(page).filter({ hasText: 'Albums' })).toBeFocused();
    expect(await placeOf(page, 'Wave 19')).toBe(place);
    letItCome();
    await expect(catalogRow(page, 'Glasshouse')).toBeVisible();
    await expect(headings(page).filter({ hasText: 'Albums' })).toBeFocused();
    expect(await placeOf(page, 'Wave 19')).toBe(place);
    expect(asked).toHaveLength(3);
  });

  test('an empty tab leads to the other matches and to Sources', async ({ context, page }) => {
    await answerCatalog(page, { tracks: many(2) });
    await freshSession(context, page, 'rows-empty');
    await performSearch(page, 'wave', 'ALL');
    await page.getByRole('tab', { name: 'Albums', exact: true }).click();
    await expect(noticeCard(page)).toContainText('No albums');
    await button(page, 'Show all').click();
    await expect(catalogRow(page, 'Wave 1')).toBeVisible();
    await page.getByRole('tab', { name: 'Albums', exact: true }).click();
    await button(page, 'Try sources').click();
    await expect(field(page)).toHaveValue('wave');
    await expect(choice(page, 'Folders / Albums')).toBeChecked();
    await expect(button(page, 'Search sources')).toBeFocused();
  });
});

const PIXEL = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
);

test.describe('covers', () => {
  test.use({ viewport: { width: 390, height: 700 } });

  /** Rows with a cover each, which wait for `held`. Those in `broken` do not come. */
  async function openCovers(context: BrowserContext, page: Page, held: Promise<void> = Promise.resolve(), broken: number[] = []) {
    const pictures: string[] = [];
    await page.route(`${COVERS}/**`, async (route) => {
      const at = Number(new URL(route.request().url()).pathname.slice(1));
      pictures.push(String(at));
      await held;
      if (broken.includes(at)) return route.fulfill({ status: 404 }).catch(() => {});
      await route.fulfill({
        contentType: 'image/png', body: PIXEL, headers: { 'cache-control': 'max-age=600' },
      }).catch(() => {});
    });
    await answerCatalog(page, { tracks: many(150, (at) => ({ cover_url: `${COVERS}/${at}` })) });
    await freshSession(context, page, 'rows-covers');
    await performSearch(page, 'wave', 'ALL');
    return pictures;
  }
  const art = (page: Page, at: number) =>
    page.getByRole('list', { name: 'Tracks' }).getByRole('listitem').nth(at).locator('.beet-art');

  test('a record stands there, a late picture fades in once, and a broken one leaves the record', async ({ context, page }) => {
    const [held, letThemCome] = gate();
    await openCovers(context, page, held, [1]);
    await expect(art(page, 0)).toHaveAttribute('data-art', 'loading');
    const size = await art(page, 0).boundingBox();
    const glint = (at: number) => art(page, at).locator('.beet-art-record')
      .evaluate((record) => getComputedStyle(record, '::before').animationName);
    expect(await glint(0)).toBe('beet-glint');
    await page.waitForTimeout(200);
    letThemCome();
    await expect(art(page, 0)).toHaveAttribute('data-art', 'fades');
    await expect(art(page, 1)).toHaveAttribute('data-art', 'still');
    expect(await glint(1)).toBe('none');
    await expect(art(page, 1).locator('img')).toHaveCount(0);
    const fade = await art(page, 0).locator('img').evaluate((img) => getComputedStyle(img).transitionDuration);
    expect(fade).toBe('0.42s');
    expect(await art(page, 0).boundingBox()).toEqual(size);
    // Once it was seen it is there at once.
    await page.getByRole('tab', { name: 'Tracks', exact: true }).click();
    await expect(art(page, 0)).toHaveAttribute('data-art', /fades|there/);
    await choice(page, 'Sources').click();
    await choice(page, 'Music').click();
    await expect(art(page, 0)).not.toHaveAttribute('data-art', 'loading');
  });

  test('only what comes near the screen asks for its picture, and only once', async ({ context, page }) => {
    const pictures = await openCovers(context, page);
    await expect.poll(() => pictures.length).toBeGreaterThan(3);
    await page.waitForTimeout(500);
    expect(pictures.length).toBeLessThan(120);
    expect(pictures).not.toContain('149');
    const main = page.getByRole('main');
    await main.evaluate((it) => { it.scrollTop = it.scrollHeight; });
    await expect.poll(() => pictures).toContain('149');
    await main.evaluate((it) => { it.scrollTop = 0; });
    await page.waitForTimeout(500);
    expect(new Set(pictures).size).toBe(pictures.length);
  });

  test('without motion nothing glints or fades', async ({ context, page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const [held, letThemCome] = gate();
    await openCovers(context, page, held);
    const record = art(page, 0).locator('.beet-art-record');
    expect(await record.evaluate((it) => getComputedStyle(it, '::before').content)).toBe('none');
    await page.waitForTimeout(200);
    letThemCome();
    await expect(art(page, 0)).toHaveAttribute('data-art', 'fades');
    const fade = await art(page, 0).locator('img').evaluate((img) => getComputedStyle(img).transitionDuration);
    expect(fade).toBe('0s');
  });
});

for (const locale of ['en-US', 'de', 'fr', 'es', 'ru']) {
  test.describe(`at 320 px in ${locale}`, () => {
    test.use({ locale, viewport: { width: 320, height: 640 } });

    test('the choice of Music and Sources fits', async ({ context, page }) => {
      await answerCatalog(page, { tracks: many(2) });
      await freshSession(context, page, 'rows-narrow');
      await page.goto('/search?q=wave');
      await expect(page.getByText('Wave 1', { exact: true })).toBeVisible();
      const whole = async () => {
        expect(await overflow(page)).toBeLessThanOrEqual(0);
        for (const radio of await page.getByRole('main').getByRole('radio').all()) {
          const box = (await radio.boundingBox())!;
          expect(box.height).toBeGreaterThanOrEqual(44);
          expect(box.width).toBeGreaterThanOrEqual(44);
          expect(box.x).toBeGreaterThanOrEqual(0);
          expect(box.x + box.width).toBeLessThanOrEqual(320);
          expect(await radio.evaluate((it) => it.scrollWidth - it.clientWidth)).toBeLessThanOrEqual(0);
        }
      };
      await whole();
      const [music, sources] = await page.getByRole('main').getByRole('radio').all();
      expect((await music!.boundingBox())!.y).toBe((await sources!.boundingBox())!.y);
      await sources!.click();
      await expect(sources!).toBeChecked();
      await expect(page.locator('#search-sources')).toBeVisible();
      await whole();
    });
  });
}
