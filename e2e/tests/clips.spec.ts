// Clips of catalog songs that are not in the library: one button that never moves, half a minute
// straight from Apple, and music that only waits for it. Catalog, clips, music server and Apple are
// made up here.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { type BrowserContext, expect, type Locator, type Page, type Route, test, type WebSocketRoute } from '@playwright/test';
import { catalogRow, countDownloads, freshSession, openSoulseekSearch, performSearch } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';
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

/** From where the browser asks on, so that it can go to another place. */
async function sendPart(route: Route, sound: Buffer, headers: object, end = sound.length): Promise<void> {
  const from = Number(/bytes=(\d+)/.exec(route.request().headers().range ?? '')?.[1] ?? 0);
  // Nothing comes after the end.
  if (from >= end) return;
  await route.fulfill({
    status: 206,
    headers: {
      ...headers, 'content-type': 'audio/wav', 'accept-ranges': 'bytes',
      'content-range': `bytes ${from}-${end - 1}/${sound.length}`,
    },
    body: sound.subarray(from, end),
  });
}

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
    if (pathname.includes('/stream')) return sendPart(route, tone(200), headers);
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

async function results(context: BrowserContext, page: Page, first = 'Tidal Memory'): Promise<void> {
  await freshSession(context, page, 'clips');
  await performSearch(page, 'tidal');
  await expect(clip(page, first)).toBeVisible();
}

/** Tidal Memory has only a clip of another edition. */
const OTHER = 'Driftwood Codes (30th Anniversary Super Deluxe Edition with the Complete Harbour Sessions)';
function ofAnotherEdition(server: Server): void {
  server.clips = (route, { keys }) => route.fulfill({
    json: {
      clips: keys.map((key) => ({
        key,
        state: { ready: { address: address('x'), seconds: 30, ...(key === 'mb:Tidal Memory' && { other_edition: OTHER }) } },
      })),
    },
  });
}

type Connect = {
  /** Sends the page an event of the room. */
  tell: (event: object) => void;
  /** What the page told the room. */
  told: string[];
  /** What it said last about its music. */
  state: () => { snapshot: { title: string; is_playing: boolean }; member_volume?: boolean } | undefined;
};

