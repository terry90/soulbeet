// Clips of catalog songs that are not in the library: one button that never moves, half a minute
// straight from Apple, and music that only waits for it. Catalog, clips, music server and Apple are
// made up here.

import { type BrowserContext, expect, type Locator, type Page, type Route, test, type WebSocketRoute } from '@playwright/test';
import { catalogRow, countDownloads, freshSession, performSearch } from '../helpers/app.js';
import { tone } from '../helpers/tone.js';

const APPLE = 'https://audio-ssl.itunes.apple.com/**';
const address = (name: string) => `https://audio-ssl.itunes.apple.com/${name}.m4a`;

const song = (title: string, over: object = {}) => ({
  id: `song:${title}`, key: `mb:${title}`, title, artist: 'Static Harbor', artist_id: 'artist:1', album_id: 'album:1',
  album_title: 'Driftwood Codes', duration_secs: 245, provider: 'musicbrainz', ...over,
});
const SONGS = [song('Tidal Memory'), song('Rust and Salt'), song('No Such Sound')];
const ALBUM = {
  id: 'album:1', title: 'Driftwood Codes', artist: 'Static Harbor', artist_id: 'artist:1',
  release_types: ['Album'], track_count: 3, provider: 'musicbrainz',
};

type Asked = { keys: string[]; words?: string | null };
type Server = {
  /** What was asked for at `/api/clips`. */
  asked: Asked[];
  /** Clips that were fetched from Apple. */
  fetched: string[];
  /** Requests that tell the music server about something that was heard. */
  heard: string[];
  /** Replaces the answer to `/api/clips`. */
  clips: (route: Route, ask: Asked) => Promise<void>;
  /** Replaces what Apple sends. */
  apple: (route: Route) => Promise<void>;
};

async function serve(page: Page): Promise<Server> {
  const server: Server = {
    asked: [], fetched: [], heard: [],
    clips: (route, { keys }) => route.fulfill({
      json: {
        clips: keys.map((key) => ({
          key,
          state: key === 'mb:No Such Sound' ? 'none' : { ready: { address: address(key.slice(3).replaceAll(' ', '-')), seconds: 30 } },
        })),
      },
    }),
    apple: (route) => route.fulfill({ contentType: 'audio/wav', body: tone(30) }),
  };
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    await route.fulfill({ json: { ...((await response.json()) as object), navidrome, clips: true } });
  });
  const own = { id: 'kiln', title: 'Kiln Weather', artist: 'Marrow Choir', album: 'Copper Season', duration: 200 };
  const headers = { 'access-control-allow-origin': '*' };
  await page.route('http://navidrome.invalid/rest/**', (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname.includes('/scrobble')) server.heard.push(route.request().url());
    if (pathname.includes('/stream')) return route.fulfill({ headers, contentType: 'audio/wav', body: tone(200) });
    return route.fulfill({
      headers,
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', searchResult3: { song: [own] }, song: own } },
    });
  });
  await page.route('**/api/metadata/search/unified', (route) => {
    const { input } = route.request().postDataJSON() as { input: { query: string } };
    return route.fulfill({
      json: { query: input.query, provider: 'musicbrainz', tracks: SONGS, albums: [ALBUM], artists: [] },
    });
  });
  await page.route('**/api/metadata/album/detail', (route) => route.fulfill({ json: { album: ALBUM, tracks: SONGS } }));
  await page.route('**/api/clips', (route) => {
    const { ask } = route.request().postDataJSON() as { ask: Asked };
    server.asked.push(ask);
    return server.clips(route, ask);
  });
  await page.route(APPLE, async (route) => {
    expect((await route.request().allHeaders()).referer).toBeUndefined();
    server.fetched.push(new URL(route.request().url()).pathname);
    return server.apple(route);
  });
  // Every element that can sound, in the page or not.
  await page.addInitScript(() => {
    const made: HTMLAudioElement[] = [];
    const create = document.createElement.bind(document);
    document.createElement = ((name: string, options?: ElementCreationOptions) => {
      const element = create(name, options);
      if (element instanceof HTMLAudioElement) made.push(element);
      return element;
    }) as typeof document.createElement;
    Object.assign(window, { made });
  });
  return server;
}

/** What can be heard now. */
const audible = (page: Page) =>
  page.evaluate(() => {
    const { made } = window as unknown as { made: HTMLAudioElement[] };
    return made
      .filter((audio) => !audio.paused && !audio.muted && audio.readyState > 2)
      .map((audio) => (audio.src.includes('itunes') ? 'clip' : 'music'));
  });

const clip = (page: Page, title: string, does = 'Preview') =>
  catalogRow(page, title).getByRole('button', { name: `${does} ${title}`, exact: true });
const stop = (page: Page, title: string) => clip(page, title, 'Stop preview of');
const player = (page: Page) => page.getByRole('contentinfo', { name: 'Audio player' });
const boxOf = async (of: Locator) => (await of.boundingBox())!;

