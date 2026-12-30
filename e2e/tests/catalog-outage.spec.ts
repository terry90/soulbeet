// Search, in Music and in Sources, when a catalog or a source gives no answer. The answers are made up here,
// so each can be held back, fail or come late.

import { type BrowserContext, expect, type Locator, type Page, type Route, test, type WebSocketRoute } from '@playwright/test';
import {
  catalogRow, downloadOptions, freshSession, noticeCard, openSoulseekSearch, searchTrackSources, sourceCards,
} from '../helpers/app.js';

type Ask = { query: string; provider: string | null };
type Question = Ask & { route: Route };

const CATALOG = '**/api/metadata/search/unified';

/** 200 seconds of silence. */
const silence = () => {
  const data = Buffer.alloc(200 * 8000, 128);
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(36 + data.length, 4);
  head.write('WAVEfmt ', 8);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20);
  head.writeUInt16LE(1, 22);
  head.writeUInt32LE(8000, 24);
  head.writeUInt32LE(8000, 28);
  head.writeUInt16LE(1, 32);
  head.writeUInt16LE(8, 34);
  head.write('data', 36);
  head.writeUInt32LE(data.length, 40);
  return Buffer.concat([head, data]);
};

/** A music server with one song that every search finds, unless `library` is down. */
async function connectNavidrome(page: Page, library: { isDown: boolean }): Promise<void> {
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    await route.fulfill({ json: { ...((await response.json()) as object), navidrome } });
  });
  const song = { id: 'kiln', title: 'Kiln Weather', artist: 'Marrow Choir', album: 'Copper Season', duration: 200 };
  const headers = { 'access-control-allow-origin': '*' };
  await page.route('http://navidrome.invalid/rest/**', (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname.includes('/stream')) {
      return route.fulfill({ headers, contentType: 'audio/wav', body: silence() });
    }
    if (pathname.includes('/search3') && library.isDown) return route.fulfill({ status: 503, headers, body: 'down' });
    return route.fulfill({
      headers,
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', searchResult3: { song: [song] }, song } },
    });
  });
}

/** Opens Search. Each question to the catalog waits in the returned list until a test answers it. */
async function openSearch(context: BrowserContext, page: Page) {
  const asked: Ask[] = [];
  const waiting: Question[] = [];
  const queued: string[] = [];
  const library = { isDown: false };
  page.on('request', (request) => {
    if (request.url().includes('/api/downloads/')) queued.push(request.url());
  });
  await connectNavidrome(page, library);
  await page.route(CATALOG, (route) => {
    const { input } = route.request().postDataJSON() as { input: Ask };
    asked.push({ query: input.query, provider: input.provider ?? null });
    waiting.push({ ...input, route });
  });
  await freshSession(context, page, 'outage');
  await openSoulseekSearch(page);
  const next = async () => {
    await expect.poll(() => waiting.length).toBeGreaterThan(0);
    return waiting.shift()!;
  };
  return { asked, library, next, queued };
}

const failure = (code: string) => ({
  code, stage: 'metadata', message: 'raw words of the server', cause: null,
  retry: 'same_source_later', retry_after_seconds: null, user_action: null,
});
/** A refusal as the server words it. */
const refuse = (question: Question, code: string) =>
  question.route.fulfill({
    status: 500,
    json: { message: 'raw', code: 500, data: { ServerError: { message: 'raw', code: 500, details: failure(code) } } },
  });
/** What a proxy says while the server is away. */
const away = (question: Question) =>
  question.route.fulfill({ status: 503, contentType: 'text/html', body: '<h1>503</h1>' });
/** What a proxy says that lets nobody in. */
const forbid = (question: Question) =>
  question.route.fulfill({ status: 403, contentType: 'text/html', body: '<h1>403</h1>' });
const answer = (question: Question, title?: string, unanswered: string[] = [], tracks: object[] = []) => {
  const provider = 'musicbrainz';
  const album = { id: `mb-${title}`, title, artist: 'Mira Vale', provider };
  return question.route.fulfill({
    json: {
      query: question.query, provider, fallback_used: false, tracks, albums: title ? [album] : [],
      artists: title ? [{ id: 'mb-mira', name: 'Mira Vale', provider }] : [], unanswered,
    },
  });
};
/** The song of the music server, as the catalog has it. */
const OWNED = { id: 'mb-kiln', title: 'Kiln Weather', artist: 'Marrow Choir', album_title: 'Copper Season', provider: 'musicbrainz' };

