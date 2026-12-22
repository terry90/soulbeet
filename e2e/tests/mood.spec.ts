// Play a mood: the count, the songs and Play mix belong to the filters on the screen, whatever
// order the answers come in, and nothing starts twice or behind the listener's back.

import { type BrowserContext, expect, type Page, type Route, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';

type Filter = { energy_max?: number; energy_min?: number; rotation?: string };
type Ask = { filter: Filter; limit: number; reply: (count: number, title?: string) => Promise<void>; fail: () => Promise<void> };

const preset = (id: string, title: string, filter: Record<string, unknown>) =>
  ({ id, title, subtitle: '', filter: { feels: [], styles: [], rotation: 'all_library', ...filter } });

const capabilities = {
  tier: 'full_audio', analyzed_tracks: 2384, full_profile_tracks: 2384, total_tracks: 2384,
  indexing_active: false, status_note: null,
  available_styles: [{ label: 'Dream Pop', track_count: 288 }],
  available_decades: [{ decade: 1990, label: '1990s', start_year: 1990, end_year: 1999, track_count: 342 }],
  presets: [
    preset('late_night_calm', 'Late Night Calm', { energy_max: 45 }),
    preset('upbeat_sunny', 'Upbeat & Sunny', { energy_min: 60 }),
    preset('focus_instrumental', 'Focus Instrumental', { energy_min: 15, energy_max: 65 }),
    preset('deep_cuts', 'Deep Cuts', { rotation: 'rediscover' }),
  ],
};

const song = (id: string, title: string) => ({
  song_id: id, discovery_track_id: null, artist: 'Hollow Pines', title, album: 'Night Garden', duration_s: 252,
  owned: true, rating: 0, starred: false, reason: null, culture_bucket: null, suffix: 'flac', content_type: 'audio/flac',
});

const answer = (route: Route, count: number, title: string) => route.fulfill({
  json: {
    matching_count: count, eligible_total: 2384, tier: 'full_audio', summary: '', summary_tags: [], generated_title: '',
    tracks: count ? [song('song-moth', title), song('song-wisteria', 'Wisteria')] : [],
  },
});

/** Opens Play a mood with every question of the page in the hands of the test. */
async function openMood(context: BrowserContext, page: Page): Promise<Ask[]> {
  const asks: Ask[] = [];
  await page.route('**/api/vibe/capabilities', (route) => route.fulfill({ json: capabilities }));
  await page.route('**/api/vibe/preview', (route) => {
    const raw = route.request().postDataJSON() as { req?: { filter: Filter; limit: number } } & { filter: Filter; limit: number };
    const { filter, limit } = raw.req ?? raw;
    asks.push({
      filter,
      limit,
      reply: (count, title = 'Moth Lantern') => answer(route, count, title),
      fail: () => route.fulfill({ status: 503, body: 'busy' }),
    });
  });
  await freshSession(context, page, 'mood');
  await page.goto('/discover?panel=mood');
  await expect.poll(() => asks.length).toBe(1);
  return asks;
}

const last = (asks: Ask[]): Ask => asks[asks.length - 1]!;
const panel = (page: Page) => page.getByTestId('mood-panel');
const main = (page: Page) => page.getByTestId('mood-main').filter({ visible: true });
const choose = (page: Page, mood: string) => page.getByRole('button', { name: `Select ${mood}` }).click();
const player = (page: Page) => page.getByRole('contentinfo', { name: 'Audio player' });

test('a late answer never changes the count of newer filters', async ({ context, page }) => {
  const asks = await openMood(context, page);
  await last(asks).reply(2384);
  await expect(panel(page)).toContainText('2,384 songs match');

  await choose(page, 'Late Night Calm');
  await expect.poll(() => asks.length).toBe(2);
  await choose(page, 'Upbeat & Sunny');
  await expect.poll(() => asks.length).toBe(3);
  expect(asks[1]!.filter.energy_max).toBe(45);
  expect(asks[2]!.filter.energy_min).toBe(60);
  await expect(main(page)).toHaveAttribute('aria-disabled', 'true');

  await asks[2]!.reply(61, 'Paper Boats');
  await expect(panel(page)).toContainText('61 songs match');
  await asks[1]!.reply(142);
  await page.waitForTimeout(400);
  await expect(panel(page)).toContainText('61 songs match');
  await expect(page.getByTestId('mood-samples')).toContainText('Paper Boats');

  await main(page).click();
  await expect.poll(() => asks.length).toBe(4);
  expect(last(asks).limit).toBe(50);
  expect(last(asks).filter.energy_min).toBe(60);
});

test('a failed count keeps the changes, holds Play mix back and offers Retry', async ({ context, page }) => {
  const asks = await openMood(context, page);
  await last(asks).reply(2384);
  await choose(page, 'Late Night Calm');
  await expect.poll(() => asks.length).toBe(2);
  await last(asks).fail();
  await expect(panel(page)).toContainText('Your changes are still here');
  await expect(panel(page)).toContainText('Last preview: 2,384 songs');
  await expect(page.getByRole('button', { name: 'Select Late Night Calm' })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: /Moth Lantern/ }).click({ force: true });
  await expect(player(page)).not.toContainText('Moth Lantern');

  await main(page).click();
  await expect.poll(() => asks.length).toBe(3);
  expect(last(asks).limit).not.toBe(50);
  await last(asks).reply(0);
  await expect(panel(page)).toContainText('No songs match');
  await main(page).click();
  await expect.poll(() => asks.length).toBe(4);
  expect(last(asks).filter.energy_max).toBeUndefined();
  await last(asks).reply(2384);
  await expect(main(page)).toHaveAccessibleName('Play mix');
});

