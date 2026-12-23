// The buttons that decide about a new song: where they stand, that nothing moves around them, and
// that one press decides about one song, the one that was shown. The library is answered here.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';

const words = (locale: string): Record<string, string> => Object.assign({}, ...['player', 'discover'].map((part) =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, `${part}.json`), 'utf8'))));

const ok = (data: Record<string, unknown>) => ({
  json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...data } },
});
const picks = ['Paper Lanterns', 'Moth Lantern', 'Copper Rooms', 'Low Tide'].map((title, i) => ({
  id: `pick-${i}`, song_id: `s${i}`, title, artist: 'Static Harbor', album: 'Glass Atlas',
  path: `Discovery/${title}.flac`, folder_id: 'f', profile: 'Balanced', rating: null, status: 'Pending',
  created_at: new Date(Date.now() - 4 * 86_400_000).toISOString(),
}));

/** One minute of silence, so that the player has something to play. */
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

interface Server {
  /** What was asked, as "keep s0". */
  asked: string[];
  /** The answer waits for this. */
  answer?: Promise<void>;
  refuses?: boolean;
}

async function openDiscover(context: BrowserContext, page: Page): Promise<Server> {
  const server: Server = { asked: [] };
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
  await page.route('**/rest/**', (route) => {
    const url = new URL(route.request().url());
    const method = url.pathname.split('/').pop()!.replace('.view', '');
    if (method === 'stream') {
      const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range ?? '');
      const start = Number(range?.[1] ?? 0);
      const end = range?.[2] ? Math.min(Number(range[2]), silence.length - 1) : silence.length - 1;
      return route.fulfill({
        status: range ? 206 : 200,
        contentType: 'audio/wav',
        headers: {
          'accept-ranges': 'bytes',
          ...(range ? { 'content-range': `bytes ${start}-${end}/${silence.length}` } : {}),
        },
        body: silence.subarray(start, end + 1),
      });
    }
    const answers: Record<string, Record<string, unknown>> = {
      getStarred2: { starred2: {} },
      getPlaylists: { playlists: {} },
      getArtists: { artists: {} },
      getAlbumList2: { albumList2: {} },
    };
    return route.fulfill(ok(answers[method] ?? {}));
  });
  await page.route('**/api/client/lyrics?*', (route) => route.fulfill({ json: [{
    lang: 'eng', synced: true, lines: Array.from({ length: 30 }, (_, i) => ({ start_ms: i * 2000, text: `Line ${i + 1} of the song` })),
  }] }));
  const waiting = () => picks.filter((pick) => !server.asked.some((asked) => asked.endsWith(` ${pick.song_id}`)) || server.refuses);
  await page.route('**/api/discovery/triage', (route) => route.fulfill({ json: waiting() }));
  await page.route('**/api/discovery/pending', (route) => route.fulfill({ json: waiting() }));
  await page.route(/\/api\/curation\/(keep|star|drop)$/, async (route) => {
    const what = route.request().url().split('/').pop()!;
    const { req } = route.request().postDataJSON() as { req: { song_id: string } };
    server.asked.push(`${what} ${req.song_id}`);
    await server.answer;
    if (server.refuses) return route.fulfill({ status: 500, json: { message: 'The disk is full', code: 500 } });
    return route.fulfill({ json: {
      song_id: req.song_id, action: what === 'drop' ? 'dropped' : 'kept', promoted_discovery: what !== 'drop',
      starred: what === 'star' ? true : null, rating: null, deleted_from_disk: what === 'drop',
      archival_upgrade_queued: false, guard_preview: null, message: '',
    } });
  });
  await freshSession(context, page, 'decisions');
  await page.goto('/discover');
  await expect(places(page.getByRole('main'))).toHaveCount(3);
  return server;
}

const places = (scope: Locator) => scope.locator('[data-decision]').first().getByRole('button');
/** What the three buttons are called. Their other words lie hidden in the page. */
async function says(all: Locator, ...words: RegExp[]): Promise<void> {
  for (const [at, word] of words.entries()) await expect(all.nth(at)).toHaveAccessibleName(word);
}
const boxes = (all: Locator) => all.evaluateAll((nodes) => nodes.map((node) => {
  const { x, y, width, height } = node.getBoundingClientRect();
  return { x, y, width, height };
}));

