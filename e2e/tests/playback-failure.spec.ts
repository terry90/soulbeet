// A song that does not play: the player says why, offers the one thing that helps, and asks the
// music server once per press. The library is staged, so the answers can be chosen.

import { expect, test, type Page, type Route } from '@playwright/test';
import { freshSession } from '../helpers/app.js';
import { words } from '../helpers/discover.js';

const FIRST = 'Paper Lanterns';
const SECOND = 'Harbor Lights';
const RETRY = `Retry ${FIRST}`;

type Stream = 'plays' | 'refused' | 'waits';
type Details = 'known' | 'removed' | 'signed out' | 'waits';

/** A minute of silence, 8 kHz mono. */
function silence(): Buffer {
  const samples = 60 * 8000;
  const wav = Buffer.alloc(44 + samples, 128);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(36 + samples, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(8000, 24);
  wav.writeUInt32LE(8000, 28);
  wav.writeUInt16LE(1, 32);
  wav.writeUInt16LE(8, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(samples, 40);
  return wav;
}

const song = (id: string, title: string, track: number) => ({
  id, title, track, artist: 'Static Harbor', album: 'Glass Atlas', albumId: 'atlas',
  duration: 60, suffix: 'wav', contentType: 'audio/wav',
  // Without it the player asks for the song's details on its own.
  replayGain: { trackGain: 0, trackPeak: 1 },
});
const SONGS = [song('lanterns', FIRST, 1), song('harbor', SECOND, 2)];

const answer = (extra: object) => ({
  json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...extra } },
});

/** Stages a library with one album. What the server does with the first song can change later. */
async function stageAlbum(page: Page, { discovery = false } = {}) {
  const server: { stream: Stream; details: Details } = { stream: 'plays', details: 'known' };
  // Whether Soulbeet says where the music is, and how often the page asked.
  const soulbeet: { next: 'answers' | 'fails once' | 'waits' | 'knows none'; questions: number } = { next: 'answers', questions: 0 };
  const asked: string[] = [];
  const waiting: Route[] = [];
  const questions: Route[] = [];
  const audio = silence();

  // A machine without a network would call every failure its own.
  await page.addInitScript(() => {
    Object.defineProperty(Navigator.prototype, 'onLine', { get: () => true });
  });
  await page.route('**/api/system/health', (route) =>
    route.fulfill({ json: { downloader_online: true, navidrome_online: true } }),
  );
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    const me = (await response.json()) as Record<string, unknown>;
    return route.fulfill({ response, json: { ...me, navidrome_status: 'Connected' } });
  });
  const sayWhere = async (route: Route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    const boot = (await response.json()) as Record<string, unknown>;
    const navidrome = {
      base_url: '/api/navidrome-proxy', username: 'listener',
      subsonic_salt: 'staged-salt', subsonic_token: 'staged-token',
      api_version: '1.16.1', client_name: 'Soulbeet', server_version: '0.55.0',
    };
    return route.fulfill({ response, json: { ...boot, navidrome } });
  };
  await page.route('**/api/client/bootstrap', async (route) => {
    soulbeet.questions += 1;
    if (soulbeet.next === 'answers') return sayWhere(route);
    if (soulbeet.next === 'knows none') return route.continue();
    if (soulbeet.next === 'waits') {
      questions.push(route);
      return;
    }
    soulbeet.next = 'answers';
    return route.fulfill({ status: 503, body: '' });
  });
  if (discovery) {
    await page.route('**/api/discovery/pending*', (route) => route.fulfill({ json: [{
      id: 'pick', song_id: 'lanterns', title: FIRST, artist: 'Static Harbor', album: 'Glass Atlas', path: 'lanterns.wav',
      folder_id: 'f', profile: 'Balanced', rating: null, status: 'Pending', created_at: new Date().toISOString(),
    }] }));
  }
  await page.route('**/rest/**', (route) =>
    route.fulfill(answer({ playlists: {}, albumList2: {}, starred2: {}, artists: {} })),
  );
  await page.route('**/rest/getAlbum?*', (route) =>
    route.fulfill(answer({
      album: { id: 'atlas', name: 'Glass Atlas', artist: 'Static Harbor', songCount: 2, song: SONGS },
    })),
  );
  await page.route('**/rest/getSong*', (route) => {
    const id = new URL(route.request().url()).searchParams.get('id');
    if (id !== 'lanterns' || server.details === 'known') {
      return route.fulfill(answer({ song: SONGS.find((s) => s.id === id) }));
    }
    asked.push('details');
    if (server.details === 'waits') {
      waiting.push(route);
      return;
    }
    if (server.details === 'signed out') return route.fulfill({ status: 401, body: '' });
    return route.fulfill(answer({ status: 'failed', error: { code: 70, message: 'not found' } }));
  });
  await page.route('**/rest/stream*', (route) => {
    const query = new URL(route.request().url()).searchParams;
    if (query.get('id') === 'lanterns' && server.stream !== 'plays') {
      asked.push(query.get('format') === 'mp3' ? 'mp3' : 'original');
      if (server.stream === 'refused') return route.fulfill({ status: 503, body: '' });
      waiting.push(route);
      return;
    }
    return route.fulfill({ contentType: 'audio/wav', body: audio });
  });

  return {
    server,
    soulbeet,
    /** What the page asked for since the last look. */
    asked: () => asked.splice(0),
    /** The answers that Soulbeet still owes, or only the oldest ones. */
    sayWhere: (count = questions.length) => Promise.all(questions.splice(0, count).map(sayWhere)),
    letGo: () => Promise.all(waiting.splice(0).map((route) => route.abort().catch(() => undefined))),
    letPlay: () => Promise.all(waiting.splice(0).map((route) =>
      route.fulfill({ contentType: 'audio/wav', body: audio }).catch(() => undefined))),
  };
}

