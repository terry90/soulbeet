// The page of an album and the bar of the player on wide screens. The library is answered here, so
// every request for music can be counted.

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';
import { countDownloads, freshSession } from '../helpers/app.js';
import { words } from '../helpers/discover.js';
import { openLibrary, visit } from '../helpers/library.js';
import { answerUpdates } from '../helpers/updates.js';

type Song = Record<string, unknown> & { id: string; title: string; artist: string };

const ok = (data: Record<string, unknown>) => ({
  json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...data } },
});
const album = { id: 'night', name: 'Night Garden', artist: 'Hollow Pines', artistId: 'h', year: 2016 as number | undefined };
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

/** A song that waits in Discovery and leaves in two days: a new account keeps them for seven. */
const waiting = (id: string, title: string) => ({
  id: `disc-${id}`, song_id: id, title, artist: 'Hollow Pines', album: album.name, path: `Discovery/Balanced/${id}.wav`,
  folder_id: 'f', profile: 'Balanced', rating: null, status: 'Pending',
  created_at: new Date(Date.now() - 5.5 * 86_400_000).toISOString(),
});

/** Answers for the library with one album of `songs`. Every call for music and artwork is written down. */
async function answerLibrary(page: Page, songs: Song[], about = album): Promise<string[]> {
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
  return calls;
}

async function openAlbum(context: BrowserContext, page: Page, songs: Song[], about = album): Promise<string[]> {
  const calls = await answerLibrary(page, songs, about);
  await freshSession(context, page, 'album');
  await page.goto(`/album/${about.id}`);
  await expect(rows(page)).toHaveCount(songs.length, { timeout: 30_000 });
  return calls;
}

const rows = (page: Page) => page.getByRole('main').getByRole('list', { name: 'Album tracks' }).getByRole('listitem');
const bar = (page: Page) => page.getByRole('contentinfo', { name: 'Audio player' });
const drawer = (page: Page) => page.getByLabel('Studio contextual drawer');
const box = async (what: Locator) => (await what.boundingBox())!;
const staged = (id: string, title: string) => song(id, title, { path: `Discovery/Balanced/${id}.wav` });
/** Where every row, its number, its title and its dots stand below the title of the album, and how high they are. */
const boxesOfRows = (page: Page) => rows(page).evaluateAll((all) => all.map((row) => {
  const top = row.closest('main')!.querySelector('h1')!.getBoundingClientRect().top;
  const place = (what: Element) => {
    const at = what.getBoundingClientRect();
    return [at.x, at.y - top, at.width, at.height].map((side) => Math.round(side * 10) / 10).join(' ');
  };
  const parts = {
    row, play: row.querySelector('button')!, title: row.querySelector('.line-clamp-2')!,
    more: row.querySelector('[aria-haspopup=menu]')!,
  };
  return Object.entries(parts).map(([name, what]) => `${name} ${place(what)}`);
}));
/** What a press on this point would reach. */
const reached = (page: Page, x: number, y: number) =>
  page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('button')?.getAttribute('aria-label') ?? '', { x, y });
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
  await openAlbum(context, page, [
    coldFrame, song('radio', 'Greenhouse Radio', { artist: 'Ada Wren', suffix: 'mp3', bitRate: 320, bitDepth: 0 }),
    song('moth', 'Moth Lantern', { suffix: undefined, contentType: undefined, bitDepth: undefined, samplingRate: undefined }),
  ], { ...album, year: undefined });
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
  await openAlbum(context, page, [coldFrame, staged('moth', 'Moth Lantern'), staged('wisteria', 'Wisteria')]);
  const drops: unknown[] = [];
  await page.route('**/api/curation/drop', (route) => {
    drops.push(route.request().postDataJSON().req.song_id);
    return route.fulfill({
      json: { song_id: 'moth', action: 'dropped', promoted_discovery: false, deleted_from_disk: true, archival_upgrade_queued: false, message: '' },
    });
  });
  await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).click();
  await expect(inBar(page, 'Cold Frame')).toBeVisible();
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
  // Longer than the lock after a decision and than Undo, so that a wrong press would show.
  await expect.poll(() => drops, { timeout: 15_000 }).toEqual(['moth']);
  await page.waitForTimeout(1_000);
  await expect(row('Wisteria').getByRole('button', { name: 'Drop', exact: true })).toBeVisible();
  await expect(rows(page).nth(0)).toHaveAttribute('aria-current', 'true');
  expect(drops).toEqual(['moth']);
});

