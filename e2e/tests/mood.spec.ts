// Play a mood: the count, the songs and Play mix belong to the filters on the screen, whatever
// order the answers come in, and nothing starts twice or behind the listener's back.

import { type Browser, type BrowserContext, expect, type Page, type Route, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { freshSession, loginViaApi, type TestUser } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

// A device that is controlled from another one plays without a press of its own.
test.use({ launchOptions: { args: ['--autoplay-policy=no-user-gesture-required'] } });

type Filter = { energy_max?: number; energy_min?: number; rotation?: string };
type Ask = {
  filter: Filter;
  limit: number;
  reply: (count: number, ...titles: string[]) => Promise<void>;
  empty: () => Promise<void>;
  fail: () => Promise<void>;
};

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

const song = (title: string) => ({
  song_id: `song-${title.toLowerCase().replaceAll(' ', '-')}`, discovery_track_id: null, artist: 'Hollow Pines', title, album: 'Night Garden', duration_s: 252,
  owned: true, rating: 0, starred: false, reason: null, culture_bucket: null, suffix: 'flac', content_type: 'audio/flac',
});

const answer = (route: Route, count: number, titles: string[], library = 2384) => route.fulfill({
  json: {
    matching_count: count, eligible_total: library, tier: 'full_audio', summary: '', summary_tags: [], generated_title: '',
    tracks: count ? titles.map(song) : [],
  },
});

/** Three minutes of silence. */
const silence = (() => {
  const rate = 8000;
  const samples = Buffer.alloc(rate * 180, 128);
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(36 + samples.length, 4);
  head.write('WAVEfmt ', 8);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20);
  head.writeUInt16LE(1, 22);
  head.writeUInt32LE(rate, 24);
  head.writeUInt32LE(rate, 28);
  head.writeUInt16LE(1, 32);
  head.writeUInt16LE(8, 34);
  head.write('data', 36);
  head.writeUInt32LE(samples.length, 40);
  return Buffer.concat([head, samples]);
})();

const known = ['Moth Lantern', 'Wisteria', 'Quiet Antenna', 'Paper Boats'];

/** Songs can be heard, although this listener has no music server. */
async function withSound(page: Page) {
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: '/api/navidrome-proxy', username: 'listener', subsonic_salt: 'salt', subsonic_token: 'token',
      api_version: '1.16.1', client_name: 'e2e', server_version: null,
    };
    await route.fulfill({ response, json: { ...(await response.json()), navidrome } });
  });
  await page.route('**/api/navidrome-proxy/rest/**', (route) => {
    const asked = new URL(route.request().url());
    if (asked.pathname.includes('/rest/stream')) return route.fulfill({ body: silence, contentType: 'audio/wav' });
    const id = asked.searchParams.get('id') ?? '';
    // Another device is only told which songs to play.
    const named = known.find((title) => song(title).song_id === id);
    const found = named && asked.pathname.includes('/rest/getSong')
      ? { song: { id, title: named, artist: 'Hollow Pines', album: 'Night Garden', duration: 180, suffix: 'flac' } }
      : {};
    return route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...found } } });
  });
}

/** Every question of the page is in the hands of the test. */
async function takeQuestions(page: Page): Promise<Ask[]> {
  const asks: Ask[] = [];
  await page.route('**/api/vibe/capabilities', (route) => route.fulfill({ json: capabilities }));
  await page.route('**/api/vibe/preview', (route) => {
    const raw = route.request().postDataJSON() as { req?: { filter: Filter; limit: number } } & { filter: Filter; limit: number };
    const { filter, limit } = raw.req ?? raw;
    asks.push({
      filter,
      limit,
      reply: (count, ...titles) => answer(route, count, titles.length ? titles : ['Moth Lantern', 'Wisteria']),
      empty: () => answer(route, 0, [], 0),
      fail: () => route.fulfill({ status: 503, body: 'busy' }),
    });
  });
  return asks;
}

async function goToMood(page: Page, asks: Ask[]) {
  await page.goto('/discover?panel=mood');
  // The first page of a new listener comes late on a busy computer.
  await expect.poll(() => asks.length, { timeout: 30_000 }).toBe(1);
}

