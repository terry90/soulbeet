// The Download options page after the server answered: each song says what became of it, the bar
// offers only what still helps, and a second request holds only the songs that are left. The
// sources are the ones the slskd double finds, unless a test makes up services of its own; the
// answers to the queue request are made up here, so that every reason can be shown. So is the
// album the catalog finds: the server asks MusicBrainz once a second at most, and with several
// tests at a time the page would give up waiting. Only the test of the lost answer sends its songs
// to the server.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Locator, Page, WebSocketRoute } from '@playwright/test';
import { expect, test } from '@playwright/test';
import {
  catalogRow,
  downloadOptions,
  downloadSource,
  freshSession,
  letDoubleTapPass,
  openSoulseekSearch,
  performSearch,
  searchTrackSources,
  sourceCards,
} from '../helpers/app.js';
import { glassAtlas } from '../fixtures/dataset.js';
import { e2eRoot } from '../helpers/env.js';

test.describe.configure({ timeout: 180_000 });

const titles = glassAtlas.tracks.map((track) => track.title);
const [first, second] = titles as [string, string];
const queued = (count: number) => `Queued "${glassAtlas.title}" (${count} tracks) for download`;
const album = queued(titles.length);

type Answer = 'queued' | 'not shared' | 'busy';

function status(answer: Answer): unknown {
  if (answer === 'queued') {
    return 'Enqueued';
  }
  const busy = answer === 'busy';
  return {
    Failed: {
      code: busy ? 'transfer_rejected_peer_busy' : 'transfer_rejected_not_shared',
      stage: 'enqueue',
      message: 'Refused by the peer',
      cause: null,
      retry: busy ? 'same_source_later' : 'other_source',
      retry_after_seconds: null,
      user_action: null,
    },
  };
}

interface Item {
  id: string;
  source: string;
  title: string;
}

/**
 * Answers the queue requests of `page`: a song in `answers` as said there, once, and the rest as
 * queued. Returns the songs of each request. The answer waits for `until`.
 */
async function answerQueue(
  page: Page,
  answers: Map<string, Answer>,
  until?: Promise<void>,
): Promise<Item[][]> {
  const sent: Item[][] = [];
  await page.route('**/api/downloads/queue', async (route) => {
    const body = route.request().postDataJSON() as { req: { items: Item[] } };
    const { items } = body.req;
    sent.push(items);
    const lines = items.map((item) => {
      const answer = answers.get(item.title) ?? 'queued';
      answers.delete(item.title);
      return { id: item.id, source: item.source, item: item.id, size: 0, status: status(answer) };
    });
    await until;
    await route.fulfill({ json: lines });
  });
  return sent;
}

/** Answers every search of the catalog with the album. */
async function answerCatalog(page: Page): Promise<void> {
  const { releaseMbid, title, artist, artistMbid, date, primaryType } = glassAtlas;
  const found = {
    id: releaseMbid,
    title,
    artist,
    artist_id: artistMbid,
    release_date: date,
    first_release_date: date,
    cover_url: null,
    mbid: releaseMbid,
    release_types: [primaryType],
    provider: 'musicbrainz',
  };
  await page.route('**/api/metadata/search/unified', (route) =>
    route.fulfill({
      json: {
        query: title,
        provider: 'musicbrainz',
        fallback_used: true,
        tracks: [],
        albums: [found],
        artists: [],
      },
    }),
  );
}

/** Searches the album and opens its sources, with the one that has FLAC files first. */
async function openSources(page: Page): Promise<Locator> {
  await answerCatalog(page);
  await performSearch(page, glassAtlas.title, 'ALBUM');
  const row = catalogRow(page, glassAtlas.title);
  await searchTrackSources(row);
  const best = sourceCards(page, 'Soulseek').first();
  await expect(best.getByText('FLAC 16/44.1')).toBeVisible({ timeout: 60_000 });
  return best;
}

/** Finds `score` good sources of the album at each of `services`, once its answer may come. */
async function answerSearch(
  page: Page,
  services: Map<string, { score: number; until?: Promise<void> }>,
): Promise<void> {
  await page.route('**/api/backends/enabled', (route) =>
    route.fulfill({ json: [...services.keys()].map((id) => ({ id })) }),
  );
  await page.route('**/api/download/search/start', async (route) => {
    const { data } = route.request().postDataJSON() as { data: { backend: string } };
    await route.fulfill({ json: data.backend });
  });
  await page.route('**/api/download/search/poll', async (route) => {
    const { input } = route.request().postDataJSON() as { input: { search_id: string } };
    const id = input.search_id;
    const { score, until } = services.get(id)!;
    await until;
    const items = glassAtlas.tracks.map((track) => ({
      id: `${id}/${track.title}.flac`,
      backend: id,
      source: `${id}_peer`,
      title: track.title,
      artist: glassAtlas.artist,
      album: glassAtlas.title,
      size: 1_000_000,
      duration: 200,
      quality: 'FLAC',
      quality_score: 1,
    }));
    const group = {
      source: `${id}_peer`,
      group_id: id,
      title: glassAtlas.title,
      artist: glassAtlas.artist,
      item_count: items.length,
      expected_count: items.length,
      total_size: items.length * 1_000_000,
      quality: 'FLAC',
      score,
      items,
    };
    await route.fulfill({
      json: { search_id: id, groups: [group], has_more: false, state: 'Completed' },
    });
  });
}