test.describe('with a finger on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true });
  const own = Array.from({ length: 12 }, (_, at) => song(`own-${at}`, `Greenhouse Radio ${at + 1}`));

  // After the last song the page gets shorter, so the song before it comes under the finger.
  for (const [place, songs] of [
    ['after', [coldFrame, staged('wisteria', 'Wisteria'), ...own]],
    ['before', [coldFrame, ...own, staged('wisteria', 'Wisteria')]],
  ] as const) {
    test(`a second tap on Drop does not reach the song ${place} it`, async ({ context, page }) => {
      const calls = await openAlbum(context, page, [...songs]);
      await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).tap();
      await expect(rows(page).nth(0)).toHaveAttribute('aria-current', 'true');
      const dropButton = rows(page).filter({ hasText: 'Wisteria' }).getByRole('button', { name: 'Drop', exact: true });
      await dropButton.evaluate((one, end) => one.scrollIntoView({ block: end ? 'end' : 'center' }), place === 'before');
      if (place === 'before') await page.evaluate(() => {
        for (const one of Array.from(document.querySelectorAll('*'))) if (one.scrollHeight > one.clientHeight) one.scrollTop = one.scrollHeight;
      });
      const drop = await box(dropButton);
      const [x, y] = [drop.x + 20, drop.y + 20];
      expect(await reached(page, x, y)).toBe('Drop');
      const streams = () => calls.filter((call) => /^stream own/.test(call));
      const before = streams();

      await page.touchscreen.tap(x, y);
      await expect(rows(page).filter({ hasText: 'Wisteria' })).toHaveCount(0);
      expect(await reached(page, x, y)).toMatch(/^Play track \d+, Greenhouse Radio/);
      await page.touchscreen.tap(x, y);
      await page.waitForTimeout(1_200);
      await expect(rows(page).nth(0)).toHaveAttribute('aria-current', 'true');
      await expect(inBar(page, 'Cold Frame')).toBeVisible();
      // The song that comes next may be read ahead, once.
      expect(streams().filter((call) => !before.includes(call)).length).toBeLessThanOrEqual(1);

      await page.touchscreen.tap(x, y);
      await expect(inBar(page, 'Greenhouse Radio')).toBeVisible();
    });
  }

  test('after a Drop the buttons above the songs take no tap for a moment', async ({ context, page }) => {
    await openAlbum(context, page, [coldFrame, staged('wisteria', 'Wisteria'), ...own]);
    const main = page.getByRole('main');
    const [play, dots] = [main.getByRole('button', { name: 'Play', exact: true }), main.getByRole('button', { name: 'Album actions', exact: true })];
    const [onPlay, onDots] = [await box(play), await box(dots)];
    await rows(page).nth(1).getByRole('button', { name: 'Drop', exact: true }).tap();
    await page.touchscreen.tap(onPlay.x + 20, onPlay.y + 20);
    await page.touchscreen.tap(onDots.x + 20, onDots.y + 20);
    await expect(rows(page).filter({ hasText: 'Wisteria' })).toHaveCount(0);
    await page.waitForTimeout(1_200);
    await expect(page.getByRole('menuitem')).toHaveCount(0);
    await expect(rows(page).nth(0)).not.toHaveAttribute('aria-current', 'true');
    await page.touchscreen.tap(onPlay.x + 20, onPlay.y + 20);
    await expect(rows(page).nth(0)).toHaveAttribute('aria-current', 'true');
    await page.touchscreen.tap(onDots.x + 20, onDots.y + 20);
    await expect(page.getByRole('menuitem', { name: 'Add to Queue' })).toBeVisible();
  });
});