async function openMood(context: BrowserContext, page: Page): Promise<{ asks: Ask[]; user: TestUser }> {
  const asks = await takeQuestions(page);
  const { user } = await freshSession(context, page, 'mood');
  await goToMood(page, asks);
  return { asks, user };
}

/** The same listener on a second device. */
async function openKitchen(browser: Browser, user: TestUser) {
  const context = await browser.newContext();
  await loginViaApi(context, user);
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem('soulbeet.connect.device_name', 'Kitchen'));
  await withSound(page);
  const asks = await takeQuestions(page);
  await goToMood(page, asks);
  await last(asks).reply(142);
  await expect(panel(page)).toContainText('142 songs match');
  return { context, page };
}

async function controlKitchen(page: Page) {
  const devices = await openDevices(page);
  await devices.getByRole('listitem').filter({ hasText: 'Kitchen' }).getByRole('button').first().click();
  await expect(devices.getByText('You control it from here').filter({ visible: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(devices).toHaveCount(0);
}

async function openDevices(page: Page) {
  await page.getByRole('button', { name: 'Devices', exact: true }).filter({ visible: true }).first().click();
  return page.getByRole('dialog', { name: 'Devices' });
}

const last = (asks: Ask[]): Ask => asks[asks.length - 1]!;
const panel = (page: Page) => page.getByTestId('mood-panel');
const main = (page: Page) => page.getByTestId('mood-main').filter({ visible: true });
const choose = (page: Page, mood: string) => page.getByRole('button', { name: `Select ${mood}` }).click();
const player = (page: Page) => page.getByRole('contentinfo', { name: 'Audio player' });

/** Long enough that the next press at the same place counts as a new one. */
const pause = (page: Page) => page.waitForTimeout(600);

/** Presses Play mix and leaves the question for its songs open. */
async function startMix(page: Page, asks: Ask[]): Promise<Ask> {
  const before = asks.length;
  await pause(page);
  await main(page).click();
  await expect.poll(() => asks.length).toBe(before + 1);
  expect(last(asks).limit).toBe(50);
  return last(asks);
}

test('only the hovered, focused or playing mood moves and reduced motion clears it', async ({ context, page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await withSound(page);
  const { asks } = await openMood(context, page);
  await last(asks).reply(142);
  await expect(panel(page)).toContainText('142 songs match');

  const mood = page.getByTestId('mood-card').filter({ hasText: 'Late Night Calm' });
  const button = mood.getByRole('button', { name: 'Play Late Night Calm' });
  const art = mood.locator('canvas');
  const frame = () => art.evaluate((node: HTMLCanvasElement) => node.toDataURL());
  const lit = () => page.getByTestId('mood-card').locator('canvas').evaluateAll(nodes =>
    nodes.filter(node => {
      const canvas = node as HTMLCanvasElement;
      return canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data.some(value => value > 0);
    }).map(node => (node as HTMLCanvasElement).dataset.mixSleeve));

  await button.scrollIntoViewIfNeeded();
  await page.mouse.move(1, 1);
  await expect.poll(lit).toEqual([]);
  const bounds = await button.boundingBox();
  await button.hover();
  await expect.poll(lit).toEqual(['late_night']);
  const first = await frame();
  await expect.poll(frame).not.toBe(first);
  expect(await button.boundingBox()).toEqual(bounds);
  await page.mouse.move(1, 1);
  await expect.poll(lit).toEqual([]);

  await mood.getByRole('button', { name: 'Select Late Night Calm' }).focus();
  await page.keyboard.press('Tab');
  await expect(button).toBeFocused();
  await expect.poll(lit).toEqual(['late_night']);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect.poll(lit).toEqual([]);
  await button.blur();
  await page.emulateMedia({ reducedMotion: 'no-preference' });

  await button.click();
  await page.mouse.move(1, 1);
  await expect.poll(() => asks.some(ask => ask.limit === 50)).toBe(true);
  await asks.find(ask => ask.limit === 50)!.reply(142, 'Moth Lantern');
  await expect(player(page)).toContainText('Moth Lantern');
  await expect(art).toHaveAttribute('data-mix-active', 'true');
  await expect.poll(lit).toEqual(['late_night']);
  await pause(page);
  await mood.getByRole('button', { name: /Pause/ }).click();
  await page.mouse.move(1, 1);
  await expect(art).toHaveAttribute('data-mix-active', 'false');
  await expect.poll(lit).toEqual([]);
});


test('a late answer never changes the count of newer filters', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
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

  await startMix(page, asks);
  expect(last(asks).filter.energy_min).toBe(60);
});

test('a failed count keeps the changes, holds Play mix back and offers Retry', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
  await last(asks).reply(2384);
  await choose(page, 'Late Night Calm');
  await expect.poll(() => asks.length).toBe(2);
  await last(asks).fail();
  await expect(panel(page)).toContainText('Your changes are still here');
  await expect(panel(page)).toContainText('Last preview: 2,384 songs');
  await expect(page.getByRole('button', { name: 'Select Late Night Calm' })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: /Moth Lantern/ }).click({ force: true });
  await pause(page);
  await expect(player(page)).not.toContainText('Moth Lantern');

  await main(page).click();
  await expect.poll(() => asks.length).toBe(3);
  expect(last(asks).limit).not.toBe(50);
  await last(asks).reply(0);
  await expect(panel(page)).toContainText('No songs match');
  await pause(page);
  await main(page).click();
  await expect.poll(() => asks.length).toBe(4);
  expect(last(asks).filter.energy_max).toBeUndefined();
  await last(asks).reply(2384);
  await expect(main(page)).toHaveAccessibleName('Play mix');
});

test('two quick presses start one mix, and a song started meanwhile stays', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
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

  await (await startMix(page, asks)).reply(142, 'Moth Lantern');
  await expect(player(page)).toContainText('Moth Lantern');
});