/** Stands in for the server on the line that tells of transfers, before the page opens it. */
async function answerTransfers(page: Page): Promise<(event: unknown) => void> {
  const lines: WebSocketRoute[] = [];
  const say = (line: WebSocketRoute, event: unknown) =>
    line.send(Buffer.from(JSON.stringify(event)));
  await page.routeWebSocket(/\/api\/downloads\/updates/, (line) => {
    lines.push(line);
    say(line, { Snapshot: [] });
  });
  return (event) => lines.forEach((line) => say(line, event));
}

/** A promise and what fulfils it. */
function gate(): { until: Promise<void>; open: () => void } {
  let open = () => {};
  const until = new Promise<void>((resolve) => (open = resolve));
  return { until, open };
}

/** The titles of the services from the top of the page down. */
const servicesOf = (page: Page): Promise<string[]> =>
  page
    .getByTestId('source')
    .evaluateAll((cards) =>
      cards.map(
        (card) => /Soulseek|Internet Archive|Direct Connect/.exec(card.textContent ?? '')![0],
      ),
    );

const barOf = (page: Page): Locator => page.getByTestId('download-bar');

const stateOf = (source: Locator, title: string): Locator =>
  source.locator('[data-song]').filter({ hasText: title });

/** Every way to sort or to narrow the sources down. */
const filtersOf = (page: Page): Locator => {
  const options = page.getByTestId('download-options');
  const menus = options.getByRole('button', { name: /^(Filters|Sort)/ });
  return menus.or(options.locator('button[aria-pressed]'));
};

/** Nothing stands between the message and `below` but the gap of a page. */
async function expectMessageAbove(page: Page, below: Locator): Promise<void> {
  const gap = async () => {
    const message = (await page.getByTestId('download-notice').boundingBox())!;
    return (await below.boundingBox())!.y - message.y - message.height;
  };
  await expect.poll(async () => Math.round(await gap())).toBe(16);
}

const playerOf = (page: Page): Locator => page.locator('footer');

/** Whether a tap on the middle of `button` reaches it: nothing lies over it or cuts it off. */
async function expectReachable(button: Locator): Promise<void> {
  const reached = await button.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
    return hit !== null && el.contains(hit);
  });
  expect(reached).toBe(true);
}