const bar = (page: Page) => page.locator('footer').filter({ visible: true });
const button = (page: Page, name: string) => bar(page).getByRole('button', { name, exact: true });
const says = (page: Page, text: string) =>
  bar(page).getByText(text, { exact: true }).filter({ visible: true }).first();

async function playAlbum(page: Page) {
  await page.goto('/album/atlas');
  await page.getByRole('main').getByRole('button', { name: 'Play', exact: true }).click();
  await expect(says(page, FIRST)).toBeVisible();
}

/** Opens the page again while Soulbeet does not say where the music is. */
async function reloadWithoutAnAnswer(page: Page, stage: Awaited<ReturnType<typeof stageAlbum>>) {
  stage.soulbeet.next = 'fails once';
  await page.reload();
  await expect(page.getByRole('main')).toContainText('Failed to load server configuration');
  await expect(says(page, FIRST)).toBeVisible();
}

const isSilent = (page: Page) => page.locator('audio').evaluateAll((decks) =>
  decks.every((deck) => (deck as HTMLAudioElement).paused),
);

test('a refused song says so, and each press on Retry asks for it once', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-refused');
  stage.server.stream = 'refused';
  await playAlbum(page);

  await expect(says(page, "Couldn't load this song")).toBeVisible();
  expect(stage.asked(), 'the MP3 version is the second try').toEqual(['original', 'mp3']);

  stage.server.stream = 'waits';
  await button(page, RETRY).dblclick();
  await expect(says(page, 'Retrying…')).toBeVisible();
  // The end of a double click neither pauses nor asks again.
  await page.waitForTimeout(700);
  expect(stage.asked()).toEqual(['original']);
  await expect(says(page, 'Retrying…')).toBeVisible();

  // It is on its way, so the button pauses it, and nothing starts afterwards.
  await button(page, 'Pause').click();
  await expect(button(page, 'Play')).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  await stage.letGo();
  await page.waitForTimeout(500);
  await expect(button(page, 'Play')).toBeVisible();
  // The MP3 version may load for the next press, but no sound starts.
  expect(stage.asked()).not.toContain('original');
  expect(await isSilent(page)).toBe(true);

  stage.server.stream = 'plays';
  await button(page, 'Play').click();
  await expect(button(page, 'Pause')).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
});

/** Notes which button lies at a point each time the page changes, and when. */
async function watchPlace(page: Page, name: string) {
  const box = (await button(page, name).boundingBox())!;
  const place = await page.evaluateHandle(({ x, y }) => {
    const seen: { name: string; at: number }[] = [];
    const look = () => {
      const there = document.elementFromPoint(x, y)?.closest('button')?.getAttribute('aria-label') ?? 'nothing';
      if (seen.at(-1)?.name !== there) seen.push({ name: there, at: performance.now() });
    };
    look();
    new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true });
    return seen;
  }, { x: box.x + box.width / 2, y: box.y + box.height / 2 });
  return () => place.jsonValue();
}