test('what the listener does in the queue while a mix starts stays', async ({ context, page }) => {
  await withSound(page);
  const { asks } = await openMood(context, page);
  await last(asks).reply(142);
  await (await startMix(page, asks)).reply(142, 'Moth Lantern', 'Wisteria', 'Quiet Antenna');
  await expect(player(page)).toContainText('Moth Lantern');
  await page.keyboard.press('q');
  // Endless can suggest a different song with the same title as one in this mix.
  const upNext = page.getByRole('list', { name: 'Up next', exact: true });
  const inQueue = (name: string) => upNext.getByRole('button', { name, exact: true });
  await expect(inQueue('Play Quiet Antenna')).toBeVisible();

  let late = await startMix(page, asks);
  await inQueue('Play Wisteria').click();
  await expect(player(page)).toContainText('Wisteria');
  await late.reply(142, 'Paper Boats');
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await pause(page);
  await expect(player(page)).toContainText('Wisteria');

  late = await startMix(page, asks);
  await inQueue('Play Quiet Antenna').hover();
  await inQueue('Remove Quiet Antenna from queue').click();
  await expect(inQueue('Play Quiet Antenna')).toHaveCount(0);
  await late.reply(142, 'Paper Boats');
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await pause(page);
  await expect(player(page)).toContainText('Wisteria');
});