for (const width of [1280, 390, 320]) {
  test(`at ${width} px nothing moves when it is known late which songs wait`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    let answer = () => {};
    const held = new Promise<void>((resolve) => { answer = resolve; });
    await page.route('**/api/discovery/pending', async (route) => {
      await held;
      await route.fulfill({ json: [waiting('moth', 'Moth Lantern')] });
    });
    await openAlbum(context, page, [
      coldFrame, song('radio', 'Letters from the Greenhouse Radio'), song('moth', 'Moth Lantern', { userRating: 3 }), song('wisteria', 'Wisteria'),
    ]);
    const early = await boxesOfRows(page);
    await expect(rows(page).getByRole('button', { name: /favorite|^Drop$|^Keep$/i })).toHaveCount(0);
    await rows(page).nth(1).getByRole('button', { name: /^Play track 2/ }).click();
    await expect(rows(page).nth(1)).toHaveAttribute('aria-current', 'true');
    // Nothing is said to be in the library before it is known.
    await rows(page).nth(3).getByRole('button', { name: /^More actions for/ }).click();
    await expect(page.getByRole('menuitem', { name: 'Add to Queue' })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: /Library|Share/i })).toHaveCount(0);
    await page.keyboard.press('Escape');

    const more = await box(rows(page).nth(2).getByRole('button', { name: /^More actions for/ }));
    const under = await page.evaluate(({ x, y }) => Array.from({ length: 11 }, (_, at) =>
      document.elementFromPoint(x - at * 8 - 4, y)?.closest('button')?.getAttribute('aria-label') ?? ''),
    { x: more.x, y: more.y + more.height / 2 });
    expect(under.filter(Boolean), 'the place of the choices is empty').toEqual([]);

    answer();
    await expect(rows(page).nth(2).getByRole('button', { name: 'Drop', exact: true })).toBeVisible();
    await expect(rows(page).getByRole('button', { name: /^Add .+ to favorites$/ })).toHaveCount(3);
    expect(await boxesOfRows(page)).toEqual(early);
  });
}

test('a list of waiting songs that cannot be read leaves the hearts and says nothing about the library', async ({ context, page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.route('**/api/discovery/pending', (route) => route.fulfill({ status: 500, body: '' }));
  await openAlbum(context, page, [coldFrame, staged('moth', 'Moth Lantern'), song('wisteria', 'Wisteria')]);
  await expect(rows(page).nth(2).getByRole('button', { name: 'Add Wisteria to favorites' })).toBeVisible();
  await expect(rows(page).nth(1).getByRole('button', { name: 'Drop', exact: true })).toBeVisible();
  await rows(page).nth(2).getByRole('button', { name: /^More actions for/ }).click();
  await expect(page.getByRole('menuitem', { name: 'Add to Queue' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Library|Share/i })).toHaveCount(0);
});

for (const width of [1440, 700, 390, 320]) {
  test(`at ${width} px keeping a song moves no row and no title`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    await page.route('**/api/discovery/pending', (route) => route.fulfill({
      json: [waiting('moth', 'Letters from the Valley'), waiting('fern', 'Fern')],
    }));
    await page.route('**/api/curation/keep', (route) => route.fulfill({
      json: { song_id: 'moth', action: 'kept', promoted_discovery: true, deleted_from_disk: false, archival_upgrade_queued: false, message: '' },
    }));
    await openAlbum(context, page, [
      coldFrame, song('moth', 'Letters from the Valley', { artist: 'Ada Wren', userRating: 4 }), song('fern', 'Fern'), song('wisteria', 'Wisteria'),
    ]);
    const kept = rows(page).nth(1);
    await expect(kept).toContainText('2d left');
    const before = await boxesOfRows(page);
    await kept.getByRole('button', { name: 'Keep', exact: true }).click();
    await expect(kept.getByRole('button', { name: 'Kept', exact: true })).toBeVisible();
    expect(await boxesOfRows(page)).toEqual(before);
    await expect(kept.getByRole('button', { name: 'Favorite', exact: true })).toBeVisible();
    await expect(kept.getByText('2d left').filter({ visible: true })).toHaveCount(0);
    // Three buttons have room for its mark, two do not.
    if (width < 768) await expect(kept.getByRole('button', { name: 'Kept', exact: true })).toHaveCount(0);
    expect(await boxesOfRows(page)).toEqual(before);
  });
}

