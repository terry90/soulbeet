// Search and Direct search when a catalog or a source gives no answer. The answers are made up here,
// so each can be held back, fail or come late.

import { type BrowserContext, expect, type Locator, type Page, type Route, test } from '@playwright/test';
import { freshSession, noticeCard, openSoulseekSearch, sourceCards } from '../helpers/app.js';

type Ask = { query: string; provider: string | null };
type Question = Ask & { route: Route };

const CATALOG = '**/api/metadata/search/unified';

/** A music server with one song that every search finds. */
async function connectNavidrome(page: Page): Promise<void> {
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    await route.fulfill({ json: { ...((await response.json()) as object), navidrome } });
  });
  const song = { id: 'kiln', title: 'Kiln Weather', artist: 'Marrow Choir', album: 'Copper Season', duration: 200 };
  await page.route('http://navidrome.invalid/rest/**', (route) =>
    route.fulfill({
      headers: { 'access-control-allow-origin': '*' },
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', searchResult3: { song: [song] }, song } },
    }));
}

/** Opens Search. Each question to the catalog waits in the returned list until a test answers it. */
async function openSearch(context: BrowserContext, page: Page) {
  const asked: Ask[] = [];
  const waiting: Question[] = [];
  const queued: string[] = [];
  page.on('request', (request) => {
    if (request.url().includes('/api/downloads/')) queued.push(request.url());
  });
  await connectNavidrome(page);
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
  return { asked, next, queued };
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
const answer = (question: Question, title?: string, unanswered: string[] = []) => {
  const provider = question.provider ?? 'deezer';
  const album = { id: `dz-${title}`, title, artist: 'Mira Vale', provider };
  return question.route.fulfill({
    json: {
      query: question.query, provider, fallback_used: false,
      tracks: [], albums: title ? [album] : [], artists: [], unanswered,
    },
  });
};

const field = (page: Page) => page.locator('#search-query');
const button = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name, exact: true });
const heading = (page: Page) => page.getByRole('heading', { name: 'Catalog', exact: true });
const spoken = (page: Page) => page.getByRole('main').locator('[role=status].sr-only');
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
      expect(asked).toHaveLength(3);
      expect(queued).toEqual([]);
    });

    test('the card fits and its buttons are large enough to touch', async ({ context, page }) => {
      const { next } = await openSearch(context, page);
      await searchFor(page, 'a'.repeat(120));
      await away(await next());
      const card = await boxOf(noticeCard(page));
      for (const name of ['Try again', 'Search MusicBrainz', 'Choose a source']) {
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
  const source = button(page, 'Choose a source');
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
    [/^Catalog\. 1 match$/, 'All', (question) => answer(question, 'Glasshouse')],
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

test.describe('Direct search', () => {
  type Search = { backend: string; direct: { query: string; scope: string } };

  /** The services in `silent` give no answer, those in `late` run out of time, the rest find a file. */
  async function openDirect(context: BrowserContext, page: Page, silent: string[], late: string[] = []) {
    const searches: Search[] = [];
    await page.route('**/api/backends/enabled', (route) =>
      route.fulfill({
        json: [['slskd', 'Soulseek'], ['airdcpp', 'Direct Connect'], ['archive', 'Internet Archive']].map(([id, name]) => ({ id, name })),
      }));
    await page.route('**/api/download/search/start', (route) => {
      const { data } = route.request().postDataJSON() as { data: Search };
      searches.push(data);
      if (silent.includes(data.backend)) return route.fulfill({ status: 503, body: 'down' });
      return route.fulfill({ json: data.backend });
    });
    await page.route('**/api/download/search/poll', (route) => {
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
    await button(page, 'Choose a source').click();
    return { ...catalog, searches };
  }

  test('opens with the words, asks when told, and Retry asks only who gave no answer', async ({ context, page }) => {
    const silent = ['archive'];
    const { asked, queued, searches } = await openDirect(context, page, silent);
    await expect(page.getByRole('heading', { name: 'Direct search', exact: true })).toBeFocused();
    await expect(field(page)).toHaveValue('static harbor');
    await page.waitForTimeout(500);
    expect(searches).toEqual([]);

    await page.getByRole('checkbox', { name: 'Direct Connect' }).click();
    await button(page, 'Search sources').click();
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

    await page.getByRole('button', { name: 'Direct search, back to search', exact: true }).click();
    await expect(noticeCard(page)).toContainText('Couldn’t reach the catalog');
    expect(asked).toHaveLength(1);
  });

  test('all of them down or too slow is not an empty answer', async ({ context, page }) => {
    const silent = ['slskd', 'archive', 'airdcpp'];
    const late: string[] = [];
    const { searches } = await openDirect(context, page, silent, late);
    await button(page, 'Search sources').click();
    const card = noticeCard(page);
    await expect(card).toContainText('Couldn’t reach the sources');
    await expect(page.getByText(/No results/)).toHaveCount(0);
    late.push(...silent.splice(0));
    await button(page, 'Try again').click();
    await expect(card).toContainText('Sources took too long');
    late.length = 0;
    await button(page, 'Try again').click();
    await expect(sourceCards(page, 'Soulseek')).toBeVisible();
    await expect(card).toHaveCount(0);
    expect(searches).toHaveLength(9);
  });
});