test('a late mix leaves the music on another device alone', async ({ browser, context, page }) => {
  await withSound(page);
  const { asks, user } = await openMood(context, page);
  await last(asks).reply(142);
  const kitchen = await openKitchen(browser, user);
  await controlKitchen(page);

  let late = await startMix(page, asks);
  await page.getByRole('button', { name: 'Play Wisteria' }).first().click();
  await expect(player(kitchen.page)).toContainText('Wisteria');
  await late.reply(142, 'Paper Boats');
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await page.waitForTimeout(1500);
  await expect(player(kitchen.page)).toContainText('Wisteria');

  // Somebody in the kitchen chooses a song there.
  await page.waitForTimeout(2000);
  late = await startMix(page, asks);
  await kitchen.page.getByRole('button', { name: 'Play Moth Lantern' }).first().click();
  await expect(player(page)).toContainText('Moth Lantern');
  await late.reply(142, 'Paper Boats');
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await page.waitForTimeout(1500);
  await expect(player(kitchen.page)).toContainText('Moth Lantern');

  // The mix was for the kitchen, so it does not start here either.
  late = await startMix(page, asks);
  const devices = await openDevices(page);
  await devices.getByRole('button', { name: 'More for This browser' }).click();
  await page.getByRole('menuitem', { name: /^Stop controlling / }).click();
  await page.keyboard.press('Escape');
  await late.reply(142, 'Paper Boats');
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await page.waitForTimeout(1500);
  await expect(player(kitchen.page)).toContainText('Moth Lantern');
  await expect(player(page)).not.toContainText('Paper Boats');

  await controlKitchen(page);
  await (await startMix(page, asks)).reply(142, 'Paper Boats');
  await expect(player(kitchen.page)).toContainText('Paper Boats');
  await kitchen.context.close();
});

test('a range handle always stands where its number is', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
  await last(asks).reply(2384);
  await expect(panel(page)).toContainText('2,384 songs match');
  for (const [name, mood, value] of [
    ['Minimum Energy', 'Upbeat & Sunny', 60],
    ['Maximum Energy', 'Late Night Calm', 45],
  ] as const) {
    const input = page.getByRole('slider', { name });
    await input.scrollIntoViewIfNeeded();
    // The field reaches past the drawing, so that a thumb can take a handle at its end.
    const box = (await input.locator('xpath=..').boundingBox())!;
    const at = name.startsWith('Min') ? box.x + 3 : box.x + box.width - 3;
    const y = box.y + box.height / 2;
    const middle = box.x + box.width / 2;
    const untouched = await input.inputValue();
    await page.mouse.move(at, y);
    await page.mouse.down();
    await page.mouse.move(middle, y, { steps: 6 });
    expect(await input.inputValue()).not.toBe(untouched);
    await page.mouse.move(at, y, { steps: 6 });
    await page.mouse.up();
    expect(await input.inputValue()).toBe(untouched);

    await choose(page, mood);
    await expect.poll(async () => Math.abs(Number(await input.inputValue()) - value)).toBeLessThanOrEqual(1);
    const handle = (await input.locator('xpath=following-sibling::span[1]').boundingBox())!;
    const ends = [Number(await input.getAttribute('min')), Number(await input.getAttribute('max'))] as const;
    const share = (value - ends[0]) / (ends[1] - ends[0]);
    expect(Math.abs(handle.x + handle.width / 2 - (box.x + 3 + share * (box.width - 6)))).toBeLessThanOrEqual(2);
    // The hand still takes it from there.
    await page.mouse.move(handle.x + handle.width / 2, y);
    await page.mouse.down();
    await page.mouse.move(middle, y, { steps: 6 });
    await page.mouse.up();
    expect(Math.abs(Number(await input.inputValue()) - (ends[0] + ends[1]) / 2)).toBeLessThanOrEqual(3);
  }
});

test('the keyboard stays on the button that changes', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
  await last(asks).fail();
  await expect(main(page)).toHaveAccessibleName(/^Retry/);
  await main(page).focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => asks.length).toBe(2);
  await expect(main(page)).toBeFocused();
  await last(asks).reply(2384);
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await expect(main(page)).toBeFocused();

  await choose(page, 'Late Night Calm');
  await expect.poll(() => asks.length).toBe(3);
  await last(asks).reply(0);
  await expect(main(page)).toHaveAccessibleName('Reset filters');
  await main(page).focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => asks.length).toBe(4);
  await expect(main(page)).toBeFocused();
  await last(asks).reply(2384);
  await expect(main(page)).toHaveAccessibleName('Play mix');
  await expect(main(page)).toBeFocused();
  await pause(page);
  await page.keyboard.press('Enter');
  await expect.poll(() => asks.length).toBe(5);
  expect(last(asks).limit).toBe(50);
  await expect(main(page)).toBeFocused();
});