async function connect(page: Page): Promise<Connect> {
  let room: WebSocketRoute | undefined;
  const told: string[] = [];
  await page.routeWebSocket(/\/api\/ws\/connect/, (socket) => {
    room = socket;
    const server = socket.connectToServer();
    socket.onMessage((message) => {
      told.push(message.toString());
      server.send(message);
    });
  });
  return {
    tell: (event) => room!.send(Buffer.from(JSON.stringify(event))),
    told,
    state: () => told.map((frame) => JSON.parse(frame)).findLast(({ type }) => type === 'update_state'),
  };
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

for (const locale of ['en', 'de', 'ru']) {
  test.describe(`in ${locale}`, () => {
    test.use({ locale });

    for (const width of [320, 390, 1280]) {
      test(`the second line names another edition and nothing moves, at ${width} px`, async ({ context, page }) => {
        const words: Record<string, string> = JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, 'player.json'), 'utf8'));
        const said = words['clip.other_edition']!.replace('{edition}', OTHER);
        await page.setViewportSize({ width, height: 800 });
        const server = await serve(page);
        ofAnotherEdition(server);
        let sound = () => {};
        const held = new Promise<void>((resolve) => { sound = resolve; });
        const { apple } = server;
        server.apple = async (route) => {
          await held;
          await apple(route);
        };
        await freshSession(context, page, 'clips');
        await page.goto('/search');
        await page.locator('#search-query').fill('tidal');
        await page.locator('#search-query').press('Enter');
        const row = (title: string) => page.getByRole('listitem').filter({ has: page.getByRole('button', { name: title, exact: true }) });
        const button = (does: string, title: string) =>
          row(title).getByRole('button', { name: words[`clip.${does}`]!.replace('{title}', title), exact: true });
        const [other, own] = [button('play', 'Tidal Memory'), button('play', 'Rust and Salt')];
        await expect(other).not.toHaveAttribute('aria-disabled', 'true');
        await expect(other).toHaveAccessibleDescription(said);
        await expect(own).not.toHaveAttribute('aria-describedby');
        // Large text of the listener reaches what is not set in pixels.
        await page.evaluate(() => { document.documentElement.style.fontSize = '32px'; });

        const places = () => page.getByRole('main').locator('[role=listitem], [role=listitem] button')
          .evaluateAll((all) => all.map((one) => JSON.stringify(one.getBoundingClientRect())));
        const artist = row('Tidal Memory').getByText('Static Harbor', { exact: true });
        const line = row('Tidal Memory').locator('p').filter({ hasText: said });
        const before = await places();
        const [artistAt, title] = [await boxOf(artist), await boxOf(row('Tidal Memory').getByRole('button', { name: 'Tidal Memory', exact: true }))];
        await expect(line).toHaveCount(0);

        await other.click();
        const stop = button('stop', 'Tidal Memory');
        await expect(line).toBeVisible();
        await expect(artist).toBeHidden();
        await expect(stop).toHaveAttribute('aria-busy', 'true');
        await expect(stop).toHaveAccessibleDescription(said);
        expect(await places()).toEqual(before);
        sound();
        await expect.poll(() => audible(page)).toEqual(['clip']);
        await expect(stop).not.toHaveAttribute('aria-busy', 'true');
        expect(await places()).toEqual(before);
        const at = await boxOf(line);
        expect([at.x, at.y, at.height]).toEqual([title.x, artistAt.y, artistAt.height]);
        expect(at.x + at.width).toBeLessThan((await boxOf(stop)).x);
        expect(await line.evaluate((one) => [getComputedStyle(one).textOverflow, one.scrollHeight === one.clientHeight])).toEqual(['ellipsis', true]);
        await page.evaluate(() => { document.documentElement.style.fontSize = ''; });

        await stop.click();
        await expect(line).toHaveCount(0);
        await expect(artist).toBeVisible();
        await own.click();
        await expect.poll(() => audible(page)).toEqual(['clip']);
        await expect(row('Rust and Salt').getByText('Static Harbor', { exact: true })).toBeVisible();
      });
    }
  });
}

test('whatever another edition is called, its notice moves nothing and ends with the clip', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await serve(page);
  // A song that is listed twice, and one without an artist.
  const rows = [song('Tidal Memory'), song('Tidal Memory', { id: 'again' }), song('Rust and Salt', { artist: '', artist_id: null })];
  await page.route('**/api/metadata/search/unified', (route) =>
    route.fulfill({ json: { query: 'tidal', provider: 'musicbrainz', tracks: rows, albums: [], artists: [] } }));
  let name = '';
  server.clips = (route, { keys }) => route.fulfill({
    json: { clips: keys.map((key) => ({ key, state: { ready: { address: address('x'), seconds: 30, other_edition: name } } })) },
  });
  const { apple } = server;
  await freshSession(context, page, 'clips');
  const places = () => page.getByRole('main').locator('[role=listitem], [role=listitem] button')
    .evaluateAll((all) => all.map((one) => JSON.stringify(one.getBoundingClientRect())));
  for (name of ['Driftwood Codes', 'W'.repeat(200), 'Driftwood\nCodes\r\n(Live)', 'ذاكرة المد (نسخة فاخرة)', '潮の記憶'.repeat(50)]) {
    server.apple = apple;
    await performSearch(page, 'tidal');
    const notice = page.getByRole('main').locator('p').filter({ hasText: 'Other edition' });
    const preview = page.getByRole('button', { name: 'Preview Tidal Memory', exact: true });
    await expect(preview.last()).not.toHaveAttribute('aria-disabled', 'true');
    const said = `Other edition: ${name.replace(/\s+/g, ' ')}`;
    await expect(preview.last()).toHaveAccessibleDescription(said);
    const before = await places();
    await preview.last().click();
    await expect.poll(() => audible(page)).toEqual(['clip']);
    await expect(notice).toHaveText([said, said]);
    await expect(notice.first()).toHaveAttribute('aria-hidden', 'true');
    expect(await places()).toEqual(before);

    server.apple = (route) => route.fulfill({ status: 403, body: '' });
    await page.getByRole('button', { name: 'Preview Rust and Salt', exact: true }).click();
    await expect(notice).toHaveCount(0, { timeout: 2_000 });
    await expect(preview).toHaveCount(2);
    expect(await places()).toEqual(before);
    await page.goto('/');
  }
});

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
  const { tell } = await connect(page);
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