test('songs have the numbers of their files, and Drop and Undo change none', async ({ context, page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const numbered = (id: string, title: string, track: number, more = {}) => song(id, title, { track, discNumber: 1, ...more });
  await openAlbum(context, page, [
    numbered('cold', 'Cold Frame', 1), numbered('moth', 'Moth Lantern', 2, { path: 'Discovery/Balanced/moth.wav' }),
    numbered('radio', 'Greenhouse Radio', 4), numbered('wisteria', 'Wisteria', 5),
  ]);
  const names = () => rows(page).evaluateAll((all) => all.map((row) =>
    [row.querySelector('button')!.getAttribute('aria-label')!.split(',')[0], row.querySelector('[aria-hidden]')!.textContent].join(' ')));
  const all = ['Play track 1 1', 'Play track 2 2', 'Play track 4 4', 'Play track 5 5'];
  expect(await names()).toEqual(all);
  await rows(page).nth(1).getByRole('button', { name: 'Drop', exact: true }).click();
  await expect(rows(page)).toHaveCount(3);
  expect(await names()).toEqual(all.filter((name) => !name.includes('2')));
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(rows(page)).toHaveCount(4);
  expect(await names()).toEqual(all);
});

test('an album of two discs counts its songs through', async ({ context, page }) => {
  await openAlbum(context, page, [
    song('cold', 'Cold Frame', { track: 1, discNumber: 1 }), song('radio', 'Greenhouse Radio', { track: 1, discNumber: 2 }),
  ]);
  await expect(rows(page).nth(1).getByRole('button', { name: 'Play track 2, Greenhouse Radio by Hollow Pines' })).toBeVisible();
});

test.describe('the volume on an upright tablet', () => {
  /** How well the slider can be seen: something around it may be transparent. */
  const seen = (page: Page) => bar(page).locator('input[type=range]').last().evaluate((slider) => {
    let shown = 1;
    for (let up: Element | null = slider.parentElement; up && up.tagName !== 'FOOTER'; up = up.parentElement) shown *= Number(getComputedStyle(up).opacity);
    return shown;
  });

  test.describe('with a finger', () => {
    test.use({ viewport: { width: 820, height: 1100 }, hasTouch: true });

    test('the first tap opens the slider and changes nothing', async ({ context, page }) => {
      await openAlbum(context, page, nightGarden);
      await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).tap();
      await expect(inBar(page, 'Cold Frame')).toBeVisible();
      const mute = bar(page).getByRole('button', { name: 'Mute', exact: true });
      const slider = bar(page).getByRole('slider', { name: 'Volume' });
      const speaker = await box(mute);
      const tapSpeaker = () => page.touchscreen.tap(speaker.x + 16, speaker.y + 16);
      const loud = await slider.inputValue();
      expect(await seen(page)).toBe(0);

      await tapSpeaker();
      await expect.poll(() => seen(page)).toBe(1);
      expect(await slider.inputValue()).toBe(loud);
      await expect(bar(page).getByRole('button', { name: 'Unmute' })).toHaveCount(0);
      // Mute stands beside the rail.
      const [rail, beside] = [await box(slider), await box(mute.last())];
      expect(Math.abs(rail.y + rail.height / 2 - beside.y - beside.height / 2)).toBeLessThan(1);
      await mute.last().tap();
      await expect(bar(page).getByRole('button', { name: 'Unmute' }).last()).toBeVisible();
      await bar(page).getByRole('button', { name: 'Unmute' }).last().tap();
      expect(await seen(page)).toBe(1);
      await page.touchscreen.tap(rail.x + 8, rail.y + rail.height / 2);
      await expect.poll(async () => Number(await slider.inputValue())).toBeLessThan(0.2);

      // A tap outside closes it, and reaches nothing there.
      await page.touchscreen.tap(400, 300);
      await expect.poll(() => seen(page)).toBe(0);
      await expect(rows(page).nth(0)).toHaveAttribute('aria-current', 'true');
      await tapSpeaker();
      await expect.poll(() => seen(page)).toBe(1);
      await page.waitForTimeout(1_500);
      await page.keyboard.press('Escape');
      await expect.poll(() => seen(page)).toBe(0);

      await tapSpeaker();
      await page.waitForTimeout(1_700);
      expect(await seen(page), 'opened again it has three seconds of its own').toBe(1);
      await page.touchscreen.tap(rail.x + 30, rail.y + rail.height / 2);
      await page.waitForTimeout(1_700);
      expect(await seen(page), 'a press starts the three seconds again').toBe(1);
      await expect.poll(() => seen(page), { timeout: 3_000 }).toBe(0);
      await expect(mute).toHaveCount(1);
    });
  });

  test('with a mouse a press on the speaker mutes and leaves nothing open', async ({ context, page }) => {
    await page.setViewportSize({ width: 768, height: 1024 });
    await openAlbum(context, page, nightGarden);
    const mute = bar(page).getByRole('button', { name: 'Mute', exact: true });
    await mute.hover();
    await expect.poll(() => seen(page)).toBe(1);
    await mute.click();
    await expect(bar(page).getByRole('button', { name: 'Unmute' })).toBeVisible();
    await page.mouse.move(300, 300);
    await expect.poll(() => seen(page)).toBe(0);
    // The keyboard still finds it.
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('Tab');
    await expect.poll(() => seen(page)).toBe(1);
    await page.keyboard.press('Escape');
    await expect.poll(() => seen(page)).toBe(0);
    await page.keyboard.press('Tab');
    await expect.poll(() => seen(page)).toBe(1);
  });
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

for (const width of [1280, 1536, 1920]) {
  test(`at ${width} px nothing that lets a song go comes to the place of another button over three songs`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.route('**/api/discovery/pending', (route) => route.fulfill({
      json: [waiting('moth', 'Moth Lantern'), waiting('ivy', 'Ivy')],
    }));
    await page.route('**/api/curation/keep', (route) => route.fulfill({
      json: { song_id: 'moth', action: 'kept', promoted_discovery: true, deleted_from_disk: false, archival_upgrade_queued: false, message: '' },
    }));
    await openAlbum(context, page, [song('moth', 'Moth Lantern'), song('ivy', 'Ivy'), coldFrame]);
    const controls = () => bar(page).getByRole('button').evaluateAll((all) => all.filter((one) =>
      one.checkVisibility({ visibilityProperty: true, opacityProperty: true })).map((one) => {
      const { left, right, top, bottom } = one.getBoundingClientRect();
      return {
        name: (one.getAttribute('aria-label') ?? '').replace(/ (Moth Lantern|Ivy)/, ''),
        left: Math.round(left), right: Math.round(right), top: Math.round(top), bottom: Math.round(bottom),
      };
    }));
    const letsGo = /^(Drop|Remove|Delete)/;
    await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).click();
    await expect(bar(page).getByRole('button', { name: 'Keep', exact: true })).toBeVisible();
    const pick = await controls();
    const keep = await box(bar(page).getByRole('button', { name: 'Keep', exact: true }));
    // The second press comes when the lock is over.
    await page.mouse.click(keep.x + 16, keep.y + 16);
    await expect(bar(page).getByRole('button', { name: 'Kept', exact: true })).toBeVisible();
    await page.waitForTimeout(800);
    expect(await reached(page, keep.x + 16, keep.y + 16)).toBe('Kept');
    await page.mouse.click(keep.x + 16, keep.y + 16);
    await expect(page.getByRole('dialog')).toHaveCount(0);
    const kept = await controls();
    await bar(page).getByRole('button', { name: 'Next track' }).click();
    await expect(inBar(page, 'Ivy')).toBeVisible();
    await expect(bar(page).getByRole('button', { name: 'Drop', exact: true })).toBeVisible();
    const next = await controls();
    expect(next).toEqual(pick);
    for (const { before, after } of [{ before: pick, after: kept }, { before: kept, after: next }]) {
      for (const one of after.filter(({ name }) => letsGo.test(name))) {
        const under = before.filter((other) => other.name !== one.name && other.left < one.right
          && one.left < other.right && other.top < one.bottom && one.top < other.bottom);
        expect(under, one.name).toEqual([]);
      }
    }
  });
}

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

