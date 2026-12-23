// The Download options page after the server answered: each song says what became of it, the bar
// offers only what still helps, and a second request holds only the songs that are left. The
// sources are the ones the slskd double finds; the answers to the queue request are made up here,
// so that every reason can be shown. So is the album the catalog finds: the server asks MusicBrainz
// once a second at most, and with several tests at a time the page would give up waiting.

import type { Locator, Page } from '@playwright/test';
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

test.describe.configure({ timeout: 180_000 });

const titles = glassAtlas.tracks.map((track) => track.title);
const [first, second] = titles as [string, string];
const album = `Queued "${glassAtlas.title}" (${titles.length} tracks) for download`;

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
  let answer = () => {};
  const until = new Promise<void>((resolve) => (answer = resolve));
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
  await freshSession(context, page, 'options-lost');
  let sent = 0;
  await page.route('**/api/downloads/queue', async (route) => {
    sent += 1;
    await route.abort();
  });
  let known: string | null = null;
  await page.route('**/api/downloads/sent', async (route) => {
    const { req } = route.request().postDataJSON() as { req: { files: unknown[] } };
    await route.fulfill(known === null ? { status: 500 } : { json: req.files.map(() => known) });
  });
  const source = await openSources(page);
  await downloadSource(page, source);

  await expect(barOf(page)).toContainText(`${titles.length} not confirmed`);
  await expect(barOf(page).getByRole('button')).toHaveText(['View transfers']);
  await expect(source.getByRole('checkbox')).toHaveCount(0);
  known = 'queued';
  await expect(page.getByText(album)).toBeVisible({ timeout: 60_000 });
  expect(sent).toBe(1);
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