test('a member who controls the music never hears of a clip and never leaves the music paused', async ({ context, page }) => {
  const server = await serve(page);
  const { tell, told, state } = await connect(page);
  const member = (playing: boolean, action: object) =>
    tell({ type: 'member_command', command: { song_id: 'kiln', queue_index: 0, playing, action } });
  const hears = async () => {
    await clip(page, 'Tidal Memory').click();
    await expect.poll(() => audible(page)).toEqual(['clip']);
  };
  const says = (is_playing: boolean) =>
    expect.poll(state).toMatchObject({ snapshot: { title: 'Kiln Weather', is_playing }, member_volume: true });
  await results(context, page);
  await playOwnSong(page);
  await says(true);

  await hears();
  await says(false);
  member(false, { type: 'seek', position_ms: 90_000 });
  await page.waitForTimeout(500);
  expect(await audible(page), 'another place in the music that waits').toEqual(['clip']);
  await stop(page, 'Tidal Memory').click();
  await expect.poll(() => audible(page)).toEqual(['music']);
  const at = () => page.evaluate(() =>
    (window as unknown as { made: HTMLAudioElement[] }).made.find((audio) => !audio.paused)!.currentTime);
  expect(await at()).toBeGreaterThanOrEqual(90);
  expect(await at()).toBeLessThan(100);
  await says(true);

  await hears();
  await says(false);
  member(false, { type: 'play' });
  await expect.poll(() => audible(page)).toEqual(['music']);
  await expect(clip(page, 'Tidal Memory')).toBeVisible();

  // Pause was on its way when the music began to wait.
  await says(true);
  await hears();
  member(true, { type: 'pause' });
  await expect.poll(() => audible(page)).toEqual([]);
  await page.waitForTimeout(1_000);
  expect(await audible(page)).toEqual([]);

  member(false, { type: 'play' });
  await expect.poll(() => audible(page)).toEqual(['music']);
  await says(true);
  const { apple } = server;
  server.apple = async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 700));
    await apple(route);
  };
  await clip(page, 'Tidal Memory').click();
  member(true, { type: 'pause' });
  await expect(clip(page, 'Tidal Memory')).toBeVisible();
  await page.waitForTimeout(1_500);
  expect(await audible(page), 'a clip that loads ends with the pause').toEqual([]);
  expect(told.filter((frame) => /Tidal|itunes/.test(frame))).toEqual([]);
});