test('two quick presses start one mix, and a song started meanwhile stays', async ({ context, page }) => {
  const asks = await openMood(context, page);
  await last(asks).reply(142);
  await expect(panel(page)).toContainText('142 songs match');
  await main(page).dblclick();
  await expect(main(page)).toHaveAccessibleName(/Starting/);
  await page.waitForTimeout(300);
  expect(asks.filter((ask) => ask.limit === 50)).toHaveLength(1);

  await page.getByRole('button', { name: 'Play Wisteria' }).click();
  await expect(player(page)).toContainText('Wisteria');
  await last(asks).reply(142, 'Moth Lantern');
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await expect(player(page)).toContainText('Wisteria');
  await expect(player(page)).not.toContainText('Moth Lantern');

  await main(page).click();
  await expect.poll(() => asks.filter((ask) => ask.limit === 50).length).toBe(2);
  await last(asks).reply(142, 'Moth Lantern');
  await expect(player(page)).toContainText('Moth Lantern');
});

for (const size of [{ width: 390, height: 844 }, { width: 320, height: 640 }]) {
  test.describe(`${size.width} wide`, () => {
    test.use({ viewport: size, hasTouch: true });

    test('the bar rests on the player and keeps its places in every state', async ({ context, page }) => {
      const asks = await openMood(context, page);
      const bar = page.getByTestId('mood-bar');
      await last(asks).reply(142);
      await expect(bar).toContainText('142 songs match');
      const places = async () => {
        const [whole, button, above] = await Promise.all([
          bar.boundingBox(), main(page).boundingBox(), player(page).boundingBox(),
        ]);
        expect(Math.abs(whole!.y + whole!.height - above!.y)).toBeLessThanOrEqual(1);
        return { whole, button };
      };
      const settled = await places();
      expect(settled.whole!.height).toBeCloseTo(72, 0);
      expect(settled.button!.height).toBeGreaterThanOrEqual(48);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);

      await choose(page, 'Upbeat & Sunny');
      await expect.poll(() => asks.length).toBe(2);
      await expect(bar).toContainText('Last preview: 142 songs');
      expect(await places()).toEqual(settled);
      await last(asks).reply(61);
      await expect(bar).toContainText('61 songs match');
      await main(page).click();
      await expect(main(page)).toHaveAccessibleName(/Starting/);
      expect(await places()).toEqual(settled);
      await last(asks).fail();
      await expect(main(page)).toHaveAccessibleName('Play mix');
      await expect(bar).toContainText('61 songs match');
    });
  });
}