for (const { width, height } of [
  { width: 390, height: 844 },
  { width: 1280, height: 800 },
]) {
  test.describe(`at ${width} by ${height}`, () => {
    test.use({ viewport: { width, height } });

    test('a busy source keeps a retry in reach that sends only the song it refused', async ({
      context,
      page,
    }) => {
      await freshSession(context, page, 'options-busy');
      const sent = await answerQueue(page, new Map([[second, 'busy']]));
      const source = await openSources(page);
      await downloadSource(page, source);

      const bar = barOf(page);
      const heading = bar.getByRole('heading', { name: `${titles.length - 1} queued, 1 not sent` });
      await expect(heading).toBeVisible();
      await expect(heading).toBeFocused();
      await expect(bar).toContainText(`The source of ${second} is busy.`);
      await expect(stateOf(source, first)).toContainText('Queued');
      await expect(stateOf(source, second)).toContainText('Busy');
      await expect(source.getByRole('checkbox')).toHaveCount(0);
      // The bar is the only message.
      await expect(page.getByText(/^Queued ".*for download$/)).toHaveCount(0);

      const retry = bar.getByRole('button', { name: 'Retry 1' });
      await expectReachable(retry);
      await page.waitForTimeout(7_000);
      await expect(heading).toBeVisible();
      await expectReachable(retry);

      await page.keyboard.press('Tab');
      await expect(retry).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(page.getByText(album)).toBeVisible();
      await expect(downloadOptions(page)).toHaveCount(0);
      expect(sent.map((items) => items.map((item) => item.title))).toEqual([titles, [second]]);
    });

    test('a song no longer shared comes from another source, and Cancel sends nothing', async ({
      context,
      page,
    }) => {
      await freshSession(context, page, 'options-gone');
      const sent = await answerQueue(page, new Map([[second, 'not shared']]));
      const source = await openSources(page);
      await expect(filtersOf(page).first()).toBeVisible();
      await downloadSource(page, source);

      const bar = barOf(page);
      const other = bar.getByRole('button', { name: 'Choose another source' });
      await expect(bar).toContainText(`${titles.length - 1} queued, 1 needs a source`);
      await expect(bar).toContainText(`${second} is no longer shared.`);
      await expect(bar.getByRole('button', { name: /^Retry/ })).toHaveCount(0);
      // What one source took can not be asked of another.
      const next = sourceCards(page, 'Soulseek').nth(1);
      await next.locator('button[aria-expanded]').first().click();
      await expect(stateOf(next, first)).toContainText('Queued');
      await expect(next.getByRole('checkbox', { name: first })).toHaveCount(0);
      await expect(next.getByRole('checkbox', { name: second })).not.toBeChecked();
      await expectReachable(other);
      await page.waitForTimeout(7_000);
      await expectReachable(other);

      await other.click();
      await expect(page.getByText(`For ${second}`).first()).toBeVisible();
      await expect(filtersOf(page)).toHaveCount(0);
      await expect(page.getByRole('checkbox')).toHaveCount(1);
      await expect(page.getByRole('checkbox', { name: second })).toBeChecked();
      await letDoubleTapPass(page);
      await bar.getByRole('button', { name: 'Cancel' }).click();
      await expect(stateOf(source, second)).toBeFocused();
      await expect(bar).toContainText(`${titles.length - 1} queued, 1 needs a source`);
      expect(sent).toHaveLength(1);

      await letDoubleTapPass(page);
      await other.click();
      await letDoubleTapPass(page);
      await bar.getByRole('button', { name: 'Download (1)' }).click();
      await expect(page.getByText(album)).toBeVisible();
      expect(sent[1]?.map((item) => item.title)).toEqual([second]);
      expect(sent[1]?.[0]?.source).not.toBe(sent[0]?.[0]?.source);
    });

    test('an album its source takes whole closes the page with one message', async ({
      context,
      page,
    }) => {
      await freshSession(context, page, 'options-all');
      const sent = await answerQueue(page, new Map());
      await downloadSource(page, await openSources(page));

      await expect(page.getByText(album)).toBeVisible();
      await expect(downloadOptions(page)).toHaveCount(0);
      expect(sent).toHaveLength(1);
      await page.getByRole('button', { name: 'View transfers' }).click();
      await expect(page.getByTestId('downloads-drawer-panel')).toBeVisible();
    });

    test('a source that refuses every song leaves no way to Transfers', async ({
      context,
      page,
    }) => {
      await freshSession(context, page, 'options-none');
      await answerQueue(page, new Map(titles.map((title) => [title, 'not shared'] as const)));
      await downloadSource(page, await openSources(page));

      const bar = barOf(page);
      await expect(bar.getByRole('heading', { name: 'Nothing was queued' })).toBeVisible();
      await expect(bar).toContainText(`These ${titles.length} songs are no longer shared.`);
      await expect(bar.getByRole('button')).toHaveText(['Choose another source']);
    });
  });
}

test('songs are ticked with the keyboard, and only those are sent', async ({ context, page }) => {
  await freshSession(context, page, 'options-keys');
  const sent = await answerQueue(page, new Map());
  const source = await openSources(page);

  const all = source.getByRole('checkbox', { name: 'Select all' });
  await expect(all).toHaveAttribute('aria-checked', 'false');
  await source.getByRole('checkbox', { name: first }).focus();
  await page.keyboard.press('Space');
  await expect(source.getByRole('checkbox', { name: first })).toBeChecked();
  await expect(all).toHaveAttribute('aria-checked', 'mixed');
  await all.press('Space');
  await expect(all).toHaveAttribute('aria-checked', 'true');
  await all.press('Space');
  await expect(all).toHaveAttribute('aria-checked', 'false');
  await expect(barOf(page).getByRole('button')).toHaveAttribute('aria-disabled', 'true');

  await source.getByRole('checkbox', { name: second }).press('Space');
  await barOf(page).getByRole('button', { name: 'Download (1)' }).press('Enter');
  await expect(page.getByText('Queued 1 track for download')).toBeVisible();
  expect(sent.map((items) => items.map((item) => item.title))).toEqual([[second]]);
  for (const width of [390, 700, 800, 1280]) {
    await page.setViewportSize({ width, height: 844 });
    await expectMessageAbove(page, playerOf(page));
  }
});

test('a page left before the answer says so elsewhere and comes back as it was', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'options-away');
  const { until, open: answer } = gate();
  const sent = await answerQueue(page, new Map([[second, 'not shared']]), until);
  await downloadSource(page, await openSources(page));
  await expect.poll(() => sent.length).toBe(1);

  await page.getByRole('link', { name: 'Library', exact: true }).click();
  await expect(page).toHaveURL(/\/library/);
  await expect(page.getByTestId('download-notice')).toHaveCount(0);
  answer();
  await expect(page.getByTestId('download-notice')).toContainText('1 needs a source');
  await expectMessageAbove(page, playerOf(page));

  await page.getByRole('link', { name: 'Search', exact: true }).click();
  const source = sourceCards(page, 'Soulseek').first();
  await expect(barOf(page)).toContainText(`${second} is no longer shared.`);
  await expect(stateOf(source, first)).toContainText('Queued');
  await expect(source.getByRole('checkbox')).toHaveCount(0);

  await letDoubleTapPass(page);
  await barOf(page).getByRole('button', { name: 'Choose another source' }).click();
  await page.getByRole('link', { name: 'Library', exact: true }).click();
  await page.getByRole('link', { name: 'Search', exact: true }).click();
  await expect(page.getByText(`For ${second}`).first()).toBeVisible();
  await letDoubleTapPass(page);
  await barOf(page).getByRole('button', { name: 'Download (1)' }).click();
  await expect(page.getByText(album)).toBeVisible();
  expect(sent.map((items) => items.map((item) => item.title))).toEqual([titles, [second]]);
});