test('a clip that gets stuck ends, and the music goes on', async ({ context, page }) => {
  const server = await serve(page);
  // Three seconds come, and then nothing. The browser starts only with a good piece of the file.
  server.apple = (route) => sendPart(route, tone(30, 96_000), {}, 3 * 96_000);
  await results(context, page);
  await playOwnSong(page);
  await clip(page, 'Tidal Memory').click();
  await expect.poll(() => audible(page)).toEqual(['clip']);
  await page.waitForTimeout(2_000);
  await expect(stop(page, 'Tidal Memory')).toBeVisible();
  await expect.poll(() => audible(page), { timeout: 4_500 }).toEqual(['music']);
  await expect(clip(page, 'Tidal Memory')).toBeVisible();
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('what opens over the page ends a clip, and the music goes on', async ({ context, page }) => {
  await serve(page);
  await results(context, page);
  await playOwnSong(page);
  await page.setViewportSize({ width: 390, height: 844 });
  for (const [name, opened] of [['Expand Now Playing', '#now-playing'], ['Devices', '#soulbeet-devices']] as const) {
    await clip(page, 'Tidal Memory').click();
    await expect.poll(() => audible(page)).toEqual(['clip']);
    await player(page).getByRole('button', { name, exact: true }).first().click();
    await expect(page.locator(opened)).toBeVisible();
    await expect.poll(() => audible(page)).toEqual(['music']);
    await page.keyboard.press('Escape');
    await expect(page.locator(opened)).toBeHidden();
    await expect(clip(page, 'Tidal Memory')).toBeVisible();
  }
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

const waves = (count: number) => Array.from({ length: count }, (_, at) => song(at % 4 === 3 ? `Silent ${at}` : `Wave ${at}`));
const FOUND = { query: 'tidal', provider: 'musicbrainz', albums: [ALBUM], artists: [] };

/** Answers each search with the next of `parts`, once that is allowed to come. */
async function answerInParts(page: Page, server: Server, parts: [part: object, held?: Promise<void>][]): Promise<() => number> {
  let searches = 0;
  await page.route('**/api/metadata/search/unified', async (route) => {
    const [part, held] = parts[Math.min(searches++, parts.length - 1)]!;
    await held;
    await route.fulfill({ json: { ...FOUND, ...part } });
  });
  server.clips = (route, { keys }) => route.fulfill({
    json: {
      clips: keys.map((key) => ({
        key, state: key.includes('Silent') ? 'none' : { ready: { address: address(key.slice(3).replace(' ', '-')), seconds: 30 } },
      })),
    },
  });
  return () => searches;
}

function gate(): { opened: Promise<void>; open: () => void } {
  let open = () => {};
  const opened = new Promise<void>((resolve) => { open = resolve; });
  return { opened, open: () => open() };
}

/** Every preview button that can be seen, with its place. */
const seenButtons = (page: Page) => page.getByRole('main').evaluate((main) => {
  const view = main.getBoundingClientRect();
  return Array.from(main.querySelectorAll<HTMLElement>('[role=listitem] button[aria-label]'))
    .filter((button) => /preview/i.test(button.ariaLabel!) && button.offsetParent)
    .map((button) => ({ name: button.ariaLabel!, dimmed: button.ariaDisabled === 'true', at: button.getBoundingClientRect() }))
    .filter(({ at }) => at.bottom > view.top + 2 && at.top < view.bottom - 2)
    .map(({ name, dimmed, at }) => ({ name, dimmed, x: at.x, y: at.y }));
});
async function allAnswered(page: Page): Promise<void> {
  const open = async () => (await seenButtons(page)).filter(({ name, dimmed }) => name.startsWith('No preview for Silent') !== dimmed || name.startsWith('Preview Silent'));
  await expect.poll(open).toEqual([]);
}
const askedTwice = ({ asked }: Server) => asked.flatMap(({ keys }) => keys).filter((key, at, all) => all.indexOf(key) !== at);

for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 800 }]) {
  test.describe(`on a search page that keeps its place, at ${viewport.width} px`, () => {
    test.use({ viewport });

    test('a clip goes on under the finger while rows come in and the same words are asked again', async ({ context, page }) => {
      const server = await serve(page);
      const late = gate();
      const searches = await answerInParts(page, server, [
        [{ tracks: waves(3), pending: ['tracks', 'albums'], stage: 1 }],
        [{ tracks: waves(7), stage: 2 }, late.opened],
        [{ tracks: waves(3), pending: ['tracks', 'albums'], stage: 1 }],
        [{ tracks: waves(7), stage: 2 }],
      ]);
      await freshSession(context, page, 'clips');
      await openSoulseekSearch(page);
      await page.locator('#search-query').fill('tidal');
      await expect(clip(page, 'Wave 1')).toBeVisible();
      await allAnswered(page);
      await clip(page, 'Wave 1').click();
      await expect.poll(() => audible(page)).toEqual(['clip']);
      const at = await boxOf(stop(page, 'Wave 1'));

      late.open();
      await expect(clip(page, 'Wave 6')).toHaveCount(1);
      await expect(stop(page, 'Wave 1')).toBeFocused();
      expect(await boxOf(stop(page, 'Wave 1'))).toEqual(at);
      await page.locator('#search-query').press('Enter');
      await expect.poll(searches).toBe(4);
      await page.waitForTimeout(300);
      expect(await boxOf(stop(page, 'Wave 1'))).toEqual(at);
      expect(await audible(page)).toEqual(['clip']);

      // The late rows stand in a list of their own, until only songs are shown.
      await clip(page, 'Wave 6').scrollIntoViewIfNeeded();
      await allAnswered(page);
      await clip(page, 'Wave 6').click();
      await expect.poll(() => audible(page)).toEqual(['clip']);
      for (const kind of ['Tracks', 'All']) {
        await page.getByRole('tab', { name: kind, exact: true }).click();
        await expect(page.getByRole('tab', { name: kind, exact: true })).toHaveAttribute('aria-selected', 'true');
        await page.waitForTimeout(300);
        await expect(stop(page, 'Wave 6')).toHaveCount(1);
        expect(await audible(page), kind).toEqual(['clip']);
      }
      expect(server.fetched).toEqual(['/Wave-1.m4a', '/Wave-6.m4a']);
      expect(askedTwice(server)).toEqual([]);
    });

    test('a library that answers late takes away a row above, and the button stays under the finger', async ({ context, page }) => {
      const server = await serve(page);
      await answerInParts(page, server, [[{ tracks: waves(20) }]]);
      const late = gate();
      const owned = { id: 'own', title: 'Wave 2', artist: 'Static Harbor', album: 'Driftwood Codes', duration: 245 };
      await page.route('http://navidrome.invalid/rest/search3*', async (route) => {
        await late.opened;
        await route.fulfill({
          headers: { 'access-control-allow-origin': '*' },
          json: { 'subsonic-response': { status: 'ok', version: '1.16.1', searchResult3: { song: [owned] } } },
        });
      });
      await results(context, page, 'Wave 1');
      await allAnswered(page);
      await clip(page, 'Wave 4').click();
      await expect.poll(() => audible(page)).toEqual(['clip']);
      const at = await boxOf(stop(page, 'Wave 4'));
      late.open();
      await expect(clip(page, 'Wave 2')).toHaveCount(0);
      await expect(page.getByRole('main').getByRole('button', { name: /^Play Wave 2/ }).first()).toBeAttached();
      expect(await boxOf(stop(page, 'Wave 4'))).toEqual(at);
      expect(await audible(page)).toEqual(['clip']);
      await allAnswered(page);
    });

    test('the way back from an album leads to the same buttons, and nothing is asked twice', async ({ context, page }) => {
      const server = await serve(page);
      await answerInParts(page, server, [[{ tracks: waves(30) }]]);
      await results(context, page, 'Wave 1');
      await clip(page, 'Wave 13').scrollIntoViewIfNeeded();
      await allAnswered(page);
      const before = await seenButtons(page);
      const asked = server.asked.length;
      await clip(page, 'Wave 13').click();
      await expect.poll(() => audible(page)).toEqual(['clip']);

      await catalogRow(page, 'Wave 13').getByRole('button', { name: 'Wave 13', exact: true }).click();
      await expect(page.getByRole('heading', { name: 'Driftwood Codes', exact: true })).toBeVisible();
      await expect.poll(() => audible(page)).toEqual([]);
      await expect.poll(() => server.asked).toHaveLength(asked + 1);
      await page.getByRole('button', { name: 'Back to results', exact: true }).click();
      await expect(catalogRow(page, 'Wave 13').getByRole('button', { name: 'Wave 13', exact: true })).toBeFocused();
      expect(await seenButtons(page)).toEqual(before);
      await page.waitForTimeout(700);
      expect(server.asked).toHaveLength(asked + 1);
    });
  });
}

test('with previews turned off no button is there and nothing is asked', async ({ context, page }) => {
  const server = await serve(page);
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    await route.fulfill({ json: { ...((await response.json()) as object), clips: false } });
  });
  await freshSession(context, page, 'clips');
  await performSearch(page, 'tidal');
  await catalogRow(page, 'Tidal Memory').getByRole('button', { name: 'Tidal Memory', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Driftwood Codes', exact: true })).toBeVisible();
  await page.waitForTimeout(700);
  await expect(page.getByRole('button', { name: /[Pp]review/ })).toHaveCount(0);
  expect(server.asked).toEqual([]);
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