const field = (page: Page) => page.locator('#search-query');
const button = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name, exact: true });
const tab = (page: Page, name: string) => page.getByRole('tab', { name, exact: true });
const player = (page: Page) => page.getByRole('contentinfo', { name: 'Audio player' });
const heading = (page: Page) => page.getByRole('heading', { name: 'Catalog', exact: true });
const spoken = (page: Page) => page.getByRole('main').locator('[data-says=search]');
const boxOf = async (of: Locator) => (await of.boundingBox())!;

async function searchFor(page: Page, words: string): Promise<void> {
  await field(page).fill(words);
  await field(page).press('Enter');
}

for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 800 }]) {
  test.describe(`at ${viewport.width} by ${viewport.height}`, () => {
    test.use({ viewport });

    test('an outage says so, keeps the library, and one press asks once more', async ({ context, page }) => {
      const { asked, next, queued } = await openSearch(context, page);
      await searchFor(page, 'glass harbor');
      await away(await next());

      const card = noticeCard(page);
      await expect(card).toContainText('Couldn’t reach the catalog');
      await expect(card).toContainText('Try “glass harbor” again or search another source.');
      await expect(page.getByText(/No catalog matches/)).toHaveCount(0);
      await expect(heading(page)).toHaveCount(0);
      await expect(spoken(page)).toHaveText(/Couldn’t reach the catalog/);
      const song = page.getByRole('main').getByText('Kiln Weather', { exact: true });
      await expect(song).toBeVisible();
      await page.getByRole('main').getByRole('button', { name: /^Play Kiln Weather/ }).first().click();
      const pause = player(page).getByRole('button', { name: 'Pause', exact: true }).first();
      await expect(pause).toBeVisible();
      const [songBefore, cardBefore] = [await boxOf(song), await boxOf(card)];

      // The key held down or a double tap asks once.
      const again = button(page, 'Try again');
      const width = (await boxOf(again)).width;
      await again.dblclick();
      await expect(again).toHaveAttribute('aria-busy', 'true');
      await again.press('Enter');
      const second = await next();
      expect(await boxOf(card)).toEqual(cardBefore);
      expect((await boxOf(again)).width).toBe(width);
      await away(second);
      await expect(again).toHaveAttribute('aria-busy', 'false');
      expect(await boxOf(card)).toEqual(cardBefore);
      expect(asked).toEqual(Array(2).fill({ query: 'glass harbor', provider: null }));

      // The song goes on playing, and stays where it is.
      await again.focus();
      await page.keyboard.press('Enter');
      await answer(await next(), 'Glasshouse');
      await expect(card).toHaveCount(0);
      await expect(page.getByText('Glasshouse', { exact: true })).toBeVisible();
      await expect(heading(page)).toBeFocused();
      expect(await boxOf(song)).toEqual(songBefore);
      await expect(pause).toBeVisible();
      await expect(player(page)).toContainText('Kiln Weather');
      expect(asked).toHaveLength(3);
      expect(queued).toEqual([]);
    });

    test('the card fits and its buttons are large enough to touch', async ({ context, page }) => {
      const { next } = await openSearch(context, page);
      await searchFor(page, 'a'.repeat(120));
      await away(await next());
      const card = await boxOf(noticeCard(page));
      for (const name of ['Try again', 'Search MusicBrainz', 'Try sources']) {
        const box = await boxOf(button(page, name));
        expect(box.height).toBeGreaterThanOrEqual(44);
        expect(box.x).toBeGreaterThan(card.x);
        expect(box.x + box.width).toBeLessThan(card.x + card.width);
      }
      const overflow = () => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
      expect(await overflow()).toBeLessThanOrEqual(0);
    });
  });
}