for (const width of [1024, 1280, 1600]) {
  test(`at ${width} px no tool stands under the second press beside the song`, async ({ context, page }) => {
    const stage = await stageAlbum(page);
    await page.setViewportSize({ width, height: 800 });
    await freshSession(context, page, `playback-second-press-${width}`);
    stage.server.stream = 'refused';
    await playAlbum(page);
    const retry = async () => {
      await expect(button(page, RETRY)).toBeVisible();
      const place = await watchPlace(page, RETRY);
      stage.server.stream = 'waits';
      await button(page, RETRY).click();
      await expect(button(page, 'Pause')).toBeVisible();
      // The end of a double click on Retry is over.
      await page.waitForTimeout(700);
      return place;
    };
    // The tools come back, and nothing lies there for as long as a double click may take.
    const staysEmpty = async (place: Awaited<ReturnType<typeof watchPlace>>) => {
      await expect(button(page, 'Favorite')).toBeVisible();
      const [failed, trying, empty, tool] = await place();
      expect([failed, trying, empty].map((there) => there?.name)).toEqual([RETRY, 'Pause', 'nothing']);
      if (tool) expect(tool.at - empty!.at, tool.name).toBeGreaterThan(490);
    };

    let place = await retry();
    await button(page, 'Pause').click();
    await expect(button(page, 'Play')).toBeVisible();
    await staysEmpty(place);

    await stage.letGo();
    stage.server.stream = 'refused';
    await button(page, 'Play').click();
    place = await retry();
    await stage.letPlay();
    await staysEmpty(place);
    await expect(button(page, 'Pause')).toBeVisible();
  });
}

test('the keyboard goes to Play when Retry finds the song removed', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-focus');
  stage.server.stream = 'refused';
  await playAlbum(page);
  await button(page, RETRY).focus();
  stage.server.details = 'removed';
  await page.keyboard.press('Enter');
  await expect(says(page, 'Removed from library')).toBeVisible();
  await expect(button(page, 'Play')).toBeFocused();
});

/** The words of the line under the title that can be read to their end. */
const whole = (page: Page) => page.evaluate(() => {
  const letters = document.createRange();
  return Array.from(document.querySelectorAll('footer *'))
    .filter((e) => e.childElementCount === 0 && ['Trying again…', 'Static Harbor'].includes(e.textContent!))
    .filter((e) => {
      letters.selectNodeContents(e);
      const box = letters.getBoundingClientRect();
      const middle = box.top + box.height / 2;
      // An artist may be shortened, as always.
      const ends = e.textContent === 'Static Harbor' ? [box.left + 1] : [box.left + 1, box.right - 1];
      return box.width > 0 && ends.every((x) => document.elementFromPoint(x, middle) === e);
    })
    .map((e) => e.textContent);
});

test('an attempt is read whole, or the artist stays', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-attempt');
  Object.assign(stage.server, { stream: 'refused', details: 'waits' });
  await playAlbum(page);
  await expect(says(page, 'Trying again…')).toBeVisible();

  const seen: Record<number, (string | null)[]> = {};
  for (const width of [260, 390, 768, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    seen[width] = await whole(page);
  }
  await expect(says(page, 'Trying again…'), 'the attempt was still under way').toHaveCount(1);
  expect(seen).toEqual({
    260: ['Static Harbor'], 390: ['Trying again…'], 768: ['Trying again…'], 1280: ['Trying again…'],
  });
});

test('an attempt leaves the line of a Discovery song as it was where the words do not fit', async ({ context, page }) => {
  const stage = await stageAlbum(page, { discovery: true });
  await freshSession(context, page, 'playback-attempt-discovery');
  await playAlbum(page);
  await expect(button(page, 'Pause')).toBeVisible();

  // The words fit from 320 px on. Below that the line has to look as if nothing happened.
  const line = async () => {
    await page.setViewportSize({ width: 300, height: 800 });
    return (await page.screenshot({ clip: (await says(page, 'Static Harbor').boundingBox())!, animations: 'disabled' })).toString('base64');
  };
  const playing = await line();
  await page.setViewportSize({ width: 768, height: 800 });
  Object.assign(stage.server, { stream: 'refused', details: 'waits' });
  await button(page, 'Next track').click();
  await button(page, 'Previous track').click();
  await expect(says(page, 'Trying again…')).toBeVisible();
  const trying = await line();
  for (const width of [320, 768, 820]) {
    await page.setViewportSize({ width, height: 800 });
    expect(await whole(page), `${width} px`).toEqual(['Trying again…']);
  }
  await expect(says(page, 'Trying again…'), 'the attempt was still under way').toHaveCount(1);
  expect(trying === playing, 'the line stays').toBe(true);
});