/** Every control of the bar and its place from the left and from below, and what is wrong with it. */
const measureBar = (page: Page) => bar(page).evaluate((root) => {
  const edge = root.getBoundingClientRect();
  const isSeen = (one: Element) => one.checkVisibility({ visibilityProperty: true, opacityProperty: true });
  // The slider itself is clear, over a rail that is drawn.
  const stands = (one: Element) => isSeen(one.parentElement!) && one.checkVisibility({ visibilityProperty: true });
  const seen = Array.from(root.querySelectorAll('button, input')).filter(stands).map((one) => ({
    name: one.getAttribute('aria-label') ?? one.textContent!.trim(), at: one.getBoundingClientRect(),
    // The line about another device goes from edge to edge.
    isLine: one.matches('[data-music-strip]'),
  })).filter(({ at }) => at.width > 0 && at.height > 0);
  const over = seen.flatMap((a, i) => seen.slice(i + 1).filter((b) =>
    Math.min(a.at.right, b.at.right) - Math.max(a.at.left, b.at.left) > 0.6
    && Math.min(a.at.bottom, b.at.bottom) - Math.max(a.at.top, b.at.top) > 0.6).map((b) => `${a.name} on ${b.name}`));
  // Text may end in dots only where a tooltip has the whole of it.
  const cut: string[] = [];
  for (const one of Array.from(root.querySelectorAll('*'))) {
    const words = Array.from(one.childNodes).some((node) => node.nodeType === Node.TEXT_NODE && node.textContent!.trim());
    if (!words || !isSeen(one) || one.closest('.sr-only')) continue;
    const range = document.createRange();
    range.selectNodeContents(one);
    const text = range.getBoundingClientRect();
    for (let up: Element | null = one; up && up !== root; up = up.parentElement) {
      const [style, room] = [getComputedStyle(up), up.getBoundingClientRect()];
      if (style.overflowY !== 'visible' && (text.top >= room.bottom - 0.6 || text.bottom <= room.top + 0.6)) break;
      if (style.overflowX === 'visible' || (text.right <= room.right + 0.6 && text.left >= room.left - 0.6)) continue;
      if (style.textOverflow !== 'ellipsis' || !one.closest('[title]')) cut.push(one.textContent!.trim());
      break;
    }
  }
  const drop = seen.find(({ name }) => name === 'Drop')?.at.left;
  const marks = Array.from(root.querySelectorAll('[role=img]'), (one) => one.getBoundingClientRect().right).filter((right) => right > 0);
  const ends = (what: string) => Array.from(root.querySelectorAll(what)).filter(stands).map((one) => one.getBoundingClientRect().right);
  // The buttons beside the song belong to it, and Retry takes the place of Play.
  const ofTheSong = /^(Drop|Favorite|Unfavorite|Keep|Kept|Rate|Rated|More actions|Play$|Pause$|Retry|View|Track artwork|Night Garden|(The )?Hollow Pines)/;
  return {
    faults: [
      ...over, ...cut.map((text) => `cut: ${text}`), ...seen.filter(({ name }) => !name).map(() => 'nameless'),
      // The target of the last icon reaches past the margin.
      ...seen.filter(({ at, isLine }) => !isLine && (at.left < edge.left + 19 || at.right > edge.right - 11)).map(({ name }) => `outside: ${name}`),
    ],
    end: Math.round(edge.right - Math.max(...ends('svg'), ...ends('input'))),
    toDrop: drop === undefined ? undefined : drop - Math.max(...marks),
    play: seen.filter(({ name }) => /^(Play|Pause)$/.test(name)).map(({ at }) => at.left + at.width / 2 - edge.left),
    places: Object.fromEntries(seen.filter(({ name }) => name && !ofTheSong.test(name)).map(({ name, at }) =>
      [name, [at.left - edge.left, edge.bottom - at.top, at.width, at.height].map((side) => Math.round(side * 10) / 10).join(' ')])),
  };
});