test('a slow catalog, a down catalog and an empty one are three different answers', async ({ context, page }) => {
  const { asked, next } = await openSearch(context, page);
  const card = noticeCard(page);

  // MusicBrainz was not asked yet, so it is offered. Nobody is asked by itself.
  await searchFor(page, 'slow words');
  await refuse(await next(), 'search_timeout');
  await expect(card).toContainText('Catalog took too long');
  const source = button(page, 'Try sources');
  const [link, sourceBefore] = [button(page, 'Search MusicBrainz'), await boxOf(source)];
  await link.click();
  const deeper = await next();
  expect(deeper.provider).toBe('musicbrainz');
  await expect(card).toContainText('Catalog took too long');
  // The ring turns in the gap between the two words, and neither of them moves.
  const [word, ring] = [await boxOf(link), await boxOf(link.locator('svg'))];
  expect(ring.x).toBeGreaterThan(word.x + word.width);
  expect(ring.x + ring.width).toBeLessThan(sourceBefore.x);
  expect(await boxOf(source)).toEqual(sourceBefore);
  await answer(deeper);
  await expect(card).toContainText('No catalog matches');
  await expect(button(page, 'Try again')).toHaveCount(0);
  await expect(button(page, 'Return to default catalog')).toBeVisible();

  // The server asked both, so asking MusicBrainz again would only repeat it.
  await searchFor(page, 'down words');
  await refuse(await next(), 'metadata_unavailable');
  await expect(card).toContainText('Couldn’t reach the catalog');
  await expect(button(page, 'Search MusicBrainz')).toHaveCount(0);

  await searchFor(page, 'no words');
  await answer(await next());
  await expect(card).toContainText('No catalog matches');
  await expect(card).toContainText('Check “no words” or search another source.');
  await expect(spoken(page)).toHaveText(/No catalog matches/);
  expect(asked.map(({ provider }) => provider)).toEqual([null, 'musicbrainz', null, null]);
});

test('a late answer changes nothing after other words, Clear and another page', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  const late = async (question: Question) => {
    await answer(question, 'Late Album').catch(() => {});
    await page.waitForTimeout(300);
    await expect(page.getByText('Late Album')).toHaveCount(0);
  };
  await searchFor(page, 'first');
  const first = await next();
  await searchFor(page, 'second');
  const second = await next();
  await late(first);
  await away(second);
  await expect(noticeCard(page)).toContainText('second');

  await button(page, 'Try again').click();
  const third = await next();
  await button(page, 'Clear search').click();
  await expect(noticeCard(page)).toHaveCount(0);
  await expect(field(page)).toBeFocused();
  await late(third);

  await searchFor(page, 'fourth');
  const fourth = await next();
  await page.getByRole('link', { name: 'Library', exact: true }).first().click();
  await late(fourth);
});

test('typing takes the card away and keeps the focus', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  await searchFor(page, 'glass');
  await away(await next());
  await expect(noticeCard(page)).toBeVisible();
  await field(page).focus();
  await page.keyboard.press('End');
  await page.keyboard.type(' harbor');
  await expect(noticeCard(page)).toHaveCount(0);
  await expect(field(page)).toBeFocused();
  await expect(field(page)).toHaveValue('glass harbor');
  await away(await next());
  await expect(noticeCard(page)).toContainText('glass harbor');
  await expect(field(page)).toBeFocused();
});

async function pressEnterOn(target: Locator): Promise<void> {
  await target.focus();
  await target.press('Enter');
}

test('the title of the card takes the focus when Try again finds nothing', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  const card = noticeCard(page);
  await searchFor(page, 'glass harbor');
  await away(await next());
  await pressEnterOn(button(page, 'Try again'));
  await answer(await next());
  await expect(card).toContainText('No catalog matches');
  await expect(card.getByRole('heading')).toBeFocused();
});

test('Show all leads to the rows, also with the keyboard', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  await tab(page, 'Tracks').click();
  await searchFor(page, 'glass harbor');
  await answer(await next(), 'Glasshouse');
  await expect(noticeCard(page)).toContainText('No tracks in the catalog');
  await pressEnterOn(button(page, 'Show all'));
  await expect(page.getByText('Glasshouse', { exact: true })).toBeVisible();
  await expect(heading(page)).toBeFocused();
});