test('an expired sign-in leads to Settings', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-signed-out');
  Object.assign(stage.server, { stream: 'refused', details: 'signed out' });
  await playAlbum(page);

  await expect(says(page, 'No server connected')).toBeVisible();
  await expect(button(page, RETRY)).toHaveCount(0);
  await button(page, 'Open Settings').click();
  await expect(page).toHaveURL(/\/settings/);
});

test('a removed song offers nothing to press and Next goes on', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-removed');
  Object.assign(stage.server, { stream: 'refused', details: 'removed' });
  await playAlbum(page);

  await expect(says(page, 'Removed from library')).toBeVisible();
  await expect(button(page, RETRY)).toHaveCount(0);
  await expect(button(page, 'Play')).toBeDisabled();
  await button(page, 'Next track').click();
  await expect(says(page, SECOND)).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  await expect(button(page, 'Pause')).toBeVisible();
});

test('a server that does not say why is called silent after a few seconds', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-silent');
  Object.assign(stage.server, { stream: 'refused', details: 'waits' });
  await playAlbum(page);

  await expect(says(page, 'Trying again…')).toBeVisible();
  await expect(says(page, 'Server not answering')).toBeVisible();
  await expect(button(page, RETRY)).toBeVisible();
  expect(stage.asked()).toEqual(['original', 'mp3', 'details']);
});

test('Next while the reason is looked up plays the next song in peace', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-next');
  Object.assign(stage.server, { stream: 'refused', details: 'waits' });
  await playAlbum(page);

  await expect(says(page, 'Trying again…')).toBeVisible();
  const seen: string[] = [];
  await expect.poll(() => { seen.push(...stage.asked()); return seen; }).toContain('details');
  await button(page, 'Next track').click();
  await expect(says(page, SECOND)).toBeVisible();
  // Longer than the lookup may take, so its answer has come and gone.
  await page.waitForTimeout(5_000);
  await stage.letGo();
  await expect(says(page, SECOND)).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  await expect(button(page, 'Pause')).toBeVisible();
  expect(stage.asked()).toEqual([]);
});

for (const press of [RETRY, 'Next track']) {
  test(`${press} asks Soulbeet again after an answer that failed`, async ({ context, page }) => {
    const stage = await stageAlbum(page);
    await freshSession(context, page, 'playback-no-answer');
    await playAlbum(page);
    await expect(button(page, 'Pause')).toBeVisible();
    await reloadWithoutAnAnswer(page, stage);
    await expect(says(page, 'Server not answering')).toBeVisible();
    stage.soulbeet.questions = 0;

    await button(page, press).click();
    await expect(button(page, 'Pause')).toBeVisible();
    await expect(says(page, press === RETRY ? FIRST : SECOND)).toBeVisible();
    await expect(says(page, 'Static Harbor')).toBeVisible();
    await expect.poll(() => isSilent(page)).toBe(false);
    expect(stage.soulbeet.questions, 'one question for one press').toBe(1);
  });
}

/** Longer than the page waits for an answer. */
const AFTER_THE_WAIT = { timeout: 20_000 };

for (const first of ['fails once', 'waits'] as const) {
  test(`a question without an answer ends, and Retry asks again (the first one ${first})`, async ({ context, page }) => {
    const stage = await stageAlbum(page);
    await freshSession(context, page, 'playback-silent-soulbeet');
    await playAlbum(page);
    await expect(button(page, 'Pause')).toBeVisible();
    if (first === 'fails once') {
      await reloadWithoutAnAnswer(page, stage);
      await expect(says(page, 'Server not answering')).toBeVisible();
      stage.soulbeet.next = 'waits';
      await button(page, RETRY).click();
      await expect(says(page, 'Retrying…')).toBeVisible();
    } else {
      stage.soulbeet.next = 'waits';
      await page.reload();
      await expect(says(page, FIRST)).toBeVisible();
      await expect(button(page, 'Pause')).toBeVisible();
    }
    await expect(says(page, 'Server not answering')).toBeVisible(AFTER_THE_WAIT);

    stage.soulbeet.next = 'answers';
    stage.soulbeet.questions = 0;
    await button(page, RETRY).click();
    await expect.poll(() => isSilent(page)).toBe(false);
    await expect(button(page, 'Pause')).toBeVisible();
    await expect(says(page, 'Static Harbor')).toBeVisible();
    expect(stage.soulbeet.questions, 'one question for one press').toBe(1);

    // The old answer comes after all and changes nothing.
    await stage.sayWhere();
    await expect(button(page, 'Pause')).toBeVisible();
    expect(await isSilent(page)).toBe(false);
  });
}