test('a song whose answer was lost is asked for and not sent again', async ({ context, page }) => {
  // Transfers would tell of the songs as well.
  await answerTransfers(page);
  await freshSession(context, page, 'options-lost');
  // The server gets the songs, and only what it says to that is lost.
  let sent = 0;
  await page.route('**/api/downloads/queue', async (route) => {
    sent += 1;
    expect((await route.fetch()).ok()).toBe(true);
    await route.abort();
  });
  const source = await openSources(page);
  // These downloads are real. Another test looks for the file of the first song.
  const taken = titles.slice(1);
  for (const title of taken) await source.getByRole('checkbox', { name: title }).click();
  const asked = page.waitForResponse('**/api/downloads/sent', { timeout: 60_000 });
  await barOf(page)
    .getByRole('button', { name: `Download (${taken.length})` })
    .click();

  await expect(barOf(page)).toContainText(`${taken.length} not confirmed`);
  await expect(barOf(page).getByRole('button')).toHaveText(['View transfers']);
  for (const title of taken) {
    await expect(source.getByRole('checkbox', { name: title })).toHaveCount(0);
  }
  expect(await (await asked).json()).toEqual(taken.map(() => 'queued'));
  await expect(page.getByText(queued(taken.length))).toBeVisible();
  expect(sent).toBe(1);
});

