// The page of an album and the bar of the player on wide screens. The library is answered here, so
// every request for music can be counted.

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';

type Song = Record<string, unknown> & { id: string; title: string; artist: string };

const ok = (data: Record<string, unknown>) => ({
  json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...data } },
});
const album = { id: 'night', name: 'Night Garden', artist: 'Hollow Pines', artistId: 'h', year: 2016 };
const song = (id: string, title: string, more: Record<string, unknown> = {}): Song => ({
  id, title, artist: 'Hollow Pines', artistId: 'h', album: album.name, albumId: album.id, duration: 60,
  suffix: 'wav', bitDepth: 16, samplingRate: 44100, path: `Hollow Pines/Night Garden/${id}.wav`, ...more,
});
const coldFrame = song('cold', 'Cold Frame', { userRating: 5 });
const nightGarden = [
  coldFrame, song('radio', 'Greenhouse Radio'),
  song('moth', 'Moth Lantern', { starred: '2026-01-01T00:00:00Z' }), song('wisteria', 'Wisteria'),
];

/** One minute of silence, 8-bit PCM. */
const silence = (() => {
  const pcm = Buffer.alloc(60 * 8000 + 44, 128);
  pcm.write('RIFF');
  pcm.writeUInt32LE(pcm.length - 8, 4);
  pcm.write('WAVEfmt ', 8);
  pcm.writeUInt32LE(16, 16);
  pcm.writeUInt16LE(1, 20);
  pcm.writeUInt16LE(1, 22);
  pcm.writeUInt32LE(8000, 24);
  pcm.writeUInt32LE(8000, 28);
  pcm.writeUInt16LE(1, 32);
  pcm.writeUInt16LE(8, 34);
  pcm.write('data', 36);
  pcm.writeUInt32LE(pcm.length - 44, 40);
  return pcm;
})();

/** Opens the album with `songs` and writes down every call for music and artwork. */
async function openAlbum(context: BrowserContext, page: Page, songs: Song[], about = album): Promise<string[]> {
  const calls: string[] = [];
  await page.addInitScript(() => {
    Object.assign(window, { seeks: 0 });
    document.addEventListener('seeking', () => { (window as unknown as { seeks: number }).seeks += 1; }, true);
    const time = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'currentTime')!;
    Object.defineProperty(HTMLMediaElement.prototype, 'currentTime', {
      ...time,
      set(value: number) {
        if (value > 0) (window as unknown as { seeks: number }).seeks += 1;
        time.set!.call(this, value);
      },
    });
  });
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    return route.fulfill({ response, json: { ...(await response.json()), navidrome_status: 'Connected' } });
  });
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    return route.fulfill({
      response,
      json: {
        ...(await response.json()),
        navidrome: {
          base_url: '/api/navidrome-proxy', username: 'listener', subsonic_salt: 's', subsonic_token: 't',
          api_version: '1.16.1', client_name: 'Soulbeet', server_version: '0.55.0',
        },
      },
    });
  });
  await page.route('**/rest/**', async (route) => {
    const url = new URL(route.request().url());
    const method = url.pathname.split('/').pop()!.replace('.view', '');
    calls.push([method, url.searchParams.get('id')].filter(Boolean).join(' '));
    if (method === 'stream') {
      const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range ?? '');
      const start = Number(range?.[1] ?? 0);
      return route.fulfill({
        status: range ? 206 : 200,
        contentType: 'audio/wav',
        headers: {
          'accept-ranges': 'bytes',
          ...(range ? { 'content-range': `bytes ${start}-${silence.length - 1}/${silence.length}` } : {}),
        },
        body: silence.subarray(start),
      });
    }
    const answers: Record<string, Record<string, unknown>> = {
      getAlbum: { album: { ...about, songCount: songs.length, song: songs } },
      getPlaylists: { playlists: {} },
      getStarred2: { starred2: {} },
      getArtists: { artists: {} },
    };
    return route.fulfill(ok(answers[method] ?? {}));
  });
  await freshSession(context, page, 'album');
  await page.goto(`/album/${about.id}`);
  await expect(rows(page)).toHaveCount(songs.length, { timeout: 30_000 });
  return calls;
}

const rows = (page: Page) => page.getByRole('main').getByRole('list', { name: 'Album tracks' }).getByRole('listitem');
const bar = (page: Page) => page.getByRole('contentinfo', { name: 'Audio player' });
const drawer = (page: Page) => page.getByLabel('Studio contextual drawer');
const box = async (what: Locator) => (await what.boundingBox())!;
// The bar of a phone is in the page too, unseen.
const inBar = (page: Page, title: string) => bar(page).getByText(title).filter({ visible: true }).first();