test('a tab whose songs are all in the library leads to what else there is', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  await tab(page, 'Tracks').click();
  await searchFor(page, 'marrow');
  await answer(await next(), 'Glasshouse', [], [OWNED]);
  const card = noticeCard(page);
  await expect(card).toContainText('Already in your library');
  await expect(card).not.toContainText('nothing else');
  await button(page, 'Show all').click();
  await expect(page.getByText('Glasshouse', { exact: true })).toBeVisible();

  // Without any other match the sentence is true.
  await tab(page, 'Tracks').click();
  await searchFor(page, 'marrow choir');
  await answer(await next(), undefined, [], [OWNED]);
  await expect(card).toContainText('The catalog has nothing else for “marrow choir”.');
  await expect(button(page, 'Show all')).toHaveCount(0);
});

test('All says which kind of row could not be asked, and asks again', async ({ context, page }) => {
  const { asked, next } = await openSearch(context, page);
  await searchFor(page, 'glass');
  await answer(await next(), 'Glasshouse', ['tracks']);
  const line = page.getByText('Tracks couldn’t be loaded.', { exact: true });
  await expect(line).toBeVisible();
  await expect(spoken(page)).toHaveText(/Tracks couldn’t be loaded\./);
  // The focus may scroll the page, so the place counts from the heading.
  const place = async () => (await boxOf(page.getByText('Glasshouse', { exact: true }))).y - (await boxOf(heading(page))).y;
  const before = await place();

  // It is MusicBrainz that did not answer, so nobody else can be asked.
  await tab(page, 'Tracks').click();
  await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
  await expect(button(page, 'Search MusicBrainz')).toHaveCount(0);
  await tab(page, 'All').click();

  await pressEnterOn(button(page, 'Try again'));
  const again = await next();
  await expect(button(page, 'Try again')).toHaveAttribute('aria-busy', 'true');
  expect(await place()).toBe(before);
  await answer(again, 'Glasshouse');
  await expect(page.getByText('No tracks in the catalog', { exact: true })).toBeVisible();
  await expect(line).toHaveCount(0);
  await expect(heading(page)).toBeFocused();
  expect(await place()).toBe(before);
  expect(asked).toEqual(Array(2).fill({ query: 'glass', provider: null }));
});

test('a proxy that lets nobody in is no missing server', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  await searchFor(page, 'glass');
  await forbid(await next());
  await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
  await expect(button(page, 'Try again')).toBeVisible();
  await expect(button(page, 'Try sources')).toBeVisible();
});

test('a library that does not answer says so and is asked again', async ({ context, page }) => {
  const { asked, library, next } = await openSearch(context, page);
  library.isDown = true;
  await searchFor(page, 'marrow');
  await answer(await next(), 'Glasshouse', [], [OWNED]);
  const line = page.getByText('Your library couldn’t be searched.', { exact: true });
  await expect(line).toBeVisible();
  library.isDown = false;
  await button(page, 'Try again').click();
  await expect(line).toHaveCount(0);
  await expect(page.getByRole('main').getByRole('button', { name: /^Play Kiln Weather/ }).first()).toBeVisible();
  expect(asked).toHaveLength(1);
});

test('an album and an artist that do not open say so, and Try again leads into the page', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  const pages: Route[] = [];
  for (const path of ['album/detail', 'artist']) await page.route(`**/api/metadata/${path}`, (route) => pages.push(route));
  const opened = async () => {
    await expect.poll(() => pages.length).toBe(1);
    return pages.pop()!;
  };
  const provider = 'musicbrainz';
  const album = { id: 'mb-Glasshouse', title: 'Glasshouse', artist: 'Mira Vale', provider };
  const song = { id: 'mb-1', title: 'Tidal Memory', artist: 'Mira Vale', provider };
  const artist = { id: 'mb-mira', name: 'Mira Vale', provider };
  await searchFor(page, 'glass');
  await answer(await next(), 'Glasshouse');
  for (const [name, detail] of [
    ['Glasshouse', { album, tracks: [song] }],
    ['Mira Vale', { artist, provider, others: [], top_tracks: [song], albums: [album], albums_complete: true, singles_complete: true }],
  ] as const) {
    await page.getByRole('main').getByText(name, { exact: true }).first().click();
    await (await opened()).fulfill({ status: 503, body: 'down' });
    await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
    await expect(noticeCard(page)).toContainText(`Try “${name}” again.`);
    await pressEnterOn(button(page, 'Try again'));
    await (await opened()).fulfill({ json: detail });
    await expect(noticeCard(page)).toHaveCount(0);
    await expect(page.getByText('Tidal Memory', { exact: true })).toBeVisible();
    await expect(page.getByRole('main').getByRole('heading', { name, exact: true })).toBeFocused();
    await button(page, 'Back to results').click();
  }
});