test('an answer that comes late starts the song that waited for it', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-late-soulbeet');
  await playAlbum(page);
  await expect(button(page, 'Pause')).toBeVisible();
  await reloadWithoutAnAnswer(page, stage);
  stage.soulbeet.next = 'waits';
  await button(page, RETRY).click();
  await expect(says(page, 'Retrying…')).toBeVisible();
  await expect(says(page, 'Server not answering')).toBeVisible(AFTER_THE_WAIT);
  stage.soulbeet.questions = 0;
  await stage.sayWhere();
  await expect.poll(() => isSilent(page)).toBe(false);
  await expect(button(page, 'Pause')).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  expect(stage.soulbeet.questions).toBe(0);
});

test('a late answer still counts after Retry has asked again', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-slow-soulbeet');
  await playAlbum(page);
  await expect(button(page, 'Pause')).toBeVisible();
  stage.soulbeet.next = 'waits';
  stage.soulbeet.questions = 0;
  await page.reload();
  await expect(says(page, 'Server not answering')).toBeVisible(AFTER_THE_WAIT);
  await button(page, RETRY).click();
  await expect(says(page, 'Retrying…')).toBeVisible();
  await expect.poll(() => stage.soulbeet.questions).toBe(2);

  await stage.sayWhere(1);
  await expect.poll(() => isSilent(page)).toBe(false);
  await expect(button(page, 'Pause')).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();

  // The answer to Retry comes after that and disturbs nothing.
  await stage.sayWhere();
  await expect(button(page, 'Pause')).toBeVisible();
  expect(await isSilent(page)).toBe(false);
  expect(stage.soulbeet.questions).toBe(2);
});

const favorites = (page: Page) => page.getByRole('list', { name: words('en')['home.starred_tracks_aria']! });

/** Playlists, recent albums and starred songs, each with one entry. */
async function stageLists(page: Page) {
  const lists: Record<string, object> = {
    getPlaylists: { playlists: { playlist: [{ id: 'evenings', name: 'Slow Evenings', songCount: 1, owner: 'listener' }] } },
    getAlbumList2: { albumList2: { album: [{ id: 'night', name: 'Night Garden', artist: 'Hollow Pines', songCount: 1 }] } },
    getStarred2: { starred2: { song: [song('tide', 'Low Tide Lights', 3)] } },
  };
  for (const [method, list] of Object.entries(lists)) {
    await page.route(`**/rest/${method}*`, (route) => route.fulfill(answer(list)));
  }
}

async function showsTheLists(page: Page) {
  await expect(favorites(page)).toContainText('Low Tide Lights');
  await expect(page.getByRole('main')).toContainText('Night Garden');
  await expect(page.getByRole('complementary').first()).toContainText('Slow Evenings');
}

for (const [first, title] of [
  ['answers late', 'the late first answer, after Retry'],
  ['fails', 'Retry, after a refused first question'],
  ['never answers', 'Retry, while the first question has no answer'],
] as const) {
  test(`the lists of the library come with ${title}`, async ({ context, page }) => {
    const stage = await stageAlbum(page);
    await stageLists(page);
    await freshSession(context, page, 'lists-slow-soulbeet');
    await playAlbum(page);
    await expect(button(page, 'Pause')).toBeVisible();
    stage.soulbeet.next = first === 'fails' ? 'fails once' : 'waits';
    await page.goto('/');
    await expect(says(page, 'Server not answering')).toBeVisible(AFTER_THE_WAIT);
    await expect(favorites(page)).toHaveCount(0);

    stage.soulbeet.next = first === 'answers late' ? 'waits' : 'answers';
    stage.soulbeet.questions = 0;
    await button(page, RETRY).click();
    await expect.poll(() => stage.soulbeet.questions).toBe(1);
    if (first === 'answers late') await stage.sayWhere(1);
    await showsTheLists(page);
    await expect(button(page, 'Pause')).toBeVisible();
    await expect.poll(() => isSilent(page)).toBe(false);
  });
}