test('an album says once what its songs share, and a row only what is different', async ({ context, page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const calls = await openAlbum(context, page, nightGarden);
  const main = page.getByRole('main');
  await expect(main.getByText('WAV 16/44.1')).toHaveCount(1);
  await expect(main.getByText('4:00', { exact: false })).toHaveCount(1);
  await expect(rows(page).getByText('Hollow Pines')).toHaveCount(0);
  // One request for the album, none for a song.
  expect(calls.filter((call) => call.startsWith('getAlbum '))).toEqual(['getAlbum night']);
  expect(calls.filter((call) => /^(getSong|getAlbumInfo)/.test(call))).toEqual([]);
});

test('guests, other formats and a missing year stand where they belong', async ({ context, page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const { year: _, ...noYear } = album;
  await openAlbum(context, page, [
    coldFrame, song('radio', 'Greenhouse Radio', { artist: 'Ada Wren', suffix: 'mp3', bitRate: 320, bitDepth: 0 }),
    song('moth', 'Moth Lantern', { suffix: undefined, contentType: undefined, bitDepth: undefined, samplingRate: undefined }),
  ], noYear as typeof album);
  await expect(rows(page).nth(0)).toContainText('WAV 16/44.1');
  await expect(rows(page).nth(1)).toContainText('Ada Wren');
  await expect(rows(page).nth(1)).toContainText('MP3 320');
  await expect(rows(page).nth(2)).not.toContainText('WAV');
  await expect(rows(page).getByText('Hollow Pines')).toHaveCount(0);
  await expect(page.getByRole('main')).not.toContainText('2016');
});

test('an album of lossless files names its format once, at any bitrate', async ({ context, page }) => {
  for (const suffix of ['ape', 'wv', 'aif']) {
    await page.unrouteAll();
    await openAlbum(context, page, [803, 911, 764].map((bitRate, nth) =>
      song(`${suffix}${nth}`, `Song ${nth}`, { suffix, bitRate, bitDepth: undefined, samplingRate: undefined })));
    await expect(page.getByRole('main').getByText(new RegExp(suffix, 'i'))).toHaveText([`·${suffix.toUpperCase()}`]);
  }
});

test('starting, pausing, the drawers and the heart ask for one stream, no seek and no new queue', async ({ context, page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const calls = await openAlbum(context, page, nightGarden);
  const hearts: unknown[] = [];
  await page.route('**/api/curation/star', (route) => {
    hearts.push(route.request().postDataJSON());
    return route.fulfill({
      json: {
        song_id: 'moth', action: 'unstarred', promoted_discovery: false, starred: false, deleted_from_disk: false,
        archival_upgrade_queued: false, message: '',
      },
    });
  });
  const streams = () => calls.filter((call) => call.startsWith('stream moth')).length;
  const others = () => calls.filter((call) => call.startsWith('stream') && !call.startsWith('stream moth')).length;
  const seeks = () => page.evaluate(() => (window as unknown as { seeks: number }).seeks);
  const queue = () => drawer(page).getByRole('listitem').allInnerTexts();
  const place = async () => {
    const play = await box(bar(page).getByRole('button', { name: /^(Play|Pause)$/ }));
    return [play.x, play.y, (await box(inBar(page, 'Moth Lantern'))).x];
  };

  await rows(page).nth(2).getByRole('button', { name: 'Play track 3, Moth Lantern by Hollow Pines' }).click();
  await expect(rows(page).nth(2)).toHaveAttribute('aria-current', 'true');
  await expect(bar(page).getByRole('button', { name: 'Pause', exact: true })).toBeVisible();
  await expect.poll(streams).toBeGreaterThan(0);
  await expect.poll(() => page.evaluate(() => Array.from(document.querySelectorAll('audio')).some((a) => a.currentTime > 0.3))).toBe(true);
  await bar(page).getByRole('button', { name: 'Toggle Queue' }).click();
  const [asked, ahead, sought, playing, queued] = [streams(), others(), await seeks(), await place(), await queue()];
  expect(queued.join(' ')).toMatch(/Moth Lantern[^]*Wisteria/);

  await bar(page).getByRole('button', { name: 'Pause', exact: true }).click();
  await expect(rows(page).nth(2).getByRole('button', { name: 'Paused, track 3, Moth Lantern by Hollow Pines' })).toBeVisible();
  await expect(rows(page).nth(2)).toHaveAttribute('aria-current', 'true');
  expect(await place()).toEqual(playing);
  await bar(page).getByRole('button', { name: 'Toggle Lyrics' }).click();
  expect(await place()).toEqual(playing);
  await bar(page).getByRole('button', { name: 'Toggle Track Inspector' }).click();
  expect(await place()).toEqual(playing);
  await rows(page).nth(2).getByRole('button', { name: /favorite/i }).click();
  await expect(rows(page).nth(2).getByRole('button', { name: /favorite/i })).toHaveAttribute('aria-pressed', 'false');
  expect(hearts).toEqual([{ req: { song_id: 'moth', starred: false, discovery_track_id: null } }]);
  expect(await place()).toEqual(playing);

  await bar(page).getByRole('button', { name: 'Toggle Queue' }).click();
  await expect.poll(queue).toEqual(queued);
  expect([streams(), others(), await seeks()]).toEqual([asked, ahead, sought]);
});

test('the whole album joins the queue in its order with one notice', async ({ context, page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openAlbum(context, page, nightGarden);
  await rows(page).nth(3).getByRole('button', { name: /^Play track 4/ }).click();
  await page.getByRole('main').getByRole('button', { name: 'Album actions', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Add to Queue' }).click();
  await expect(page.getByRole('status').filter({ hasText: /queue/i })).toHaveCount(1);
  await bar(page).getByRole('button', { name: 'Toggle Queue' }).click();
  const listed = (await drawer(page).getByRole('listitem').allInnerTexts()).join(' ');
  expect(listed).toMatch(/Wisteria[^]*Cold Frame[^]*Greenhouse Radio[^]*Moth Lantern[^]*Wisteria/);
});

test('a Discovery song on an album is dropped or kept, never removed from the library', async ({ context, page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const staged = (id: string, title: string) => song(id, title, { path: `Discovery/Balanced/${id}.wav` });
  await openAlbum(context, page, [coldFrame, staged('moth', 'Moth Lantern'), staged('wisteria', 'Wisteria')]);
  const row = (title: string) => rows(page).filter({ hasText: title });
  const lengths = await rows(page).evaluateAll((all) => all.map((one) =>
    Array.from(one.querySelectorAll('div')).findLast((cell) => cell.textContent === '01:00')!.getBoundingClientRect().right));
  expect(new Set(lengths).size).toBe(1);

  await row('Moth Lantern').getByRole('button', { name: /^More actions for/ }).click();
  await expect(page.getByRole('menuitem', { name: 'Play Next' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Library/i })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(row('Moth Lantern').getByRole('button', { name: /^More actions for/ })).toBeFocused();

  // The next song takes the place of the dropped one. A second press there is not meant for it.
  const drop = await box(row('Moth Lantern').getByRole('button', { name: 'Drop', exact: true }));
  await page.mouse.click(drop.x + 16, drop.y + 16);
  await expect(row('Moth Lantern')).toHaveCount(0);
  await page.mouse.click(drop.x + 16, drop.y + 16);
  await expect(row('Wisteria')).toHaveCount(1);
  await expect(page.getByRole('button', { name: 'Undo' })).toHaveCount(1);
});

test('keeping a song moves nothing in its row and in the player', async ({ context, page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openAlbum(context, page, [coldFrame, song('moth', 'Moth Lantern', { path: 'Discovery/Balanced/moth.wav' })]);
  await page.route('**/api/curation/keep', (route) => route.fulfill({
    json: { song_id: 'moth', action: 'kept', promoted_discovery: true, deleted_from_disk: false, archival_upgrade_queued: false, message: '' },
  }));
  const row = rows(page).nth(1);
  await row.getByRole('button', { name: /^Play track 2/ }).click();
  await expect(bar(page).getByRole('button', { name: 'Keep', exact: true })).toBeVisible();
  const places = async () => {
    const all: number[] = [];
    for (const within of [bar(page), row]) {
      const title = within.getByText('Moth Lantern').filter({ visible: true }).first();
      const more = within.getByRole('button', { name: /^More actions for/ });
      for (const what of [title, more]) all.push((await box(what)).x);
    }
    all.push((await box(bar(page).getByRole('button', { name: /^(Play|Pause)$/ }))).x);
    all.push((await box(bar(page).getByRole('button', { name: /^Rate / }))).x);
    return all;
  };
  const before = await places();
  const drop = await box(bar(page).getByRole('button', { name: 'Drop', exact: true }));

  await bar(page).getByRole('button', { name: 'Keep', exact: true }).click();
  await expect(bar(page).getByRole('button', { name: 'Kept', exact: true })).toBeVisible();
  expect(await places()).toEqual(before);
  // Nothing takes the place of Drop.
  await page.mouse.click(drop.x + 16, drop.y + 16);
  await expect(bar(page).getByRole('button', { name: /^(Drop|Remove)$/ })).toHaveCount(0);
  await expect(bar(page).getByRole('button', { name: 'Favorite', exact: true })).toBeVisible();
  expect(await places()).toEqual(before);
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(row).toBeVisible();
});

test('the menu of the player closes when its song ends', async ({ context, page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openAlbum(context, page, nightGarden);
  await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).click();
  await expect(inBar(page, 'Cold Frame')).toBeVisible();
  await bar(page).getByRole('button', { name: /^More actions for/ }).click();
  await expect(page.getByRole('menu')).toBeVisible();
  await page.evaluate(() => {
    const playing = Array.from(document.querySelectorAll('audio')).find((audio) => !audio.paused)!;
    playing.currentTime = 59.5;
  });
  await expect(inBar(page, 'Greenhouse Radio')).toBeVisible();
  await expect(page.getByRole('menu')).toHaveCount(0);
});

for (const width of [768, 860, 921, 1023, 1100, 1280, 1600]) {
  test(`nothing in the player is cut, covered or moved at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 800 });
    await openAlbum(context, page, [
      song('long', 'The Greenhouse at the End of the Long Northbound Line (Remastered Anniversary Edition)', {
        artist: 'The Hollow Pines Chamber Orchestra and Friends',
      }),
      song('short', 'Ivy', { path: 'Discovery/Balanced/short.wav' }), coldFrame,
    ]);
    const measure = () => bar(page).evaluate((root) => {
      const edge = root.getBoundingClientRect();
      const seen = Array.from(root.querySelectorAll('button')).map((one) => ({
        name: one.getAttribute('aria-label') ?? one.textContent!.trim(), tip: one.title, at: one.getBoundingClientRect(),
      })).filter(({ at }) => at.width > 0 && at.height > 0);
      const over = seen.flatMap((a, i) => seen.slice(i + 1).filter((b) =>
        Math.min(a.at.right, b.at.right) - Math.max(a.at.left, b.at.left) > 0.6
        && Math.min(a.at.bottom, b.at.bottom) - Math.max(a.at.top, b.at.top) > 0.6).map((b) => `${a.name} on ${b.name}`));
      const drop = seen.find(({ name }) => name === 'Drop')?.at.left;
      const marks = Array.from(root.querySelectorAll('[role=img]'), (one) => one.getBoundingClientRect().right).filter((right) => right > 0);
      return {
        over,
        toDrop: drop === undefined ? undefined : drop - Math.max(...marks),
        outside: seen.filter(({ at }) => at.left < edge.left + 19 || at.right > edge.right - 19).map(({ name }) => name),
        nameless: seen.filter(({ name }) => !name).length,
        play: seen.filter(({ name }) => /^(Play|Pause)$/.test(name)).map(({ at }) => at.left + at.width / 2 - edge.left),
        places: Object.fromEntries(seen.map(({ name, at }) => [name, Math.round(at.left)])),
      };
    });
    const start = async (nth: number, title: string) => {
      await rows(page).nth(nth).getByRole('button', { name: new RegExp(`track ${nth + 1}, `) }).click();
      await expect(inBar(page, title)).toBeVisible();
      return measure();
    };
    const [own, discovery, last] = [await start(0, 'The Greenhouse'), await start(1, 'Ivy'), await start(2, 'Cold Frame')];
    for (const at of [own, discovery, last]) {
      expect(at.over).toEqual([]);
      expect(at.outside).toEqual([]);
      expect(at.nameless).toBe(0);
    }
    expect(discovery.toDrop).toBeGreaterThanOrEqual(8);
    expect(discovery.play).toEqual(own.play);
    expect(last.play).toEqual(own.play);
    // The rating stands under the name of its value, so only the rest is compared.
    for (const name of ['Toggle Queue', 'Toggle Lyrics', 'Previous track', 'Next track']) {
      expect([discovery.places[name], last.places[name]], name).toEqual([own.places[name], own.places[name]]);
    }
  });
}