test('a library without songs has its own words and no filters to reset', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
  await last(asks).empty();
  await expect(panel(page)).toContainText('No songs to mix yet');
  await expect(page.getByRole('button', { name: 'Reset filters' })).toHaveCount(0);
  await expect(main(page)).toHaveAccessibleName(/^Retry/);
  await main(page).click();
  await expect.poll(() => asks.length).toBe(2);
  await expect(panel(page)).toContainText('Updating mix');
  await expect(panel(page)).not.toContainText('Last preview');
});

for (const language of ['en', 'de', 'fr', 'es', 'ru']) {
  test.describe(`a narrow panel in ${language}`, () => {
    test.use({ locale: language, viewport: { width: 1024, height: 768 } });

    test('has room for what it says of a library without songs', async ({ context, page }) => {
      const words = JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', language, 'discover.json'), 'utf8')) as Record<string, string>;
      const { asks } = await openMood(context, page);
      await last(asks).empty();
      await expect(panel(page)).toContainText(words['vibe.mood.empty_library']!);
      const line = (await panel(page).locator('p').last().boundingBox())!;
      expect(line.height).toBeGreaterThan(0);
      const button = (await main(page).boundingBox())!;
      expect(button.y - (line.y + line.height)).toBeGreaterThanOrEqual(8);
      expect(button.width).toBeLessThanOrEqual(line.width + 0.5);
      const cut = await panel(page).getByTestId('mood-save').locator('span').evaluate((name) => name.scrollWidth - name.clientWidth);
      expect(cut).toBeLessThanOrEqual(0);
    });
  });
}