async function openPlayer(page: Page, locale = 'en'): Promise<Locator> {
  const text = words(locale);
  const play = text['mix.card.play_aria']!.replace('{title}', 'Paper Lanterns');
  await page.getByRole('main').getByRole('button', { name: play }).click();
  await page.getByRole('button', { name: text['player.expand_now_playing']! }).click();
  const sheet = page.getByRole('dialog');
  await expect(sheet.getByText('Paper Lanterns')).toBeVisible();
  return sheet;
}

const cover = (sheet: Locator) => sheet.locator('[class*="100cqw"]');

/** What has to stand still below the cover. */
async function standingBelow(sheet: Locator) {
  return {
    title: await sheet.getByRole('heading', { name: 'Paper Lanterns' }).boundingBox(),
    play: await sheet.getByRole('button', { name: /^(Play|Pause)$/ }).boundingBox(),
    places: await boxes(places(sheet)),
  };
}
const standing = async (sheet: Locator) => ({ cover: await cover(sheet).boundingBox(), ...(await standingBelow(sheet)) });

for (const [width, height] of [[320, 640], [390, 844], [900, 700], [1440, 900]] as const) {
  test(`the three choices on the card stand 8 px apart and stay for the next song at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    const server = await openDiscover(context, page);
    const main = page.getByRole('main');
    await says(places(main), /^Drop$/, /^Favorite &\s*keep$/, /^Keep$/);
    // On a short screen the card has to come up from under the player first.
    await places(main).nth(2).click({ trial: true });
    const before = await boxes(places(main));
    expect(before[1]!.x - before[0]!.x - before[0]!.width).toBeCloseTo(8, 0);
    expect(before[2]!.x - before[1]!.x - before[1]!.width).toBeCloseTo(8, 0);
    expect(before[0]!.x).toBeGreaterThanOrEqual(0);
    expect(before[2]!.x + before[2]!.width).toBeLessThanOrEqual(width);

    await places(main).nth(2).click();
    await expect(main.getByText('Moth Lantern')).toBeVisible();
    expect(server.asked).toEqual(['keep s0']);
    expect(await boxes(places(main))).toEqual(before);
  });
}

test('a double press on Drop drops one song, and Undo brings it back before anything is deleted', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const main = page.getByRole('main');
  await places(main).first().dblclick();
  await expect(main.getByText('Moth Lantern')).toBeVisible();
  expect(server.asked).toEqual([]);
  await page.getByRole('button', { name: /^Undo/ }).click();
  await expect(main.getByText('Paper Lanterns')).toBeVisible();
  await page.waitForTimeout(6000);
  expect(server.asked).toEqual([]);

  await places(main).first().click();
  await expect.poll(() => server.asked, { timeout: 8000 }).toEqual(['drop s0']);
});

test('a refusal gives back the choices, the days left and the focus', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const line = sheet.getByRole('img', { name: /left/ });
  await expect(line).toBeVisible();
  const before = await standing(sheet);
  server.refuses = true;
  let answer = () => {};
  server.answer = new Promise((resolve) => { answer = resolve; });

  const keep = places(sheet).nth(2);
  await keep.focus();
  await page.keyboard.press('Enter');
  await expect(keep).toHaveAttribute('aria-busy', 'true');
  await says(places(sheet), /^Drop$/, /^Favorite &\s*keep$/, /^Keep$/);
  expect(await standing(sheet)).toEqual(before);
  // Whatever is pressed now, one answer is on its way.
  await page.keyboard.press('Enter');
  await places(sheet).first().click({ force: true });
  await keep.focus();
  await page.keyboard.press('Enter');
  answer();
  await expect(keep).not.toHaveAttribute('aria-busy', 'true');
  await says(places(sheet), /^Drop$/, /^Favorite &\s*keep$/, /^Keep$/);
  await expect(line).toBeVisible();
  await expect(keep).toBeFocused();
  expect(server.asked).toEqual(['keep s0']);
  expect(await standing(sheet)).toEqual(before);
});

test('nothing moves in the full player from the choice to the buttons of an own song', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const before = await standing(sheet);
  await places(sheet).nth(1).click();
  await says(places(sheet), /^Remove$/, /^Favorited$/, /^Kept$/);
  expect(await standing(sheet)).toEqual(before);
  await says(places(sheet), /^Remove$/, /^Favorited$/, /^Radio$/);
  expect(await standing(sheet)).toEqual(before);
  expect(server.asked).toEqual(['star s0']);
});

test('lyrics stand in the place of the cover and everything below stays', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const before = await standing(sheet);
  await sheet.getByRole('button', { name: 'Lyrics', exact: true }).click();
  await expect(sheet.getByText('Line 2 of the song')).toBeVisible();
  await expect(cover(sheet)).toHaveCount(0);
  expect({ cover: before.cover, ...(await standingBelow(sheet)) }).toEqual(before);
  // The words end above the line of the Discovery song and scroll.
  const words = await sheet.locator('.overflow-y-auto').filter({ hasText: 'Line 2 of the song' }).boundingBox();
  const line = await sheet.getByRole('img', { name: /left/ }).boundingBox();
  expect(words!.y + words!.height).toBeLessThanOrEqual(line!.y);
  await sheet.getByRole('button', { name: 'Lyrics', exact: true }).click();
  expect(await standing(sheet)).toEqual(before);
});

test('the three dots close when the song changes', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  // The players of the page are never in the document.
  await page.addInitScript(() => {
    const make = document.createElement.bind(document);
    const players: HTMLElement[] = [];
    document.createElement = ((name: string, options?: ElementCreationOptions) => {
      const made = make(name, options);
      if (name === 'audio') players.push(made);
      return made;
    }) as typeof document.createElement;
    Object.assign(window, { players });
  });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await sheet.getByRole('button', { name: 'More actions for Paper Lanterns' }).click();
  const menu = page.getByRole('menu');
  await expect(menu).toBeVisible();
  await expect.poll(() => page.evaluate(() => {
    const players = (window as unknown as { players: HTMLAudioElement[] }).players;
    const playing = players.find((audio) => audio.duration > 1 && !audio.paused);
    if (playing) playing.currentTime = playing.duration - 0.2;
    return document.querySelector('[role="dialog"] h2')?.textContent;
  })).toBe('Moth Lantern');
  await expect(menu).toHaveCount(0);
});

for (const [width, height, locale, name] of [
  [360, 560, 'en', 'a short phone'],
  [568, 320, 'en', 'a phone on its side'],
  [568, 320, 'ru', 'a phone on its side'],
  [600, 600, 'en', 'a square screen'],
] as const) {
  test.describe(`${name} in ${locale}`, () => {
    test.use({ locale, viewport: { width, height } });

    test('Play and the three choices are in view', async ({ context, page }) => {
      const text = words(locale);
      await openDiscover(context, page);
      const sheet = await openPlayer(page, locale);
      const play = sheet.getByRole('button', { name: new RegExp(`^(${text['player.play']}|${text['player.pause']})$`) });
      await expect(play).toBeInViewport({ ratio: 1 });
      for (const place of await places(sheet).all()) await expect(place).toBeInViewport({ ratio: 0.99 });
    });
  });
}

for (const locale of ['de', 'fr', 'es', 'ru']) {
  test.describe(`a narrow phone in ${locale}`, () => {
    test.use({ locale, viewport: { width: 320, height: 640 } });

    test('no word of the three choices is cut', async ({ context, page }) => {
      await openDiscover(context, page);
      const all = places(page.getByRole('main'));
      await expect(all.first()).toHaveAccessibleName(words(locale)['player.drop']!);
      // Three equal places hold the widest word, or there are signs alone.
      const every = ['drop', 'remove', 'favorite_and_keep', 'favorite_short', 'favorited', 'keep', 'kept', 'radio']
        .map((key) => words(locale)[`player.${key}`]!);
      const fits = await all.first().locator('..').evaluate((group, every) => {
        const lines = group.parentElement!.appendChild(document.createElement('div'));
        lines.style.cssText = 'position: absolute; width: min-content; font-size: 12px; font-weight: 600';
        lines.append(...every.map((word) => Object.assign(document.createElement('div'), { textContent: word })));
        const widest = lines.getBoundingClientRect().width;
        lines.remove();
        return 3 * widest + 2 * 8 <= group.getBoundingClientRect().width + 0.5;
      }, every);
      // The page brings its own letters for the others. The Russian ones are those of the computer.
      if (locale !== 'ru') expect(fits).toBe(true);
      for (const [at, key] of ['drop', 'favorite_and_keep', 'keep'].entries()) {
        const word = all.nth(at).getByText(words(locale)[`player.${key}`]!, { exact: true }).filter({ visible: true });
        await expect(word).toHaveCount(fits ? 1 : 0);
      }
      const cut = await all.evaluateAll((buttons, fits) => buttons.filter((button) =>
        (fits && button.scrollWidth > button.clientWidth + 1) || button.getBoundingClientRect().right > innerWidth - 14), fits);
      expect(cut).toHaveLength(0);
      const widths = (await boxes(all)).map((box) => Math.round(box.width));
      expect(new Set(widths).size, 'three equal places').toBe(1);
    });
  });
}