for (const width of [768, 860, 921, 1023, 1100, 1280, 1600]) {
  test(`nothing in the player is cut, covered or moved at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 800 });
    const songs = [
      song('long', 'The Greenhouse at the End of the Long Northbound Line (Remastered Anniversary Edition)', {
        artist: 'The Hollow Pines Chamber Orchestra and Friends',
      }),
      song('short', 'Ivy', { path: 'Discovery/Balanced/short.wav' }), coldFrame, song('broken', 'Kiln Weather'),
      song('plain', 'Moth Lantern', { suffix: undefined, bitDepth: undefined, samplingRate: undefined }),
    ];
    await openAlbum(context, page, songs);
    await page.route(/\/rest\/stream.*[?&]id=broken/, (route) => route.fulfill({ status: 503, body: '' }));
    const states: Record<string, Awaited<ReturnType<typeof measureBar>>> = { idle: await measureBar(page) };
    const start = async (nth: number, title: string) => {
      await rows(page).nth(nth).getByRole('button', { name: new RegExp(`track ${nth + 1}, `) }).click();
      await expect(inBar(page, title)).toBeVisible();
      return measureBar(page);
    };
    states.failed = await start(3, 'Kiln Weather');
    await expect(bar(page).getByRole('button', { name: /^Retry/ }).filter({ visible: true }).first()).toBeVisible();
    states.failed = await measureBar(page);
    states.plain = await start(4, 'Moth Lantern');
    await start(1, 'Ivy');
    // After a song that failed the buttons beside the next ones come back a moment later.
    await expect(bar(page).getByRole('button', { name: 'Drop', exact: true }).filter({ visible: true })).toBeVisible();
    states.discovery = await measureBar(page);
    states.last = await start(2, 'Cold Frame');
    const own = states.own = await start(0, 'The Greenhouse');

    // A second window controls this one.
    const other = await context.newPage();
    await other.setViewportSize({ width, height: 800 });
    await answerLibrary(other, songs);
    await other.goto(`/album/${album.id}`);
    const elsewhere = new RegExp(words('en')['player.playing_on']!.replace('{device}', '.+'));
    await expect(bar(other).getByRole('status').filter({ hasText: elsewhere })).toBeVisible({ timeout: 30_000 });
    await expect(inBar(other, 'The Greenhouse')).toBeVisible();
    states.remote = await measureBar(other);

    expect(Object.keys(own.places)).toEqual(expect.arrayContaining([
      'Toggle Queue', 'Toggle Lyrics', 'Toggle shuffle', 'Previous track', 'Next track', 'Mute', ...(width < 860 ? [] : ['Volume']),
    ]));
    for (const [state, at] of Object.entries(states)) {
      expect(at.faults, state).toEqual([]);
      expect(at.end, state).toBe(20);
      // A controlled player has no slider for this one's place in the song.
      const shared = Object.keys(own.places).filter((name) => name in at.places);
      expect(shared.length, state).toBeGreaterThanOrEqual(8);
      for (const name of shared) expect(at.places[name], `${name}, ${state}`).toBe(own.places[name]);
      if (at.play.length) expect(at.play, state).toEqual(own.play);
    }
    expect(states.discovery.toDrop).toBeGreaterThanOrEqual(8);
  });
}

test('beside the mark of a Discovery song the player names its artist from 768 px on', async ({ context, page }) => {
  await page.setViewportSize({ width: 768, height: 900 });
  await openAlbum(context, page, [song('ivy', 'Ivy', { path: 'Discovery/Balanced/ivy.flac' })]);
  await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).click();
  await expect(bar(page).getByRole('button', { name: 'Drop', exact: true })).toBeVisible();
  for (const width of [768, 800, 834, 860]) {
    await page.setViewportSize({ width, height: 900 });
    const artist = inBar(page, 'Hollow Pines');
    await expect(artist).toBeVisible();
    expect(await artist.evaluate((one) => one.scrollWidth - one.clientWidth), `${width}`).toBe(0);
    expect((await measureBar(page)).toDrop, `${width}`).toBeGreaterThanOrEqual(8);
  }
});

test('in a window of 700 px the buttons at the end of the player have one size', async ({ context, page }) => {
  await page.setViewportSize({ width: 700, height: 900 });
  await openAlbum(context, page, nightGarden);
  const sizes = await Promise.all([/^Toggle Queue/, /^Toggle Lyrics/, /device/i].map((name) =>
    box(bar(page).getByRole('button', { name }).filter({ visible: true }).first())));
  expect(sizes.map(({ width, height }) => [width, height])).toEqual([[32, 32], [32, 32], [32, 32]]);
});

for (const [width, size] of [[1023, 125], [768, 150], [768, 200]] as const) {
  test(`the player holds the text size of ${size} percent at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 900 });
    await openAlbum(context, page, nightGarden);
    await page.addStyleTag({ content: `html { font-size: ${size * 0.16}px !important }` });
    await rows(page).nth(0).getByRole('button', { name: /^Play track 1/ }).click();
    await expect(inBar(page, 'Cold Frame')).toBeVisible();
    expect((await measureBar(page)).faults).toEqual([]);
  });
}