/** The page of the next load hears of changes. */
const hearsOfChanges = (page: Page) => new Promise((heard) => page.on('websocket', (socket) => {
  if (socket.url().includes('/api/downloads/updates')) socket.once('framereceived', heard);
}));

/** Another tab of the listener saves a setting. */
async function saveASettingElsewhere(page: Page) {
  const saved = await page.request.post('/api/settings', { data: { update: { accept_shares: false } } });
  expect(saved.ok(), `save settings: ${saved.status()}`).toBe(true);
}

test('the lists of the library come when a music server is connected later', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await stageLists(page);
  await freshSession(context, page, 'lists-connected-later');
  stage.soulbeet.next = 'knows none';
  const live = hearsOfChanges(page);
  await page.goto('/');
  await expect.poll(() => stage.soulbeet.questions).toBeGreaterThan(0);
  await live;
  stage.soulbeet.next = 'answers';
  await saveASettingElsewhere(page);
  await showsTheLists(page);
});

test('a song that gave up waits for Play when Soulbeet is heard of again', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-gave-up');
  await playAlbum(page);
  await expect(button(page, 'Pause')).toBeVisible();
  const live = hearsOfChanges(page);
  await reloadWithoutAnAnswer(page, stage);
  await expect(says(page, 'Server not answering')).toBeVisible();
  await live;
  stage.soulbeet.questions = 0;

  await saveASettingElsewhere(page);
  await expect.poll(() => stage.soulbeet.questions).toBe(1);
  await expect(button(page, 'Play')).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  // Time enough for a song to start.
  await page.waitForTimeout(1_500);
  expect(await isSilent(page), 'nobody pressed anything').toBe(true);
  await expect(button(page, 'Play')).toBeVisible();

  await button(page, 'Play').click();
  await expect.poll(() => isSilent(page)).toBe(false);
  await expect(button(page, 'Pause')).toBeVisible();
});

test('a song that still waits goes on when Soulbeet is heard of again', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-still-waits');
  await playAlbum(page);
  await expect(button(page, 'Pause')).toBeVisible();
  const live = hearsOfChanges(page);
  stage.soulbeet.next = 'waits';
  await page.reload();
  await expect(says(page, FIRST)).toBeVisible();
  await expect(button(page, 'Pause')).toBeVisible();
  await live;
  expect(await isSilent(page)).toBe(true);

  stage.soulbeet.next = 'answers';
  await saveASettingElsewhere(page);
  await expect.poll(() => isSilent(page)).toBe(false);
  await expect(button(page, 'Pause')).toBeVisible();
  await stage.sayWhere();
  await expect(button(page, 'Pause')).toBeVisible();
  expect(await isSilent(page)).toBe(false);
});

test('a paused song asks Soulbeet again when Play is pressed', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-paused-no-answer');
  await playAlbum(page);
  await button(page, 'Pause').click();
  await expect(button(page, 'Play')).toBeVisible();
  await reloadWithoutAnAnswer(page, stage);
  await expect(button(page, 'Play'), 'it stays paused and says nothing').toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  stage.soulbeet.questions = 0;

  await button(page, 'Play').click();
  await expect(button(page, 'Pause')).toBeVisible();
  await expect.poll(() => isSilent(page)).toBe(false);
  expect(stage.soulbeet.questions).toBe(1);
});

test('a paused song that does not load stays paused and silent', async ({ context, page }) => {
  const stage = await stageAlbum(page);
  await freshSession(context, page, 'playback-paused-refused');
  await playAlbum(page);
  await button(page, 'Pause').click();
  await expect(button(page, 'Play')).toBeVisible();
  stage.asked();
  stage.server.stream = 'refused';
  await page.reload();
  await expect.poll(() => stage.asked()).toContain('original');
  await page.waitForTimeout(1_000);
  stage.server.stream = 'plays';
  await page.waitForTimeout(2_000);
  await expect(button(page, 'Play')).toBeVisible();
  await expect(says(page, 'Static Harbor')).toBeVisible();
  expect(await isSilent(page)).toBe(true);
});