test('playing a mood leaves the chosen filters and their count alone', async ({ context, page }) => {
  await withSound(page);
  const { asks } = await openMood(context, page);
  await last(asks).reply(2384);
  await choose(page, 'Upbeat & Sunny');
  await expect.poll(() => asks.length).toBe(2);
  await last(asks).reply(61);
  await expect(panel(page)).toContainText('61 songs match');

  await page.getByRole('button', { name: 'Play Late Night Calm' }).click();
  await expect.poll(() => asks.length).toBe(3);
  expect(last(asks).limit).toBe(50);
  expect(last(asks).filter.energy_max).toBe(45);
  await last(asks).reply(142, 'Moth Lantern');
  await expect(player(page)).toContainText('Moth Lantern');
  await expect(page.getByRole('button', { name: 'Pause Late Night Calm' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Select Late Night Calm' })).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByRole('button', { name: 'Select Upbeat & Sunny' })).toHaveAttribute('aria-pressed', 'true');
  await pause(page);
  expect(asks).toHaveLength(3);
  await expect(panel(page)).toContainText('61 songs match');

  expect((await startMix(page, asks)).filter.energy_min).toBe(60);
});

test('an edited mix becomes a new one only while there are songs to save', async ({ context, page }) => {
  const { asks } = await openMood(context, page);
  await last(asks).reply(2384);
  const { user_id: me } = (await (await page.request.get('/api/auth/me')).json()) as { user_id: string };
  await page.route('**/api/discovery/mix-definitions', (route) => route.fulfill({
    json: [{
      slug: 'sunday-slow', owner_user_id: me, kind: 'moment', i18n_key: '', custom_name: 'Sunday Slow',
      selection_rules: { vibe: { feels: ['chill'], styles: [], rotation: 'all_library' } },
    }],
  }));
  await page.getByRole('button', { name: 'Living Mixes', exact: true }).click();
  const before = asks.length;
  await page.getByRole('button', { name: 'Tune', exact: true }).click();
  await expect.poll(() => asks.length).toBe(before + 1);
  const asNew = page.getByRole('button', { name: 'Save as new' });
  const sheet = page.getByRole('dialog', { name: 'Save as Living Mix' });
  await asNew.click({ force: true });
  await last(asks).fail();
  await expect(main(page)).toHaveAccessibleName(/^Retry/);
  await asNew.click({ force: true });
  await pause(page);
  await expect(sheet).toHaveCount(0);
  await expect(page.getByText('Editing Sunday Slow')).toBeVisible();

  await main(page).click();
  await expect.poll(() => asks.length).toBe(before + 2);
  await last(asks).reply(142);
  await expect(asNew).toHaveAttribute('aria-disabled', 'false');
  await asNew.click();
  await expect(sheet).toContainText('142');
  await expect(page.getByText('Editing Sunday Slow')).toHaveCount(0);
});

test('tuning a mix far down its list opens at the line that names it', async ({ context, page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  const { asks } = await openMood(context, page);
  await last(asks).reply(142);
  const { user_id: me } = (await (await page.request.get('/api/auth/me')).json()) as { user_id: string };
  await page.route('**/api/discovery/mix-definitions', (route) => route.fulfill({
    json: [1, 2, 3, 4, 5, 6].map((n) => ({
      slug: `sunday-slow-${n}`, owner_user_id: me, kind: 'moment', i18n_key: '', custom_name: `Sunday Slow ${n}`,
      selection_rules: { vibe: { feels: ['chill'], styles: [], rotation: 'all_library' } },
    })),
  }));
  await page.getByRole('button', { name: 'Living Mixes', exact: true }).click();
  const tune = page.getByRole('button', { name: 'Tune', exact: true });
  await expect(tune).toHaveCount(6);
  await tune.last().click();
  const line = page.getByText('Editing Sunday Slow 6');
  await expect(line).toBeInViewport({ ratio: 1 });
  const [named, bar, view] = await Promise.all([
    line.boundingBox(),
    page.getByTestId('mood-bar').filter({ visible: true }).boundingBox(),
    page.locator('main').first().boundingBox(),
  ]);
  expect(named!.y).toBeGreaterThanOrEqual(view!.y);
  expect(named!.y + named!.height).toBeLessThanOrEqual(bar!.y);
});

for (const size of [{ width: 1280, height: 800 }, { width: 390, height: 844 }]) {
  test.describe(`at ${size.width}`, () => {
    test.use({ viewport: size });

    test('a second press where Reset filters stood starts no mix', async ({ context, page }) => {
      const { asks } = await openMood(context, page);
      await last(asks).reply(2384);
      await expect(main(page)).toHaveAccessibleName('Play mix');
      await choose(page, 'Late Night Calm');
      await expect.poll(() => asks.length).toBe(2);
      await last(asks).reply(0);
      await expect(main(page)).toHaveAccessibleName('Reset filters');
      const reset = (await main(page).boundingBox())!;
      const [x, y] = [reset.x + reset.width / 2, reset.y + reset.height / 2];
      // The answer comes at once, so Play mix is ready under the second press.
      await page.route('**/api/vibe/preview', (route) => answer(route, 2384, ['Moth Lantern']));
      const now = Date.now();
      await page.clock.setFixedTime(now);
      await page.mouse.click(x, y);
      await expect(main(page)).toHaveAccessibleName('Play mix');
      await expect(main(page)).not.toHaveAttribute('aria-disabled', 'true');
      const play = (await main(page).boundingBox())!;
      expect(x > play.x && x < play.x + play.width && y > play.y && y < play.y + play.height).toBe(true);
      await page.clock.setFixedTime(now + 400);
      await page.mouse.click(x, y);
      await page.waitForTimeout(1000);
      await expect(player(page)).not.toContainText('Moth Lantern');

      await page.clock.setFixedTime(now + 1000);
      await page.mouse.click(x, y);
      await expect(player(page)).toContainText('Moth Lantern');
    });

    /** Reset filters was pressed at `now`, and Play mix stands there, ready. The clock stands still. */
    async function playMixAfterReset(context: BrowserContext, page: Page, reset: () => Promise<void>) {
      const { asks } = await openMood(context, page);
      await last(asks).reply(2384);
      await choose(page, 'Late Night Calm');
      await expect.poll(() => asks.length).toBe(2);
      await last(asks).reply(0);
      await expect(main(page)).toHaveAccessibleName('Reset filters');
      await page.route('**/api/vibe/preview', (route) => answer(route, 2384, ['Moth Lantern']));
      const now = Date.now();
      await page.clock.setFixedTime(now);
      await reset();
      await expect(main(page)).toHaveAccessibleName('Play mix');
      await expect(main(page)).not.toHaveAttribute('aria-disabled', 'true');
      return (ms: number) => page.clock.setFixedTime(now + ms);
    }

    /** Play mix does nothing. The page had time to answer. */
    async function nothingStarts(page: Page) {
      await page.waitForTimeout(700);
      await expect(player(page)).not.toContainText('Moth Lantern');
    }

    test('a finger counts from the moment it goes down, however long it is held', async ({ context, page }) => {
      const at = await playMixAfterReset(context, page, () => main(page).click());
      await at(100);
      await page.mouse.down();
      await page.waitForTimeout(300);
      await at(550);
      await page.mouse.up();
      await nothingStarts(page);

      await at(1150);
      await page.mouse.down();
      await at(1160);
      await page.mouse.up();
      await expect(player(page)).toContainText('Moth Lantern');
    });

    test('a key counts from its first moment, also one that is held', async ({ context, page }) => {
      const at = await playMixAfterReset(context, page, async () => {
        await main(page).focus();
        await page.keyboard.down('Enter');
      });
      await expect(main(page)).toBeFocused();
      await page.waitForTimeout(300);
      await at(550);
      // A key that is held presses the button again and again.
      await page.keyboard.down('Enter');
      await page.keyboard.up('Enter');
      await nothingStarts(page);

      await at(700);
      await page.keyboard.down(' ');
      await page.waitForTimeout(300);
      await at(1100);
      await page.keyboard.up(' ');
      await nothingStarts(page);

      await at(1650);
      await page.keyboard.press(' ');
      await expect(player(page)).toContainText('Moth Lantern');
    });

    test('a screen reader sends only a click, which counts from itself', async ({ context, page }) => {
      const click = () => main(page).evaluate((button: HTMLElement) => button.click());
      const at = await playMixAfterReset(context, page, click);
      await at(300);
      await click();
      await nothingStarts(page);

      await at(850);
      await click();
      await expect(player(page)).toContainText('Moth Lantern');
    });
  });
}

for (const size of [{ width: 1280, height: 800 }, { width: 390, height: 844 }]) {
  test.describe(`two moods at ${size.width}`, () => {
    test.use({ viewport: size });

    test('the pressed mood keeps its spinner, and Play mix starts the one chosen after it', async ({ context, page }) => {
      const { asks } = await openMood(context, page);
      await last(asks).reply(2384);
      await expect(main(page)).toHaveAccessibleName('Play mix');
      const start = (mood: string) => page.getByRole('button', { name: `Play ${mood}` });
      const songsFor = (key: 'energy_max' | 'energy_min') => asks.filter((ask) => ask.limit === 50 && ask.filter[key] !== undefined);
      await start('Late Night Calm').click();
      await expect.poll(() => songsFor('energy_max').length).toBe(1);

      await choose(page, 'Upbeat & Sunny');
      const counted = () => asks.find((ask) => ask.limit !== 50 && ask.filter.energy_min === 60);
      await expect.poll(counted).toBeTruthy();
      await counted()!.reply(61);
      await expect(page.getByText('61 songs match').filter({ visible: true }).first()).toBeVisible();
      await expect(start('Late Night Calm').locator('.animate-spin')).toHaveCount(1);
      await expect(start('Upbeat & Sunny').locator('.animate-spin')).toHaveCount(0);

      await pause(page);
      await main(page).click();
      await expect.poll(() => songsFor('energy_min').length).toBe(1);
      await expect(main(page)).toHaveAccessibleName(/Starting/);
      await expect(start('Late Night Calm').locator('.animate-spin')).toHaveCount(0);
      await songsFor('energy_max')[0]!.reply(142, 'Moth Lantern');
      await pause(page);
      await expect(player(page)).not.toContainText('Moth Lantern');
      await songsFor('energy_min')[0]!.reply(61, 'Paper Boats');
      await expect(player(page)).toContainText('Paper Boats');
    });
  });
}

test.describe('where Save comes', () => {
  test.use({ viewport: { width: 320, height: 640 }, hasTouch: true });

  test('a second press where Retry stood saves nothing', async ({ context, page }) => {
    const { asks } = await openMood(context, page);
    await last(asks).fail();
    await expect(main(page)).toHaveAccessibleName(/^Retry/);
    const retry = (await main(page).boundingBox())!;
    const [x, y] = [retry.x + 8, retry.y + retry.height / 2];
    // The answer comes at once, so Save is ready under the second press.
    await page.route('**/api/vibe/preview', (route) => answer(route, 2384, ['Moth Lantern']));
    const now = Date.now();
    await page.clock.setFixedTime(now);
    await page.mouse.click(x, y);
    const save = page.getByTestId('mood-save').filter({ visible: true });
    await expect(save).toHaveAttribute('aria-disabled', 'false');
    const place = (await save.boundingBox())!;
    expect(x > place.x && x < place.x + place.width).toBe(true);
    await page.clock.setFixedTime(now + 300);
    await page.mouse.click(x, y);
    await page.waitForTimeout(500);
    await expect(page.getByRole('dialog')).toHaveCount(0);

    await page.clock.setFixedTime(now + 900);
    await page.mouse.click(x, y);
    await expect(page.getByRole('dialog', { name: 'Save as Living Mix' })).toBeVisible();
  });
});

for (const size of [{ width: 390, height: 844 }, { width: 320, height: 640 }]) {
  test.describe(`${size.width} wide`, () => {
    test.use({ viewport: size, hasTouch: true });

    test('the bar rests on the player and keeps its places in every state', async ({ context, page }) => {
      const { asks } = await openMood(context, page);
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
      const save = await bar.getByTestId('mood-save').boundingBox();
      expect(Math.min(save!.height, save!.width)).toBeGreaterThanOrEqual(48);
      expect(Math.min(settled.button!.height, settled.button!.width)).toBeGreaterThanOrEqual(48);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);

      await choose(page, 'Upbeat & Sunny');
      await expect.poll(() => asks.length).toBe(2);
      await expect(bar).toContainText('Before: 142');
      expect(await places()).toEqual(settled);
      await last(asks).reply(61);
      await expect(bar).toContainText('61 songs match');
      await startMix(page, asks);
      await expect(main(page)).toHaveAccessibleName(/Starting/);
      expect(await places()).toEqual(settled);
      await last(asks).fail();
      await expect(main(page)).toHaveAccessibleName('Play mix');
      await expect(bar).toContainText('61 songs match');
    });
  });
}

test.describe('a phone in German', () => {
  test.use({ locale: 'de', viewport: { width: 390, height: 844 }, hasTouch: true });

  test('Save and Play mix stay where they are when a mood is chosen and reset', async ({ context, page }) => {
    const { asks } = await openMood(context, page);
    const bar = page.getByTestId('mood-bar');
    const places = async (says: string) => {
      await expect(bar).toContainText(says);
      const save = page.getByTestId('mood-save').filter({ visible: true });
      return { save: await save.boundingBox(), main: await main(page).boundingBox() };
    };
    await last(asks).reply(2384);
    const whole = await places('2.384 Titel passen');
    expect(whole.save).toBeTruthy();

    await page.getByTestId('mood-card').first().getByRole('button', { name: /auswählen$/ }).click();
    await expect.poll(() => asks.length).toBe(2);
    expect(await places('2.384')).toEqual(whole);
    await last(asks).reply(142);
    expect(await places('142 Titel passen')).toEqual(whole);

    await page.getByRole('button', { name: 'Zurücksetzen', exact: true }).click();
    await expect.poll(() => asks.length).toBe(3);
    await last(asks).fail();
    await expect(main(page)).toHaveAccessibleName(/versuchen$/);
    await pause(page);
    await main(page).click();
    await expect.poll(() => asks.length).toBe(4);
    expect(await places('142')).toEqual(whole);
    await last(asks).reply(2384);
    expect(await places('2.384 Titel passen')).toEqual(whole);
  });
});
