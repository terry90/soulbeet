// Discover with new songs that the test answers for, and the full player of a phone.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { type BrowserContext, expect, type Locator, type Page, type Route } from '@playwright/test';
import { freshSession } from './app.js';
import { e2eRoot } from './env.js';

export const words = (locale: string): Record<string, string> => Object.assign({}, ...['player', 'discover', 'library', 'errors'].map((part) =>
  JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, `${part}.json`), 'utf8'))));

export const ok = (data: Record<string, unknown>) => ({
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

/** Answers a question for the sound of a song. */
export function answerSilence(route: Route): Promise<void> {
  const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range ?? '');
  const start = Number(range?.[1] ?? 0);
  const end = range?.[2] ? Math.min(Number(range[2]), silence.length - 1) : silence.length - 1;
  return route.fulfill({
    status: range ? 206 : 200,
    contentType: 'audio/wav',
    headers: {
      'accept-ranges': 'bytes',
      'access-control-allow-origin': '*',
      ...(range ? { 'content-range': `bytes ${start}-${end}/${silence.length}` } : {}),
    },
    body: silence.subarray(start, end + 1),
  });
}

export interface Server {
  /** What was asked, as "keep s0". */
  asked: string[];
  /** The answer waits for this. */
  answer?: Promise<void>;
  /** With 500, or with the status given here. */
  refuses?: boolean | number;
  /** The songs whose lyrics were asked for. */
  lyrics: string[];
}

interface Choices {
  /** Says why the first song was picked. */
  reason?: string;
  /** What the first song is called. */
  title?: string;
  /** The new songs come after this. */
  picks?: Promise<void>;
}

export async function openDiscover(context: BrowserContext, page: Page, choices: Choices = {}): Promise<Server> {
  const server: Server = { asked: [], lyrics: [] };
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
    if (method === 'stream') return answerSilence(route);
    const answers: Record<string, Record<string, unknown>> = {
      getStarred2: { starred2: {} },
      getPlaylists: { playlists: {} },
      getArtists: { artists: {} },
      getAlbumList2: { albumList2: {} },
    };
    return route.fulfill(ok(answers[method] ?? {}));
  });
  await page.route('**/api/client/lyrics?*', (route) => {
    server.lyrics.push(new URL(route.request().url()).searchParams.get('song_id')!);
    return route.fulfill({ json: [{
      lang: 'eng', synced: true, lines: Array.from({ length: 30 }, (_, i) => ({ start_ms: i * 2000, text: `Line ${i + 1} of the song` })),
    }] });
  });
  const waiting = () => picks
    .filter((pick) => !server.asked.some((asked) => asked.endsWith(` ${pick.song_id}`)) || server.refuses)
    .map((pick) => (pick.song_id !== 's0' ? pick : {
      ...pick,
      title: choices.title ?? pick.title,
      ...(choices.reason ? { reason: { kind: 'moment_match', mix_slug: 'x', mood_tag: choices.reason, genre: 'Ambient' } } : {}),
    }));
  await page.route('**/api/discovery/triage', async (route) => {
    await choices.picks;
    return route.fulfill({ json: waiting() });
  });
  await page.route('**/api/discovery/pending', async (route) => {
    await choices.picks;
    return route.fulfill({ json: waiting() });
  });
  await page.route(/\/api\/curation\/(keep|star|drop)$/, async (route) => {
    const what = route.request().url().split('/').pop()!;
    const { req } = route.request().postDataJSON() as { req: { song_id: string } };
    server.asked.push(`${what} ${req.song_id}`);
    await server.answer;
    if (server.refuses) {
      const status = server.refuses === true ? 500 : server.refuses;
      return route.fulfill({ status, json: { message: 'The disk is full', code: status } });
    }
    return route.fulfill({ json: {
      song_id: req.song_id, action: what === 'drop' ? 'dropped_discovery' : 'kept', promoted_discovery: what !== 'drop',
      starred: what === 'star' ? true : null, rating: null, deleted_from_disk: what === 'drop',
      archival_upgrade_queued: false, guard_preview: null, message: '',
    } });
  });
  await freshSession(context, page, 'decisions');
  await page.goto('/discover');
  if (!choices.picks) await expect(places(page.getByRole('main'))).toHaveCount(3, { timeout: 30_000 });
  return server;
}

export const places = (scope: Locator) => scope.locator('[data-decision]').first().getByRole('button');
/** What the three buttons are called. Their other words lie hidden in the page. */
export async function says(all: Locator, ...words: RegExp[]): Promise<void> {
  for (const [at, word] of words.entries()) await expect(all.nth(at)).toHaveAccessibleName(word);
}
export const boxes = (all: Locator) => all.evaluateAll((nodes) => nodes.map((node) => {
  const { x, y, width, height } = node.getBoundingClientRect();
  return { x, y, width, height };
}));

/** Presses `button` until `sign` shows. The buttons take no press for a moment after another song came. */
export const pressUntil = (button: Locator, sign: Locator) => expect(async () => {
  if (await sign.count() === 0) await button.click();
  await expect(sign).toBeVisible({ timeout: 300 });
}).toPass({ timeout: 10_000 });

export async function openPlayer(page: Page, locale = 'en', title = 'Paper Lanterns'): Promise<Locator> {
  const text = words(locale);
  const play = text['mix.card.play_aria']!.replace('{title}', title);
  await page.getByRole('main').getByRole('button', { name: play }).click();
  await page.getByRole('button', { name: text['player.expand_now_playing']! }).click();
  const sheet = page.getByRole('dialog');
  await expect(sheet.getByText(title)).toBeVisible();
  return sheet;
}

export const cover = (sheet: Locator) => sheet.locator('[class*="100cqw"]');

/** What has to stand still below the cover. */
export async function standingBelow(sheet: Locator) {
  return {
    title: await sheet.getByRole('heading', { name: 'Paper Lanterns' }).boundingBox(),
    play: await sheet.getByRole('button', { name: /^(Play|Pause)$/ }).boundingBox(),
    places: await boxes(places(sheet)),
  };
}
export const standing = async (sheet: Locator) => ({ cover: await cover(sheet).boundingBox(), ...(await standingBelow(sheet)) });