/** Every text that comes into a region a reader listens to, from now on. */
async function listen(page: Page): Promise<() => Promise<string[]>> {
  await page.evaluate(() => {
    const said = new WeakMap<Element, string>();
    const heard: string[] = [];
    Object.assign(window, { heard });
    const read = (isNews: boolean) => {
      document.querySelectorAll('[role=status], [role=alert], [aria-live]').forEach((region) => {
        const words = region.textContent?.trim() ?? '';
        if ((said.get(region) ?? '') !== words && isNews && words) heard.push(words);
        said.set(region, words);
      });
    };
    read(false);
    new MutationObserver(() => read(true))
      .observe(document.body, { subtree: true, childList: true, characterData: true });
  });
  return () => page.evaluate(() => (window as unknown as { heard: string[] }).heard.splice(0));
}

test('each end of a search is heard once, also when the listener types on before it', async ({ context, page }) => {
  const { next } = await openSearch(context, page);
  const ends: [RegExp, string, (question: Question) => Promise<void>][] = [
    [/^Catalog\. 2 matches$/, 'All', (question) => answer(question, 'Glasshouse')],
    [/^No catalog matches\. /, 'All', (question) => answer(question)],
    [/^Catalog took too long\. /, 'All', (question) => refuse(question, 'search_timeout')],
    [/^Couldn’t reach the catalog\. /, 'All', away],
    [/^No tracks in the catalog\. /, 'Tracks', (question) => answer(question, 'Glasshouse')],
    [/^Couldn’t reach the catalog\. /, 'Tracks', (question) => answer(question, 'Glasshouse', ['tracks'])],
  ];
  // The first search brings the region a reader listens to.
  await searchFor(page, 'warm up');
  await answer(await next());
  await expect(spoken(page)).toHaveText(/No catalog matches/);
  const heard = await listen(page);
  for (const [words, tab, end] of ends) {
    await page.getByRole('tab', { name: tab, exact: true }).click();
    await searchFor(page, 'glass');
    const old = await next();
    await heard();
    await field(page).press('End');
    await field(page).pressSequentially(' harbor');
    await field(page).press('Enter');
    const last = await next();
    expect(last.query).toBe('glass harbor');
    await end(old).catch(() => {});
    await page.waitForTimeout(200);
    expect(await heard()).toEqual([]);
    await end(last);
    await expect(spoken(page)).toHaveText(words);
    await page.waitForTimeout(300);
    expect(await heard()).toEqual([expect.stringMatching(words)]);
  }
});