async function results(context: BrowserContext, page: Page): Promise<void> {
  await freshSession(context, page, 'clips');
  await performSearch(page, 'tidal');
  await expect(clip(page, 'Tidal Memory')).toBeVisible();
}

async function playOwnSong(page: Page): Promise<void> {
  await page.getByRole('main').getByRole('button', { name: /^Play Kiln Weather/ }).first().click();
  await expect.poll(() => audible(page)).toEqual(['music']);
}

for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 800 }]) {
  test(`the button keeps its place whatever comes, at ${viewport.width} px`, async ({ context, page }) => {
    await page.setViewportSize(viewport);
    const server = await serve(page);
    let answer = () => {};
    const held = new Promise<void>((resolve) => { answer = resolve; });
    const clips = server.clips;
    server.clips = async (route, ask) => {
      await held;
      await clips(route, ask);
    };
    await results(context, page);
    await expect.poll(() => server.asked).toHaveLength(1);
    expect(server.asked[0]).toMatchObject({ keys: SONGS.map(({ key }) => key), words: 'tidal' });

    const buttons = catalogRow(page, 'Tidal Memory').getByRole('button');
    const places = () => buttons.evaluateAll((all) => all.map((one) => JSON.stringify(one.getBoundingClientRect())));
    const before = await places();
    const box = await boxOf(clip(page, 'Tidal Memory'));
    expect([box.width, box.height]).toEqual([44, 44]);
    await expect(clip(page, 'Tidal Memory')).toHaveAttribute('aria-disabled', 'true');
    await clip(page, 'Tidal Memory').click({ force: true });
    answer();
    await expect(clip(page, 'Tidal Memory')).not.toHaveAttribute('aria-disabled', 'true');
    const none = clip(page, 'No Such Sound', 'No preview for');
    await expect(none).toHaveAttribute('aria-disabled', 'true');
    await none.click({ force: true });
    expect(await places()).toEqual(before);
    expect(server.fetched).toEqual([]);

    await clip(page, 'Tidal Memory').click();
    await expect.poll(() => audible(page)).toEqual(['clip']);
    expect(await places()).toEqual(before);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
  });
}

test('music waits for a clip and goes on, and nobody is told what was heard', async ({ context, page }) => {
  const server = await serve(page);
  const downloads = countDownloads(page);
  await results(context, page);
  await playOwnSong(page);
  const media = () => page.evaluate(() => navigator.mediaSession.metadata?.title);
  await expect.poll(media).toBe('Kiln Weather');
  await expect.poll(() => server.heard.length).toBe(1);
  const url = page.url();

  await clip(page, 'Tidal Memory').click();
  await expect(stop(page, 'Tidal Memory')).toBeVisible();
  await expect.poll(() => audible(page)).toEqual(['clip']);
  await expect(player(page)).toContainText('Kiln Weather');
  await expect(player(page).getByRole('button', { name: 'Play', exact: true }).first()).toBeVisible();
  expect(await media()).toBe('Kiln Weather');

  // From one to the next without music in between.
  await clip(page, 'Rust and Salt').click();
  await expect(clip(page, 'Tidal Memory')).toBeVisible();
  await expect.poll(() => audible(page)).toEqual(['clip']);
  expect(server.fetched).toEqual(['/Tidal-Memory.m4a', '/Rust-and-Salt.m4a']);

  await stop(page, 'Rust and Salt').click();
  await expect.poll(() => audible(page)).toEqual(['music']);
  await expect(player(page).getByRole('button', { name: 'Pause', exact: true }).first()).toBeVisible();
  expect(page.url()).toBe(url);
  expect(server.heard).toHaveLength(1);
  expect(downloads).toEqual([]);

  // From the keyboard. Play in the player decides about the sound from then on.
  await clip(page, 'Tidal Memory').press('Space');
  await expect.poll(() => audible(page)).toEqual(['clip']);
  await player(page).getByRole('button', { name: 'Play', exact: true }).first().click();
  await expect.poll(() => audible(page)).toEqual(['music']);
  await expect(clip(page, 'Tidal Memory')).toBeVisible();
});

test('a clip that comes too late is never heard, and the music never stops for it', async ({ context, page }) => {
  const server = await serve(page);
  const { apple } = server;
  server.apple = async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 2_500));
    await apple(route);
  };
  await results(context, page);
  await playOwnSong(page);
  await clip(page, 'Tidal Memory').click();
  await expect(stop(page, 'Tidal Memory')).toHaveAttribute('aria-busy', 'true');
  await expect(clip(page, 'Tidal Memory')).toBeVisible({ timeout: 2_000 });
  await page.waitForTimeout(1_500);
  expect(await audible(page)).toEqual(['music']);
  await expect(page.getByRole('alert')).toHaveCount(0);
  expect(server.fetched).toHaveLength(1);
});