for (const width of [320, 390, 1280]) {
  test(`better sources that answer later move nothing at ${width}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    await freshSession(context, page, `options-order-${width}`);
    const [better, best] = [gate(), gate()];
    await answerSearch(
      page,
      new Map([
        ['airdcpp', { score: 0.5 }],
        ['archive', { score: 0.7, until: better.until }],
        ['slskd', { score: 0.95, until: best.until }],
      ]),
    );
    await answerCatalog(page);
    await performSearch(page, glassAtlas.title, 'ALBUM');
    await searchTrackSources(catalogRow(page, glassAtlas.title));
    const seen = sourceCards(page, 'Direct Connect');
    const song = seen.getByRole('checkbox', { name: first });
    await song.click();
    const download = barOf(page).getByRole('button', { name: 'Download (1)' });
    await expect(download).toBeVisible();
    const places = async () => [await song.boundingBox(), await download.boundingBox()];
    const before = await places();

    better.open();
    await expect(page.getByTestId('source')).toHaveCount(2);
    expect(await places()).toEqual(before);
    best.open();
    await expect(page.getByTestId('source')).toHaveCount(3);
    await expect(sourceCards(page, 'Soulseek')).toContainText('Best match');
    expect(await places()).toEqual(before);
    expect(await servicesOf(page)).toEqual(['Direct Connect', 'Internet Archive', 'Soulseek']);
  });
}

const words = (locale: string): Record<string, string> =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, 'library.json'), 'utf8'));

/** Opens the sources of the album from the menu of its row, which speaks `locale`. */
async function openSourcesIn(page: Page, locale: string): Promise<void> {
  const say = words(locale);
  const row = page.getByRole('listitem').filter({ hasText: glassAtlas.title }).first();
  const dots = say['search.more_options_for']!.replace('{title}', glassAtlas.title);
  await row.getByRole('button', { name: dots }).click({ timeout: 45_000 });
  await row.getByRole('menuitem', { name: say['search.pick_a_source']! }).click();
}

for (const locale of ['de', 'ru']) {
  test.describe(`four services in ${locale}`, () => {
    test.use({ locale });

    for (const width of [320, 390, 768, 1280]) {
      test(`move nothing when they answer at ${width}`, async ({ context, page }) => {
        await page.setViewportSize({ width, height: 844 });
        await freshSession(context, page, `options-services-${locale}-${width}`);
        const later = ['archive', 'ytdlp', 'slskd'].map((id, nth) => ({
          id,
          score: 0.6 + nth / 10,
          ...gate(),
        }));
        await answerSearch(
          page,
          new Map([{ id: 'airdcpp', score: 0.5 }, ...later].map((one) => [one.id, one])),
        );
        await answerCatalog(page);
        await page.goto(`/search?q=${encodeURIComponent(glassAtlas.title)}&tab=albums`);
        await openSourcesIn(page, locale);
        const song = page.getByTestId('source').first().getByRole('checkbox', { name: first });
        await song.click();
        const options = page.getByTestId('download-options');
        const menu = options.locator('button[aria-haspopup="menu"]').first();
        const download = barOf(page).getByRole('button').first();
        const places = async () => [
          await song.boundingBox(),
          await menu.boundingBox(),
          await download.boundingBox(),
        ];
        const before = await places();
        expect(before).not.toContain(null);

        for (const [nth, one] of later.entries()) {
          one.open();
          await expect(page.getByTestId('source')).toHaveCount(nth + 2);
          expect(await places(), `after ${one.id}`).toEqual(before);
        }
        const last = options.locator('button[aria-pressed]').last();
        if (width >= 768) {
          await last.click();
          await expect(page.getByTestId('source')).toHaveCount(1);
        }
        await expectReachable(menu);
      });
    }
  });
}

test.describe('five services in de', () => {
  test.use({ locale: 'de' });

  /** How much of `service` the row cuts off or fades, in pixels. */
  const hidden = (service: Locator): Promise<number> =>
    service.evaluate((at) => {
      const row = at.parentElement!;
      const [box, all] = [at.getBoundingClientRect(), row.getBoundingClientRect()];
      const more = row.scrollWidth - row.clientWidth - row.scrollLeft;
      const fade = Math.min(Math.max(more, 0), 40);
      return Math.round(Math.max(all.left - box.left, box.right - all.right + fade, 0));
    });

  for (const width of [768, 1280]) {
    test(`are all in reach of the keyboard and the wheel at ${width}`, async ({
      context,
      page,
    }) => {
      await page.setViewportSize({ width, height: 700 });
      await freshSession(context, page, `options-five-${width}`);
      const ids = ['airdcpp', 'archive', 'ytdlp', 'slskd', 'gdstudio'];
      await answerSearch(page, new Map(ids.map((id, nth) => [id, { score: 0.5 + nth / 10 }])));
      await answerCatalog(page);
      await page.goto(`/search?q=${encodeURIComponent(glassAtlas.title)}&tab=albums`);
      await openSourcesIn(page, 'de');
      await expect(page.getByTestId('source')).toHaveCount(5);
      const services = page.getByTestId('download-options').locator('button[aria-pressed]');
      await expect(services).toHaveCount(6);

      await services.first().focus();
      for (const key of ['Tab', 'Shift+Tab']) {
        for (let nth = 0; nth < 5; nth += 1) {
          await page.keyboard.press(key);
          const at = page.locator('button[aria-pressed]:focus');
          await expect.poll(() => hidden(at), `${key} ${nth + 1}`).toBe(0);
        }
      }

      const row = services.first().locator('..');
      const left = () => row.evaluate((at) => at.scrollLeft);
      const end = await row.evaluate((at) => at.scrollWidth - at.clientWidth);
      const song = page.getByTestId('source').last();
      const top = async () => (await song.boundingBox())!.y;
      await services.nth(1).hover();
      const before = await top();
      expect(end).toBeGreaterThan(0);
      while ((await left()) < end - 1) {
        expect(await top()).toBe(before);
        const at = await left();
        await page.mouse.wheel(0, 60);
        await expect.poll(left).toBeGreaterThan(at);
      }
      expect(await hidden(services.last())).toBe(0);
      await page.mouse.wheel(0, 60);
      await expect.poll(top).toBeLessThan(before);

      await services.last().click();
      await expect(page.getByTestId('source')).toHaveCount(1);
      await letDoubleTapPass(page);
      await page.getByRole('button', { name: words('de')['modal.back']!, exact: true }).click();
      await expect(page.getByTestId('download-options')).toHaveCount(0);
      await openSourcesIn(page, 'de');
      await expect(services.last()).toHaveAttribute('aria-pressed', 'true');
      await expect.poll(() => hidden(services.last())).toBe(0);
    });
  }
});

/** Sends the missing song from another source. Its answer waits. */
async function sendElsewhere(page: Page, answer: Answer): Promise<() => void> {
  const { until, open } = gate();
  await answerQueue(page, new Map([[second, 'not shared']]));
  await downloadSource(page, await openSources(page));
  await page.unroute('**/api/downloads/queue');
  await answerQueue(page, new Map([[second, answer]]), until);

  const bar = barOf(page);
  await expect(bar.getByRole('button', { name: 'Choose another source' })).toBeVisible();
  await letDoubleTapPass(page);
  await bar.getByRole('button', { name: 'Choose another source' }).click();
  await letDoubleTapPass(page);
  await bar.getByRole('button', { name: 'Download (1)' }).click();
  return open;
}

test('the arrow leaves while a song is sent, and the answer still counts', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'options-arrow');
  const answer = await sendElsewhere(page, 'queued');
  await page.getByRole('button', { name: 'Back', exact: true }).click();
  await expect(page.getByText(`For ${second}`)).toHaveCount(0);
  await expect(stateOf(sourceCards(page, 'Soulseek').first(), second)).toBeFocused();
  answer();
  await expect(page.getByText(album)).toBeVisible();
  await expect(downloadOptions(page)).toHaveCount(0);
});

test('Cancel waits for the answer', async ({ context, page }) => {
  await freshSession(context, page, 'options-cancel');
  const open = await sendElsewhere(page, 'not shared');
  const bar = barOf(page);
  const cancel = bar.getByRole('button', { name: 'Cancel' });
  await expect(cancel).toHaveAttribute('aria-disabled', 'true');
  await cancel.click({ force: true });
  await expect(page.getByText(`For ${second}`).first()).toBeVisible();
  open();
  // Its result gets the focus, and not the title of the page that comes back.
  const heading = bar.getByRole('heading', { name: '1 needs a source' });
  await expect(heading).toBeFocused();
  await page.waitForTimeout(700);
  await expect(heading).toBeFocused();
});

test('a tap too soon does nothing, and the time starts again with it', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'options-double-tap');
  const sent = await answerQueue(page, new Map([[second, 'not shared']]));
  await downloadSource(page, await openSources(page));
  const bar = barOf(page);
  await expect(bar.getByRole('button', { name: 'Choose another source' })).toBeVisible();
  await letDoubleTapPass(page);
  // Four taps, 300 ms apart, on one place.
  await bar.evaluate(async (at) => {
    for (let tap = 0; tap < 4; tap += 1) {
      at.querySelector('button')!.click();
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  });
  await expect(page.getByText(`For ${second}`).first()).toBeVisible();
  expect(sent).toHaveLength(1);
  await letDoubleTapPass(page);
  await bar.getByRole('button', { name: 'Download (1)' }).click();
  await expect.poll(() => sent.length).toBe(2);
});

test('the same direct search again does not offer a queued song', async ({ context, page }) => {
  await freshSession(context, page, 'options-direct-again');
  const sent = await answerQueue(page, new Map());
  await openSoulseekSearch(page);
  await page.getByRole('button', { name: /^Direct search/ }).click();
  const field = page.locator('#search-query');
  const search = async (text: string) => {
    await field.fill(text);
    await field.press('Enter');
    const best = sourceCards(page, 'Soulseek').first();
    await expect(best).toBeVisible({ timeout: 60_000 });
    return best;
  };
  const source = await search(glassAtlas.title);
  const head = source.locator('button[aria-expanded]').first();
  if ((await head.getAttribute('aria-expanded')) === 'false') await head.click();
  await source.getByRole('checkbox', { name: first }).click();
  await barOf(page).getByRole('button', { name: 'Download (1)' }).click();
  await expect(stateOf(source, first)).toContainText('Queued');
  await letDoubleTapPass(page);

  const again = await search(glassAtlas.title);
  await expect(stateOf(again, first)).toContainText('Queued');
  await expect(again.getByRole('checkbox', { name: first })).toHaveCount(0);
  await downloadSource(page, again);
  await expect.poll(() => sent.length).toBe(2);
  const [once = [], rest = []] = sent.map((items) => items.map((item) => item.title));
  expect(once).toEqual([expect.stringContaining(first)]);
  expect(rest).toHaveLength(titles.length - 1);
  expect(rest).not.toContain(once[0]);
});

test('the search field gets the focus when the way in is gone', async ({ context, page }) => {
  await freshSession(context, page, 'options-focus');
  await openSources(page);
  // The view around the page has nothing to open it with any more.
  await page.route('**/api/metadata/search/**', (route) => route.abort());
  await page.getByRole('link', { name: 'Library', exact: true }).click();
  await expect(page).toHaveURL(/\/library/);
  await page.getByRole('link', { name: 'Search', exact: true }).click();
  await page.getByRole('button', { name: 'Back', exact: true }).click();
  await expect(downloadOptions(page)).toHaveCount(0);
  await expect(page.locator('#search-query')).toBeFocused();
});

test('a pressed button gets the focus back where a press gives none', async ({ context, page }) => {
  // As in Safari.
  await page.addInitScript(() => {
    document.addEventListener('mousedown', (press) => {
      if ((press.target as Element).closest('button')) press.preventDefault();
    });
  });
  await freshSession(context, page, 'options-pressed');
  await openSources(page);
  await page.getByRole('button', { name: 'Back', exact: true }).click();
  const dots = catalogRow(page, glassAtlas.title).getByRole('button', { name: /^More options/ });
  await expect(dots).toBeFocused();
});

/** On a phone they are in the menu of the header. */
async function openFromHeader(page: Page, name: RegExp): Promise<void> {
  await page.getByRole('banner').getByRole('button', { name: /^More/ }).click();
  await page.getByRole('menuitem', { name }).click();
}

async function press(page: Page, name: string | RegExp): Promise<void> {
  await page.getByRole('button', { name }).filter({ visible: true }).first().click();
}

const layers: Record<string, (page: Page) => Promise<void>> = {
  'Now Playing': (page) => press(page, 'Expand Now Playing'),
  'the queue': async (page) => {
    await press(page, 'Expand Now Playing');
    await press(page, /Queue/);
  },
  Transfers: (page) => openFromHeader(page, /^Transfers/),
  Notifications: (page) => openFromHeader(page, /^Notifications/),
};

for (const [over, open] of Object.entries(layers)) {
  test(`a message does not lie over ${over}`, async ({ context, page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await answerTransfers(page);
    await freshSession(context, page, 'options-below');
    await answerQueue(page, new Map());
    await downloadSource(page, await openSources(page));
    const message = page.getByTestId('download-notice');
    await expect(message).toBeVisible();
    const isInFront = () =>
      message.evaluate((el) => {
        const { left, top, width, height } = el.getBoundingClientRect();
        const at = [0.1, 0.3, 0.5, 0.7, 0.9];
        return at.some((x) =>
          at.some((y) =>
            el.contains(document.elementFromPoint(left + width * x, top + height * y)),
          ),
        );
      });
    expect(await isInFront()).toBe(true);
    await open(page);
    const layer = page.getByRole('dialog').filter({ visible: true });
    await expect(layer).toBeVisible();
    // It may still slide in.
    await expect.poll(isInFront).toBe(false);
    if (over === 'Now Playing') await expectReachable(layer.getByRole('slider').first());
    // Its time goes on.
    await expect(message).toHaveCount(0, { timeout: 8_000 });
  });
}

test('the reason in the window for one song stands below its sources', async ({
  context,
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const tell = await answerTransfers(page);
  await freshSession(context, page, 'options-one-song');
  await answerQueue(page, new Map([[first, 'not shared']]));
  await page.route('**/api/acquire-and-play', (route) =>
    route.fulfill({
      json: {
        request_id: 'r1',
        status: { kind: 'started', batch_id: 'b1', job_id: 'j1', backend_ids: ['slskd'] },
      },
    }),
  );
  await answerCatalog(page);
  await performSearch(page, glassAtlas.title, 'ALBUM');
  const row = catalogRow(page, glassAtlas.title);
  await row.getByRole('button', { name: glassAtlas.title, exact: true }).click();
  await page.getByRole('button', { name: `Download and play ${first}` }).click();
  const found = (nth: number) => ({
    source: `peer ${nth}`,
    group_id: `g${nth}`,
    title: glassAtlas.title,
    artist: glassAtlas.artist,
    item_count: 1,
    expected_count: 1,
    total_size: 1_000_000,
    quality: 'FLAC',
    score: 0.5,
    items: [
      {
        id: `${nth}.flac`,
        backend: 'slskd',
        source: `peer ${nth}`,
        title: first,
        artist: glassAtlas.artist,
        album: glassAtlas.title,
        size: 1_000_000,
        duration: 200,
        quality: 'FLAC',
        quality_score: 1,
      },
    ],
  });
  tell({
    AcquireAndPlay: {
      request_id: 'r1',
      artist: glassAtlas.artist,
      title: first,
      recording_mbid: null,
      stage: {
        stage: 'needs_manual_choice',
        search_id: 's1',
        results: [found(1), found(2)],
        best_score: 0.5,
        threshold: 0.8,
      },
    },
  });
  await openFromHeader(page, /^Transfers/);
  await page.getByRole('button', { name: /^Pick source/i }).click();
  const downloads = page.getByRole('dialog').getByRole('button', { name: /^Download/ });
  await downloads.first().click();
  const reason = page.getByRole('status').filter({ hasText: 'no longer shared' });
  await expect(reason).toBeVisible();
  const last = (await downloads.last().boundingBox())!;
  expect((await reason.boundingBox())!.y).toBeGreaterThan(last.y + last.height);
});

test('an answer after signing out leaves the app awake', async ({ context, page }) => {
  await freshSession(context, page, 'options-signed-out');
  const { until, open } = gate();
  const sent = await answerQueue(page, new Map([[second, 'not shared']]), until);
  await downloadSource(page, await openSources(page));
  await expect.poll(() => sent.length).toBe(1);
  const failures: string[] = [];
  page.on('pageerror', (error) => failures.push(error.message));
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  open();
  await page.waitForTimeout(1_500);
  await page.getByPlaceholder('Enter username').fill('someone');
  await page.getByPlaceholder('Enter password').fill('wrong');
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await expect(page.getByRole('alert')).toHaveText('Invalid username or password');
  expect(failures).toEqual([]);
});

test('the sources of a direct search stay where they are when it ends', async ({ context, page }) => {
  await freshSession(context, page, 'options-direct-place');
  const { until, open } = gate();
  await answerSearch(
    page,
    new Map([
      ['archive', { score: 0.7 }],
      ['slskd', { score: 0.5, until }],
    ]),
  );
  await openSoulseekSearch(page);
  await page.getByRole('button', { name: /^Direct search/ }).click();
  const field = page.locator('#search-query');
  await field.fill(glassAtlas.title);
  await field.press('Enter');
  const count = page.locator('#download-options-count');
  await expect(page.getByTestId('source')).toHaveCount(1);
  await expect(count).toContainText('Searching');
  const place = async () => {
    const [line, source] = [count, page.getByTestId('source').first()];
    return [await line.boundingBox(), (await source.boundingBox())!.y];
  };
  const before = await place();
  open();
  await expect(page.getByTestId('source')).toHaveCount(2);
  await expect(count).not.toContainText('Searching');
  expect(await place()).toEqual(before);
});

test('the message of a direct search stands above the player', async ({ context, page }) => {
  // Taller than the page, which then has room below its sources.
  await page.setViewportSize({ width: 1280, height: 1400 });
  await freshSession(context, page, 'options-direct');
  await answerQueue(page, new Map());
  await openSoulseekSearch(page);
  await page.getByRole('button', { name: /^Direct search/ }).click();
  const field = page.locator('#search-query');
  await field.fill(glassAtlas.title);
  await field.press('Enter');
  const best = sourceCards(page, 'Soulseek').first();
  await expect(best).toBeVisible({ timeout: 60_000 });
  const bar = await barOf(page).boundingBox();
  await downloadSource(page, best);
  await expect(page.getByTestId('download-notice')).toBeVisible();
  await expectMessageAbove(page, barOf(page));
  expect(await barOf(page).boundingBox()).toEqual(bar);
  await page.getByRole('button', { name: 'Direct search, back to search', exact: true }).click();
  await expectMessageAbove(page, playerOf(page));
});

test.describe('with text twice as large', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

  test('the page fits a phone and its buttons stay in reach', async ({ context, page }) => {
    await freshSession(context, page, 'options-large');
    await answerQueue(
      page,
      new Map([
        [first, 'not shared'],
        [second, 'busy'],
      ]),
    );
    const source = await openSources(page);
    const name = source.getByText(first, { exact: true });
    const before = (await name.boundingBox())!.height;
    await page.addStyleTag({ content: 'html { -webkit-text-size-adjust: 200% !important; }' });
    expect((await name.boundingBox())!.height).toBeGreaterThan(before * 1.5);
    const overflow = () =>
      page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(await overflow()).toBeLessThanOrEqual(0);

    await downloadSource(page, source);
    const bar = barOf(page);
    await expect(bar).toContainText('2 not sent');
    for (const button of await bar.getByRole('button').all()) {
      await expectReachable(button);
    }
    expect(await overflow()).toBeLessThanOrEqual(0);
  });
});