test.describe('Sources', () => {
  type Search = { backend: string; direct: { query: string; scope: string } };

  /** The services in `silent` give no answer, those in `late` run out of time, the rest find a file. */
  async function openSources(context: BrowserContext, page: Page, silent: string[] = [], late: string[] = []) {
    const searches: Search[] = [];
    /** Each answer waits for it. */
    const wait = { services: Promise.resolve(), files: Promise.resolve() };
    await page.route('**/api/backends/enabled', async (route) => {
      await wait.services;
      await route.fulfill({
        json: [['slskd', 'Soulseek'], ['airdcpp', 'Direct Connect'], ['archive', 'Internet Archive']].map(([id, name]) => ({ id, name })),
      });
    });
    await page.route('**/api/download/search/start', (route) => {
      const { data } = route.request().postDataJSON() as { data: Search };
      searches.push(data);
      if (silent.includes(data.backend)) return route.fulfill({ status: 503, body: 'down' });
      return route.fulfill({ json: data.backend });
    });
    await page.route('**/api/download/search/poll', async (route) => {
      await wait.files;
      const { search_id: id } = (route.request().postDataJSON() as { input: { search_id: string } }).input;
      const item = {
        id: `${id}-file`, backend: id, source: 'shelf', title: 'Tidal Memory', artist: 'Static Harbor',
        album: 'Driftwood Codes', size: 34_000_000, duration: 200, quality: 'flac', quality_score: 1,
        match_score: 1, backend_data: null,
      };
      const group = {
        source: 'shelf', group_id: 'g', title: 'Driftwood Codes', artist: 'Static Harbor', item_count: 1,
        expected_count: 1, total_size: 34_000_000, items: [item], quality: 'flac', score: 0.9,
      };
      const isLate = late.includes(id);
      return route.fulfill({
        json: { search_id: id, groups: isLate ? [] : [group], has_more: false, state: isLate ? 'TimedOut' : 'Completed' },
      });
    });
    const catalog = await openSearch(context, page);
    await searchFor(page, 'static harbor');
    await away(await catalog.next());
    const open = () => button(page, 'Try sources').click();
    return { ...catalog, open, searches, wait };
  }
  /** Something to wait for, and what ends the waiting. */
  function gate(): [Promise<void>, () => void] {
    let open = () => {};
    return [new Promise<void>((resolve) => { open = resolve; }), () => open()];
  }
  const choice = (page: Page, name: string) => page.getByRole('main').getByRole('radio', { name, exact: true });

  test('it has the words, asks when told, and Retry asks only who gave no answer', async ({ context, page }) => {
    const silent = ['archive'];
    const { asked, open, queued, searches } = await openSources(context, page, silent);
    await open();
    await expect(choice(page, 'Sources')).toBeChecked();
    await expect(button(page, 'Search sources')).toBeFocused();
    await expect(field(page)).toHaveValue('static harbor');
    // Coming here, a tick, another kind and other words ask nobody.
    await page.getByRole('checkbox', { name: 'Direct Connect' }).click();
    await choice(page, 'Files / Tracks').click();
    await choice(page, 'Folders / Albums').click();
    await field(page).fill('static harbour');
    await field(page).fill('static harbor');
    await page.waitForTimeout(500);
    expect(searches).toEqual([]);

    await field(page).press('Enter');
    await expect(sourceCards(page, 'Soulseek')).toBeVisible();
    expect(searches.map(({ backend }) => backend).sort()).toEqual(['archive', 'slskd']);
    await expect(page.getByRole('button', { name: 'Internet Archive is unavailable' })).toBeVisible();
    await expect(page.getByText(/No results/)).toHaveCount(0);

    const song = sourceCards(page, 'Soulseek').getByRole('checkbox').first();
    await song.click();
    silent.pop();
    await page.getByRole('button', { name: 'Internet Archive is unavailable' }).click();
    await page.getByRole('button', { name: /^Try again/ }).first().click();
    await expect(sourceCards(page, 'Internet Archive')).toBeVisible();
    expect(searches.map(({ backend }) => backend).slice(2)).toEqual(['archive']);
    await expect(song).toBeChecked();
    expect(asked).toHaveLength(1);
    expect(queued).toEqual([]);

    await choice(page, 'Music').click();
    await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
    expect(asked).toHaveLength(1);
    // Nor does the way back here ask anyone, and what was found is still there.
    await choice(page, 'Sources').click();
    await expect(song).toBeChecked();
    expect(searches).toHaveLength(3);
  });

  test('all of them down or too slow is not an empty answer', async ({ context, page }) => {
    const silent = ['slskd', 'archive', 'airdcpp'];
    const late: string[] = [];
    const { open, searches } = await openSources(context, page, silent, late);
    await open();
    await button(page, 'Search sources').click();
    const card = noticeCard(page);
    await expect(card).toContainText('Couldn’t reach the sources');
    await expect(page.getByText(/No results/)).toHaveCount(0);
    late.push(...silent.splice(0));
    await button(page, 'Try again').click();
    await expect(card).toContainText('Sources took too long');
    late.length = 0;
    await pressEnterOn(button(page, 'Try again'));
    await expect(sourceCards(page, 'Soulseek')).toBeVisible();
    await expect(card).toHaveCount(0);
    const count = page.locator('#download-options-count');
    await expect(count).toBeFocused();
    await expect(count).toContainText('3 sources');
    expect(searches).toHaveLength(9);
  });

  test('nothing jumps when the services come or Direct Connect is unticked', async ({ context, page }) => {
    const [services, letThemCome] = gate();
    const direct = await openSources(context, page);
    direct.wait.services = services;
    await page.reload();
    await away(await direct.next());
    await direct.open();
    await expect(choice(page, 'Sources')).toBeChecked();
    await page.waitForTimeout(300);
    const card = noticeCard(page);
    await expect(card).toHaveCount(0);
    letThemCome();
    await expect(card).toContainText('Look in your sources');
    const before = await boxOf(card);
    await page.getByRole('checkbox', { name: 'Direct Connect' }).click();
    await expect(page.getByRole('checkbox', { name: 'Direct Connect' })).not.toBeChecked();
    expect(await boxOf(card)).toEqual(before);
  });

  test('the same search is asked once while it runs', async ({ context, page }) => {
    const { open, searches, wait } = await openSources(context, page);
    await open();
    await expect(page.getByRole('checkbox')).toHaveCount(3);
    const [files, letThemCome] = gate();
    wait.files = files;
    const search = button(page, 'Search sources');
    await search.dblclick();
    await expect.poll(() => searches.length).toBe(3);
    await field(page).press('Enter');
    await page.waitForTimeout(700);
    await search.click();
    await page.waitForTimeout(300);
    expect(searches).toHaveLength(3);
    // Another kind is another search.
    await choice(page, 'Files / Tracks').click();
    await search.click();
    await expect.poll(() => searches.length).toBe(6);
    letThemCome();
    await expect(sourceCards(page, 'Soulseek')).toBeVisible();
  });

  test('the kind follows the tab of Music, and stays as chosen when nothing changed there', async ({ context, page }) => {
    const { open } = await openSources(context, page);
    await open();
    await expect(choice(page, 'Folders / Albums')).toBeChecked();
    await choice(page, 'Files / Tracks').click();
    await choice(page, 'Music').click();
    await choice(page, 'Sources').click();
    await expect(choice(page, 'Files / Tracks')).toBeChecked();
    await choice(page, 'Music').click();
    await tab(page, 'Albums').click();
    await choice(page, 'Sources').click();
    await expect(choice(page, 'Folders / Albums')).toBeChecked();
    await choice(page, 'Music').click();
    await tab(page, 'Tracks').click();
    await open();
    await expect(choice(page, 'Files / Tracks')).toBeChecked();
  });

  test('words changed here leave Music as it was', async ({ context, page }) => {
    const { asked, open } = await openSources(context, page);
    await open();
    await field(page).fill('copper');
    await choice(page, 'Music').click();
    await expect(field(page)).toHaveValue('static harbor');
    await expect(noticeCard(page)).toContainText('static harbor');
    await choice(page, 'Sources').click();
    await expect(field(page)).toHaveValue('copper');
    expect(asked).toHaveLength(1);
  });

  test('it has its own place in the history', async ({ context, page }) => {
    const { asked, next, open } = await openSources(context, page);
    await open();
    await expect(page).toHaveURL(/mode=direct/);
    await page.goBack();
    await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
    await expect(page).not.toHaveURL(/mode=direct/);
    expect(asked).toHaveLength(1);
    await open();
    await choice(page, 'Music').click();
    await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
    await expect(page).not.toHaveURL(/mode=direct/);
    expect(asked).toHaveLength(1);

    await open();
    await page.reload();
    await expect(choice(page, 'Sources')).toBeChecked();
    await expect(field(page)).toHaveValue('static harbor');
    await choice(page, 'Music').click();
    await away(await next());
    await expect(noticeCard(page)).toContainText('static harbor');
  });

  for (const { width, height } of [{ width: 390, height: 844 }, { width: 320, height: 640 }]) {
    test(`it is seen that it works, at ${width} by ${height}`, async ({ context, page }) => {
      await page.setViewportSize({ width, height });
      const { open, wait } = await openSources(context, page);
      await open();
      await expect(page.getByRole('checkbox')).toHaveCount(3);
      const [files, letThemCome] = gate();
      wait.files = files;
      const search = button(page, 'Search sources');
      await search.click();
      await expect(search).toHaveAttribute('aria-busy', 'true');
      await expect(search.locator('svg.animate-spin')).toBeVisible();
      const line = page.locator('#download-options-count');
      await expect(line).toContainText('Searching sources…');
      await expect(line).toBeInViewport({ ratio: 1 });
      const bar = page.getByRole('main').getByRole('button', { name: /^Download/ }).last();
      await expect.poll(async () => (await boxOf(line)).y + (await boxOf(line)).height)
        .toBeLessThanOrEqual((await boxOf(bar)).y);
      letThemCome();
      await expect(sourceCards(page, 'Soulseek')).toBeVisible();
      await expect(search).toHaveAttribute('aria-busy', 'false');
      await expect(search.locator('svg.animate-spin')).toHaveCount(0);
    });

    test(`Filters stands beside the button, and the count above the list, at ${width} by ${height}`, async ({ context, page }) => {
      await page.setViewportSize({ width, height });
      const { open } = await openSources(context, page);
      await open();
      await expect(page.getByRole('checkbox')).toHaveCount(3);
      await button(page, 'Search sources').click();
      await expect(sourceCards(page, 'Soulseek')).toBeVisible();
      const [filters, head] = [await boxOf(button(page, 'Filters')), await boxOf(button(page, 'Search sources'))];
      expect(Math.abs(filters.y + filters.height / 2 - head.y - head.height / 2)).toBeLessThanOrEqual(1);
      // The words, as the row around them is as high as a finger.
      const [count, first] = [page.locator('#download-options-count > span').last(), sourceCards(page, 'Soulseek')];
      const [countBox, firstBox] = [await boxOf(count), await boxOf(first)];
      expect(Math.round(firstBox.y - countBox.y - countBox.height)).toBe(12);
    });
  }

  test('MusicBrainz is not offered while Sources or Download options is open', async ({ context, page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    const { next, open } = await openSources(context, page);
    const offered = async () => {
      await page.getByRole('button', { name: /^More/ }).first().click();
      await expect(page.getByRole('menuitem', { name: 'Command palette' })).toBeVisible();
      const items = await page.getByRole('menuitem').allInnerTexts();
      await page.keyboard.press('Escape');
      return items.filter((item) => /Direct search|Sources|MusicBrainz/.test(item));
    };
    expect(await offered()).toEqual(['Search MusicBrainz']);
    await open();
    await expect(choice(page, 'Sources')).toBeChecked();
    expect(await offered()).toEqual([]);
    await choice(page, 'Music').click();
    await searchFor(page, 'glass');
    await answer(await next(), 'Glasshouse');
    await searchTrackSources(catalogRow(page, 'Glasshouse'));
    await expect(downloadOptions(page)).toBeVisible();
    expect(await offered()).toEqual([]);
  });

  test('without words it says what to do, and asks nobody', async ({ context, page }) => {
    const { searches } = await openSources(context, page);
    await button(page, 'Clear search').click();
    await choice(page, 'Sources').click();
    await expect(noticeCard(page)).toContainText('Look in your sources');
    await expect(noticeCard(page)).toContainText('Type an artist, album, song or file name above, then choose what to look for.');
    await button(page, 'Search sources').click();
    await page.waitForTimeout(300);
    expect(searches).toEqual([]);
  });

  test('without a connection it says so and asks nobody', async ({ context, page }) => {
    const server = { isAway: false };
    const sockets = new Set<WebSocketRoute>();
    await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
      if (server.isAway) return void socket.close();
      sockets.add(socket);
      setTimeout(() => socket.send(Buffer.from(JSON.stringify({ Snapshot: [] }))), 50);
    });
    const { open, searches } = await openSources(context, page);
    await open();
    await expect(page.getByRole('checkbox')).toHaveCount(3);
    server.isAway = true;
    await Promise.all([...sockets].map((socket) => socket.close()));
    const card = noticeCard(page);
    await expect(card).toContainText('Sources need a connection', { timeout: 30_000 });
    await field(page).press('Enter');
    await button(page, 'Search sources').click({ force: true });
    await page.waitForTimeout(300);
    expect(searches).toEqual([]);
    server.isAway = false;
    await expect(card).toContainText('Look in your sources', { timeout: 60_000 });
    await expect(field(page)).toHaveValue('static harbor');
  });
});