test('quick presses and broken streams leave nothing behind but the music', async ({ context, page }) => {
  const server = await serve(page);
  await results(context, page);
  await playOwnSong(page);
  await clip(page, 'Tidal Memory').click();
  await clip(page, 'Rust and Salt').click();
  await stop(page, 'Rust and Salt').click();
  await page.waitForTimeout(2_000);
  expect(await audible(page)).toEqual(['music']);
  expect(server.fetched.length).toBeLessThanOrEqual(2);

  for (const broken of [{ status: 403, body: '' }, { contentType: 'audio/mp4', body: 'no sound at all' }]) {
    server.apple = (route) => route.fulfill(broken);
    await clip(page, 'Tidal Memory').click();
    await expect(clip(page, 'Tidal Memory')).toBeVisible({ timeout: 2_000 });
    expect(await audible(page)).toEqual(['music']);
  }
  await expect(page.getByRole('alert')).toHaveCount(0);
  expect(server.asked, 'one question for one view').toHaveLength(1);
});

test('another device that wants silence or takes over has the last word', async ({ context, page }) => {
  await serve(page);
  let room: WebSocketRoute | undefined;
  await page.routeWebSocket(/\/api\/ws\/connect/, (socket) => {
    room = socket;
    socket.connectToServer();
  });
  const tell = (event: object) => room!.send(Buffer.from(JSON.stringify(event)));
  await results(context, page);
  await playOwnSong(page);
  await clip(page, 'Tidal Memory').click();
  await expect.poll(() => audible(page)).toEqual(['clip']);
  tell({ type: 'command', from_device_id: 'kitchen', command: { type: 'pause' } });
  await expect.poll(() => audible(page)).toEqual([]);
  await page.waitForTimeout(1_000);
  expect(await audible(page), 'the music does not come back').toEqual([]);

  await player(page).getByRole('button', { name: 'Play', exact: true }).first().click();
  await expect.poll(() => audible(page)).toEqual(['music']);
  await clip(page, 'Tidal Memory').click();
  await expect.poll(() => audible(page)).toEqual(['clip']);
  const snapshot = {
    song_id: 'z', title: 'Slow Lantern', artist: 'Nobody', is_playing: true, position_ms: 1_000, duration_ms: 200_000,
    queue_song_ids: ['z'], queue_index: 0, volume: 1, updated_at_unix: 0,
  };
  const kitchen = { device_id: 'kitchen', name: 'Kitchen', platform: 'android', is_active: true, last_seen_unix: 0, snapshot };
  tell({ type: 'device_list', devices: [kitchen], active_device_id: 'kitchen' });
  await expect(page.getByRole('button', { name: /[Pp]review/ })).toHaveCount(0);
  await expect.poll(() => audible(page)).toEqual([]);
  await page.waitForTimeout(1_000);
  expect(await audible(page)).toEqual([]);
});

test('a clip ends with the view it was started in', async ({ context, page }) => {
  await serve(page);
  await results(context, page);
  const part = (name: string) => page.getByRole('main').getByRole('radio', { name, exact: true });
  const hears = async (title: string) => {
    await clip(page, title).click();
    await expect.poll(() => audible(page)).toEqual(['clip']);
  };
  await hears('Tidal Memory');
  await part('Sources').click();
  await expect.poll(() => audible(page)).toEqual([]);
  await expect(page.getByRole('button', { name: /[Pp]review/ })).toHaveCount(0);
  await part('Music').click();

  await hears('Tidal Memory');
  await catalogRow(page, 'Driftwood Codes').last().getByRole('button', { name: 'Driftwood Codes', exact: true }).first().click();
  await expect(page.getByRole('heading', { name: 'Driftwood Codes', exact: true })).toBeVisible();
  await expect.poll(() => audible(page)).toEqual([]);

  // The songs of the album have the same button.
  const row = page.getByRole('tabpanel').getByRole('listitem').filter({ hasText: 'Rust and Salt' });
  await row.getByRole('button', { name: 'Preview Rust and Salt', exact: true }).click();
  await expect.poll(() => audible(page)).toEqual(['clip']);
  await page.evaluate(() => {
    Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await expect.poll(() => audible(page)).toEqual([]);
  await expect(row.getByRole('button', { name: 'Preview Rust and Salt', exact: true })).toBeVisible();
});

test('the line around the button stands still for who wants no motion', async ({ context, page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await serve(page);
  await results(context, page);
  await clip(page, 'Tidal Memory').click();
  const ring = catalogRow(page, 'Tidal Memory').locator('.beet-clip-ring');
  await expect(ring).toBeVisible();
  expect(await ring.evaluate((line) => line.getAnimations().length)).toBe(0);
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await expect.poll(() => ring.evaluate((line) => line.getAnimations().length)).toBe(1);
});

test('a page with an older player from the cache shows no button', async ({ context, page }) => {
  const server = await serve(page);
  await page.route('**/audio_engine.js', async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, body: (await response.text()).replace('startClip(', 'startClipOfOld(') });
  });
  await freshSession(context, page, 'clips');
  await performSearch(page, 'tidal');
  await expect(catalogRow(page, 'Tidal Memory')).toBeVisible();
  await page.waitForTimeout(1_000);
  await expect(page.getByRole('button', { name: /[Pp]review/ })).toHaveCount(0);
  expect(server.asked).toEqual([]);
});