test('another edition is asked for once, says so, and waits while the list of transfers is old', async ({ context, page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const updates = await answerUpdates(page);
  updates.list([]);
  await openLibrary(context, page);
  const edition = { id: 'mb-1', title: 'Night Garden', artist: 'Hollow Pines', artist_id: null, release_date: '2020', cover_url: null, mbid: 'mb-1', track_count: 8, provider: 'musicbrainz' };
  await page.route('**/api/metadata/editions', (route) => route.fulfill({ json: [{ id: 'mb-1', title: 'Night Garden', year: '2020', disambiguation: 'Lantern pressing', track_count: 8 }] }));
  await page.route('**/api/metadata/album/detail', (route) => route.fulfill({ json: { album: edition, tracks: [] } }));
  await page.route('**/api/auto-download', (route) => route.fulfill({ json: { Accepted: { batch_id: 'batch-1' } } }));
  const asked = countDownloads(page);
  const choose = async () => {
    await page.getByRole('main').getByRole('button', { name: /edition/i }).first().click();
    await page.getByRole('option', { name: /Lantern pressing/ }).click();
  };
  await page.goto('/album/night');
  await choose();
  const main = page.getByRole('main');
  const button = main.getByRole('button', { name: /^(Download Edition|Downloading…)$/ });
  await expect(button).toHaveAccessibleName('Download Edition');

  updates.list(null);
  await updates.drop();
  const why = page.getByText('No connection to the server. You can download when it is back.');
  await page.waitForTimeout(1_500);
  await button.click();
  await expect(why).toBeVisible();
  expect(asked, 'nothing is asked for while the list is old').toEqual([]);
  updates.list([]);
  await expect(why).toBeHidden({ timeout: 15_000 });

  const width = (await button.boundingBox())!.width;
  await button.dblclick();
  await expect(button).toHaveAccessibleName('Downloading…');
  expect((await button.boundingBox())!.width).toBe(width);
  expect(asked).toHaveLength(1);
  // The answer to the request does not free it. Its files or a message from the server do.
  await visit(page, /Discover/);
  await page.goBack();
  await choose();
  await expect(button).toHaveAccessibleName('Downloading…');
  await button.click({ force: true });
  expect(asked).toHaveLength(1);
});
