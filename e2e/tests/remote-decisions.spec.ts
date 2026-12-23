// One window plays and another window decides about its songs, or moves the music. The room both are
// in is the real one. The music and what the server does with a decision are answered here.

import { type Browser, type BrowserContext, expect, type Locator, type Page, test, type WebSocketRoute } from '@playwright/test';
import { freshSession, loginViaApi } from '../helpers/app.js';

const seconds = 60;
const songs = Array.from({ length: 6 }, (_, i) => ({
  id: `s${i + 1}`, title: `Song ${i + 1}`, artist: 'Hollow Pines', album: 'Night Garden', albumId: 'night',
  track: i + 1, duration: seconds, suffix: 'wav',
}));

/** Silence, so that a song really plays and none ends during a test. */
function silence(): Buffer {
  const rate = 8000;
  const wav = Buffer.alloc(44 + rate * seconds, 128);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(36 + rate * seconds, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate, 28);
  wav.writeUInt16LE(1, 32);
  wav.writeUInt16LE(8, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(rate * seconds, 40);
  return wav;
}
const audio = silence();

type Decision = { what: string; song: string; confirmed?: boolean };
type Command = { type: string; index?: number; song_id?: string; song_ids?: string[] };

/** The part of the server that holds the library of the listener, for both windows. */
class Library {
  readonly waiting = new Set(['s1', 's2', 's3', 's4']);
  readonly favorites = new Set(['s5']);
  readonly stars = new Map([['s5', 5]]);
  readonly decisions: Decision[] = [];
  private readonly news: WebSocketRoute[] = [];
  private revision = 1_000_000;

  /** Tells every window about a decision, as the server does. */
  private tell(patch: Record<string, unknown>): void {
    this.revision += 1;
    const event = { DomainChanged: { domain: 'curation', rev: this.revision, curation_patch: patch } };
    for (const socket of this.news) socket.send(Buffer.from(JSON.stringify(event)));
  }

  private decide(what: string, req: { song_id: string; starred?: boolean; confirm_delete?: boolean }) {
    const id = req.song_id;
    this.decisions.push({ what, song: id, ...(what === 'drop' ? { confirmed: req.confirm_delete ?? false } : {}) });
    const promoted = this.waiting.delete(id) && what !== 'drop';
    if (what === 'star') this.favorites[req.starred ? 'add' : 'delete'](id);
    const starred = this.favorites.has(id);
    const action = what === 'drop' ? 'dropped_discovery' : what === 'keep' ? 'kept' : starred ? 'starred' : 'unstarred';
    this.tell({
      song_id: id, ...(what === 'drop' ? { dropped: true } : { kept: true }), ...(what === 'star' ? { starred } : {}),
    });
    return {
      song_id: id, action, promoted_discovery: promoted, starred: what === 'star' ? starred : null, rating: null,
      deleted_from_disk: false, archival_upgrade_queued: false, message: '',
    };
  }

  async serve(page: Page): Promise<void> {
    await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
      socket.connectToServer();
      this.news.push(socket);
    });
    await page.route('**/api/auth/me', async (route) => {
      const response = await route.fetch();
      if (!response.ok()) return route.fulfill({ response });
      return route.fulfill({ response, json: { ...(await response.json()), navidrome_status: 'Connected' } });
    });
    await page.route('**/api/client/bootstrap', async (route) => {
      const response = await route.fetch();
      if (!response.ok()) return route.fulfill({ response });
      const navidrome = {
        base_url: '/api/navidrome-proxy', username: 'listener', subsonic_salt: 's', subsonic_token: 't',
        api_version: '1.16.1', client_name: 'Soulbeet', server_version: '0.55.0',
      };
      return route.fulfill({ response, json: { ...(await response.json()), navidrome } });
    });
    const shown = (song: (typeof songs)[number]) => ({
      ...song, userRating: this.stars.get(song.id),
      ...(this.favorites.has(song.id) ? { starred: '2026-01-01T00:00:00Z' } : {}),
    });
    await page.route('**/rest/**', (route) => {
      const url = new URL(route.request().url());
      const method = url.pathname.split('/').pop()!.replace('.view', '');
      if (method === 'stream' || method === 'download') return route.fulfill({ contentType: 'audio/wav', body: audio });
      const song = songs.find(({ id }) => id === url.searchParams.get('id'));
      const favorites = songs.filter(({ id }) => this.favorites.has(id)).map(shown);
      const answers: Record<string, Record<string, unknown>> = {
        getSong: song ? { song: shown(song) } : {},
        getAlbumList2: { albumList2: {} },
        getPlaylists: { playlists: {} },
        getStarred2: { starred2: { song: favorites } },
        getArtists: { artists: {} },
      };
      const data = { status: 'ok', version: '1.16.1', ...(answers[method] ?? {}) };
      return route.fulfill({ json: { 'subsonic-response': data } });
    });
    await page.route('**/api/navidrome/library-songs', (route) =>
      route.fulfill({ json: {
        songs: songs.map((song) => ({ ...song, starred: this.favorites.has(song.id), user_rating: this.stars.get(song.id) })),
        total: songs.length, offset: 0, limit: 100,
      } }));
    await page.route(/\/api\/discovery\/(pending|triage)(\?|$)/, (route) =>
      route.fulfill({ json: songs.filter(({ id }) => this.waiting.has(id)).map(({ id, title, artist, album }) => ({
        id: `pick-${id}`, song_id: id, title, artist, album, path: `/music/${id}.wav`, folder_id: 'f', profile: 'Balanced',
        rating: null, status: 'Pending', created_at: new Date().toISOString(),
      })) }));
    for (const what of ['keep', 'star', 'drop']) {
      await page.route(`**/api/curation/${what}`, (route) => {
        const { req } = route.request().postDataJSON() as { req: Parameters<Library['decide']>[1] };
        return route.fulfill({ json: this.decide(what, req) });
      });
    }
  }
}

/** The connection of a window to the room, which a test can cut. */
class Room {
  readonly commands: Command[] = [];
  /** Everything that moves music, in the order this window sent it. */
  readonly moves: string[] = [];
  /** Music that is sent to this window never arrives. */
  deaf = false;
  /** What the window told the room, by its kind. */
  readonly told: string[] = [];
  /** How often the window came into the room. */
  joins = 0;
  /** How long the room waits for what this window plays. */
  lag = 0;
  /** The connection breaks right after the next message of this kind. */
  cutAfter: string | undefined;
  private isCut = false;
  private socket: WebSocketRoute | undefined;

  async watch(page: Page): Promise<void> {
    await page.routeWebSocket(/\/api\/ws\/connect/, (socket) => {
      if (this.isCut) return void socket.close();
      this.socket = socket;
      this.joins += 1;
      const server = socket.connectToServer();
      socket.onMessage((message) => {
        const sent = JSON.parse(message.toString()) as { type: string; command?: Command };
        this.told.push(sent.type);
        if (sent.type === 'send_command') this.commands.push(sent.command!);
        if (['transfer_to', 'claim_active'].includes(sent.type)) this.moves.push(sent.type);
        if (sent.type === 'update_state' && this.lag > 0) setTimeout(() => server.send(message), this.lag);
        else server.send(message);
        if (sent.type === this.cutAfter) {
          this.cutAfter = undefined;
          void this.cut();
        }
      });
      server.onMessage((message) => {
        const { command } = JSON.parse(message.toString()) as { command?: Command };
        if (this.deaf && command?.type === 'transfer_playback') return;
        socket.send(message);
      });
    });
  }

  async cut(): Promise<void> {
    this.isCut = true;
    await this.socket?.close();
  }

  mend(): void {
    this.isCut = false;
  }

  removals(): Command[] {
    return this.commands.filter(({ type }) => type === 'remove_from_queue');
  }
}

const player = (page: Page) => page.getByLabel('Audio player');
const inPlayer = (page: Page, name: string) => player(page).getByRole('button', { name, exact: true });
const drop = (page: Page) => inPlayer(page, 'Drop');
const keep = (page: Page) => inPlayer(page, 'Keep');
const devices = (page: Page) => page.getByRole('dialog', { name: 'Devices' });
const strip = (page: Page) => player(page).locator('[data-music-strip]:visible');
const row = (page: Page, name: string | RegExp) => devices(page).getByRole('listitem').filter({ hasText: name }).getByRole('button').first();

/** Opens Devices from the player. */
async function openDevices(page: Page) {
  await page.getByRole('button', { name: 'Devices', exact: true }).click();
  await expect(devices(page)).toBeVisible();
}

/** This window makes a sound itself, whatever its player shows. */
const isHeard = (page: Page) => page.evaluate(() => Array.from(document.querySelectorAll('audio')).some((audio) => !audio.paused));
/** Both windows for a while, so that a song that starts late is noticed. */
async function onlyHeardIn(heard: Page, silent: Page) {
  await expect.poll(() => isHeard(heard)).toBe(true);
  for (let look = 0; look < 10; look += 1) {
    expect(await isHeard(silent), 'never two at once').toBe(false);
    await silent.waitForTimeout(100);
  }
}

const elsewhere = (page: Page) => strip(page).filter({ hasText: /^(Playing|Paused) on / });
const reconnecting = (page: Page) => strip(page).filter({ hasText: /^Reconnecting to / });

/** Everything the player says from here on. */
async function listen(page: Page): Promise<() => Promise<string[]>> {
  await page.evaluate(() => {
    const said: string[] = [];
    Object.assign(window, { said });
    const look = () => said.push(document.querySelector('[data-bottom-bar]')?.textContent ?? '');
    new MutationObserver(look).observe(document.body, { subtree: true, childList: true, characterData: true });
  });
  return () => page.evaluate(() => (window as unknown as { said: string[] }).said);
}

/** A song that has only just come into the player takes no decision yet. */
const playerHasSettled = (page: Page) => page.waitForTimeout(700);

/** On a busy machine a window takes longer to start than any step in it. */
async function openLibrary(page: Page): Promise<void> {
  await page.goto('/library?tab=tracks');
  await expect(page.getByRole('main').getByText('Song 6', { exact: true })).toBeVisible({ timeout: 60_000 });
}

async function closeDevices(page: Page): Promise<void> {
  await page.keyboard.press('Escape');
  await expect(devices(page)).toHaveCount(0);
}

/** Brings the music into this window. */
async function playHere(page: Page): Promise<void> {
  await openDevices(page);
  await row(page, 'This browser').click();
  await closeDevices(page);
}

/** The controls come back to the music of this window. */
async function stopControlling(page: Page): Promise<void> {
  await openDevices(page);
  await devices(page).getByRole('button', { name: 'More for This browser' }).click();
  await page.getByRole('menuitem', { name: /^Stop controlling / }).click();
  await closeDevices(page);
}

async function transfer(page: Page): Promise<void> {
  await openDevices(page);
  await row(page, 'Another browser').click();
  await expect(elsewhere(page)).toBeVisible();
  await closeDevices(page);
  await playerHasSettled(page);
}

/** The kitchen plays the first song of the list and the other window controls it. */
async function openTwoWindows(browser: Browser, context: BrowserContext, page: Page, baseURL: string) {
  const library = new Library();
  const [room, roomThere] = [new Room(), new Room()];
  await library.serve(page);
  await room.watch(page);
  const { user } = await freshSession(context, page, 'remote');
  const kitchen = await browser.newContext({ baseURL, locale: 'en-US', viewport: page.viewportSize() });
  const there = await kitchen.newPage();
  await library.serve(there);
  await roomThere.watch(there);
  await loginViaApi(kitchen, user);
  await openLibrary(there);
  await there.getByRole('main').getByText('Song 1', { exact: true }).click();
  for (const window of [there, page]) {
    await expect(player(window)).toContainText('Song 1');
    await expect(drop(window)).toBeVisible();
  }
  await expect(inPlayer(page, 'Pause')).toBeVisible();
  await playerHasSettled(page);
  return { kitchen, library, room, roomThere, there };
}

test('a double press on Drop drops one song, and Undo brings it back to its place', async ({ baseURL, browser, context, page }) => {
  const { kitchen, library, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await drop(page).dblclick();
    for (const window of [there, page]) await expect(player(window)).toContainText('Song 2');
    await page.waitForTimeout(1_000);
    for (const window of [there, page]) await expect(player(window)).toContainText('Song 2');
    expect(room.removals()).toEqual([{ type: 'remove_from_queue', index: 0, song_id: 's1' }]);

    await page.getByRole('button', { name: 'Undo', exact: true }).click();
    await expect(page.getByText('Restored “Song 1”')).toBeVisible();
    await expect.poll(() => room.commands.at(-1)).toEqual({ type: 'enqueue_next', song_ids: ['s1'], taken_out: 1 });
    for (const window of [there, page]) await expect(player(window)).toContainText('Song 2');
    // The first press starts the song again if it has played for a while.
    await expect(async () => {
      await inPlayer(page, 'Previous track').click();
      await expect(player(there)).toContainText('Song 1', { timeout: 1_000 });
    }).toPass();
    for (const window of [there, page]) {
      await expect(player(window)).toContainText('Song 1');
      await expect(drop(window)).toBeVisible();
    }
    expect(library.decisions, 'nothing was dropped').toEqual([]);
  } finally {
    await kitchen.close();
  }
});

test('a drop without Undo is told to the server once and never as a confirmed deletion', async ({ baseURL, browser, context, page }) => {
  const { kitchen, library, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    // The keys are not held back, and still one song takes one decision.
    await page.keyboard.press('x');
    for (const window of [there, page]) await expect(player(window)).toContainText('Song 2');
    await expect.poll(() => library.decisions.length, { timeout: 15_000 }).toBe(1);
    expect(library.decisions).toEqual([{ what: 'drop', song: 's1', confirmed: false }]);
    await page.waitForTimeout(1_000);
    for (const window of [there, page]) await expect(player(window)).toContainText('Song 2');
    expect(room.removals()).toHaveLength(1);
  } finally {
    await kitchen.close();
  }
});

test('Keep and the favorite show in both windows and stay', async ({ baseURL, browser, context, page }) => {
  const { kitchen, library, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await keep(page).click();
    for (const window of [there, page]) await expect(inPlayer(window, 'Favorite')).toBeVisible();
    // Every state of the other window from here on still has to call it kept.
    for (const press of ['Pause', 'Play']) {
      await inPlayer(page, press).click();
      await expect(inPlayer(there, press === 'Pause' ? 'Play' : 'Pause')).toBeVisible();
      for (const window of [there, page]) await expect(drop(window)).toHaveCount(0);
    }
    await playerHasSettled(page);
    await inPlayer(page, 'Favorite').click();
    for (const window of [there, page]) await expect(inPlayer(window, 'Favorited')).toBeVisible();
    expect(library.decisions).toEqual([{ what: 'keep', song: 's1' }, { what: 'star', song: 's1' }]);
  } finally {
    await kitchen.close();
  }
});

test('a double click in the list of new songs drops one, also in the queue of the other window', async ({ baseURL, browser, context, page }) => {
  const { kitchen, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await page.getByRole('link', { name: 'Library', exact: true }).first().click();
    await page.getByRole('tab', { name: /^Discovery/ }).click();
    const rows = page.getByRole('main').getByRole('listitem');
    await expect(rows).toHaveCount(4);
    await rows.nth(1).getByRole('button', { name: 'Drop', exact: true }).dblclick();
    await expect(rows).toHaveCount(3);
    await page.waitForTimeout(1_000);
    await expect(rows).toHaveCount(3);
    await expect(page.getByRole('main')).toContainText('Song 3');
    expect(room.removals()).toEqual([{ type: 'remove_from_queue', index: 1, song_id: 's2' }]);
    await expect(player(there)).toContainText('Song 1');
    await inPlayer(page, 'Next track').click();
    for (const window of [there, page]) await expect(player(window)).toContainText('Song 3');
  } finally {
    await kitchen.close();
  }
});

test('control stays through a short break and ends when the other window is gone', async ({ baseURL, browser, context, page }) => {
  await page.clock.install();
  const { kitchen, library, room, roomThere, there } = await openTwoWindows(browser, context, page, baseURL!);
  roomThere.lag = 2_000;
  const said = await listen(page);
  try {
    for (const cut of [room, roomThere]) {
      const before = await drop(page).boundingBox();
      await cut.cut();
      await expect(reconnecting(page)).toBeVisible();
      await expect(player(page)).toContainText('Song 1');
      for (const button of [drop(page), keep(page)]) await expect(button).toHaveAttribute('aria-disabled', 'true');
      expect(await drop(page).boundingBox(), 'the buttons keep their places').toEqual(before);
      await page.keyboard.press('x');
      await page.keyboard.press('p');
      cut.mend();
      await page.clock.runFor(20_000);
      await expect(reconnecting(page)).toHaveCount(0, { timeout: 30_000 });
      await expect(drop(page)).not.toHaveAttribute('aria-disabled', 'true');
    }
    expect((await said()).filter((text) => !text.includes('Song 1')), 'the song stays on the screen').toEqual([]);
    expect(room.removals()).toEqual([]);
    expect(library.decisions).toEqual([]);

    await there.close();
    await expect(reconnecting(page)).toBeVisible();
    await page.clock.runFor(45_000);
    await expect(reconnecting(page)).toBeVisible();
    const lost = page.getByText(/disconnected\. You’re back on this device\./);
    await expect(async () => {
      await page.clock.runFor(1_000);
      await expect(lost).toBeVisible({ timeout: 200 });
    }).toPass({ intervals: [0], timeout: 30_000 });
    await expect(player(page)).not.toContainText('Song 1');
  } finally {
    await kitchen.close();
  }
});

test('Play All says why it cannot play while the other window is away, and plays here once control has ended', async ({ baseURL, browser, context, page }) => {
  await page.clock.install();
  const { kitchen, library, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  const playAll = page.getByRole('main').getByRole('button', { name: 'Play All', exact: true });
  try {
    await openLibrary(page);
    await expect(player(page)).toContainText('Song 1');
    await expect(playAll).toBeEnabled();
    // The window that came last becomes the active one when the playing one leaves. Nobody pressed
    // anything in it, so a browser plays nothing there.
    const idle = await kitchen.newPage();
    await library.serve(idle);
    await openLibrary(idle);
    await expect(elsewhere(idle)).toBeVisible();

    await there.close();
    await expect(reconnecting(page)).toBeVisible();
    for (let press = 0; press < 2; press += 1) {
      await playAll.click();
      await expect(page.getByText(/^Couldn’t reach .+\. Nothing was changed\.$/)).toBeVisible();
      await page.clock.runFor(8_000);
    }

    await page.clock.runFor(25_000);
    await expect(async () => {
      await page.clock.runFor(1_000);
      await expect(page.getByText(/disconnected\. You’re back on this device\./)).toBeVisible({ timeout: 200 });
    }).toPass({ intervals: [0], timeout: 30_000 });
    // One more window joins, so that everybody gets the list of devices again.
    const late = await kitchen.newPage();
    await library.serve(late);
    await openLibrary(late);
    await expect(elsewhere(late)).toBeVisible();
    await page.waitForTimeout(1_000);
    await expect(elsewhere(page)).toHaveCount(0);

    await playAll.click();
    await expect(player(page)).toContainText('Song 1');
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    await expect(elsewhere(page)).toHaveCount(0);
    await expect(drop(page)).not.toHaveAttribute('aria-disabled', 'true');
    expect(room.commands).toEqual([]);
  } finally {
    await kitchen.close();
  }
});

test('the music comes to this window and goes back with one message each, and never plays twice', async ({ baseURL, browser, context, page }) => {
  const { kitchen, room, roomThere, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await expect(strip(page)).toHaveText(/^Playing on /);
    await openDevices(page);
    await row(page, 'This browser').dblclick();
    await onlyHeardIn(page, there);
    await expect(strip(page)).toHaveCount(0);
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    await expect(player(page)).toContainText('Song 1');
    await expect(devices(page).getByText('Playing on this browser').last()).toBeVisible();
    expect(room.moves).toEqual(['claim_active']);

    // The music was moved away from the other window, so nothing is asked, whatever plays by now.
    await expect(row(page, 'Another browser')).toContainText('Nothing playing');
    await page.keyboard.press('Escape');
    await inPlayer(page, 'Next track').click();
    await expect(player(page)).toContainText('Song 2');
    await openDevices(page);
    await expect(row(page, 'Another browser')).toContainText('Nothing playing');
    await row(page, 'Another browser').dblclick();
    await expect(strip(page)).toHaveText(/^Playing on /);
    await expect(inPlayer(there, 'Pause')).toBeVisible();
    await expect(player(there)).toContainText('Song 2');
    await expect(strip(there)).toHaveCount(0);
    await onlyHeardIn(there, page);
    expect(room.moves).toEqual(['claim_active', 'transfer_to']);
    expect(roomThere.moves).toEqual([]);
    await page.keyboard.press('Escape');
    await expect(devices(page)).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Devices', exact: true })).toBeFocused();
  } finally {
    await kitchen.close();
  }
});

test('Devices works with the keyboard alone, closes with a click beside it, and leaves the player of a phone open', async ({ baseURL, browser, context, page }) => {
  const { kitchen, there } = await openTwoWindows(browser, context, page, baseURL!);
  const button = page.getByRole('button', { name: 'Devices', exact: true }).filter({ visible: true });
  try {
    await strip(page).focus();
    await page.keyboard.press('Enter');
    await expect(devices(page)).toBeVisible();
    await expect(async () => {
      await page.keyboard.press('Tab');
      await expect(row(page, 'This browser')).toBeFocused({ timeout: 100 });
    }).toPass({ intervals: [0], timeout: 5_000 });
    await page.keyboard.press('Enter');
    await onlyHeardIn(page, there);
    await expect(row(page, 'Another browser')).toBeFocused();
    await devices(page).getByRole('button', { name: 'Rename this device' }).press('Enter');
    await page.keyboard.press('Escape');
    await expect(devices(page).getByRole('button', { name: 'Rename this device' })).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(devices(page)).toHaveCount(0);
    await expect(button, 'the line that opened it is gone').toBeFocused();

    await openDevices(page);
    await page.mouse.click(300, 300);
    await expect(devices(page)).toHaveCount(0);

    await page.setViewportSize({ width: 390, height: 664 });
    await page.getByRole('button', { name: 'Expand Now Playing' }).filter({ visible: true }).first().click();
    const nowPlaying = page.getByRole('dialog', { name: 'Now Playing' });
    await nowPlaying.getByRole('button', { name: 'Devices', exact: true }).click();
    await expect(devices(page)).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(devices(page)).toHaveCount(0);
    await expect(nowPlaying).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(nowPlaying).toHaveCount(0);
  } finally {
    await kitchen.close();
  }
});

test('a window with music of its own is asked about first', async ({ baseURL, browser, context, page }) => {
  const { kitchen, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await page.goto('/library?tab=tracks');
    await expect(strip(page)).toHaveText(/^Playing on /);
    await openDevices(page);
    await devices(page).getByRole('button', { name: 'More for This browser' }).click();
    await page.getByRole('menuitem', { name: /^Stop controlling / }).click();
    await expect(strip(page)).toHaveCount(0);
    await page.keyboard.press('Escape');
    await page.getByRole('main').getByText('Song 5', { exact: true }).click();
    await expect(player(page)).toContainText('Song 5');
    await openDevices(page);
    const kitchenRow = row(page, 'Another browser');
    await expect(kitchenRow).toContainText('Song 1');
    const before = await devices(page).getByRole('heading', { name: 'Devices' }).boundingBox();
    await kitchenRow.click();
    await expect(devices(page).getByText('What should play there?')).toBeVisible();
    expect(await devices(page).getByRole('heading', { name: 'Devices' }).boundingBox(), 'nothing moves').toEqual(before);
    await page.waitForTimeout(1_000);
    expect(room.moves, 'the first tap changes nothing').toEqual([]);
    await onlyHeardIn(page, there);

    await devices(page).getByRole('button', { name: /^Song 5 / }).click();
    await expect(strip(page)).toHaveText(/^Playing on /);
    await expect(strip(there)).toHaveCount(0);
    await expect(player(there)).toContainText('Song 5');
    await onlyHeardIn(there, page);
    expect(room.moves).toEqual(['transfer_to']);
  } finally {
    await kitchen.close();
  }
});

test('an answer that comes after a break of the connection still brings the controls, and nothing plays twice', async ({ baseURL, browser, context, page }) => {
  const { kitchen, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await openDevices(page);
    await row(page, 'This browser').click();
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    await expect(strip(page)).toHaveCount(0);
    await page.waitForTimeout(600);
    room.cutAfter = 'transfer_to';
    await row(page, 'Another browser').click();
    await expect(inPlayer(there, 'Pause')).toBeVisible();
    await expect(strip(page)).toHaveText(/^Moving to /);
    await onlyHeardIn(there, page);

    room.mend();
    await expect(strip(page)).toHaveText(/^Playing on /, { timeout: 30_000 });
    await onlyHeardIn(there, page);
    expect(room.moves).toEqual(['claim_active', 'transfer_to']);
    expect(room.commands).toEqual([]);
  } finally {
    await kitchen.close();
  }
});

test('a song that was sent here does not start by itself when the connection is back after a long break', async ({ baseURL, browser, context, page }) => {
  await page.clock.install();
  const { kitchen, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    // The song is still loading here when the connection is cut.
    let asked = false;
    let arrive = () => {};
    const slow = new Promise<void>((resolve) => { arrive = resolve; });
    await page.route(/\/rest\/stream/, async (route) => {
      asked = true;
      await slow;
      await route.fallback();
    });
    // Sent from the other window: music that was asked for here is not held.
    await openDevices(there);
    await row(there, 'Another browser').click();
    await expect.poll(() => asked).toBe(true);
    await room.cut();
    await openDevices(page);
    await expect(row(page, 'Another browser')).toHaveCount(0);
    // The time passes as it does while a computer sleeps, so no try to connect falls into the break.
    await page.clock.setSystemTime(await page.evaluate(() => Date.now() + 11_000));
    room.mend();
    await expect(row(page, 'Another browser')).toBeVisible({ timeout: 30_000 });

    arrive();
    await page.waitForTimeout(2_000);
    expect(await isHeard(page), 'nothing starts by itself').toBe(false);
    await expect(inPlayer(page, 'Play')).toBeVisible();
    await page.keyboard.press('Escape');
    await inPlayer(page, 'Play').click();
    await expect.poll(() => isHeard(page)).toBe(true);
  } finally {
    await kitchen.close();
  }
});

test('without an answer the music waits here and says so, and starts only when the listener wants it', async ({ baseURL, browser, context, page }) => {
  const { kitchen, room, roomThere, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await openDevices(page);
    await row(page, 'This browser').click();
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    await expect(strip(page)).toHaveCount(0);
    roomThere.deaf = true;
    await page.waitForTimeout(600);
    await row(page, 'Another browser').click();
    await expect(strip(page)).toHaveText(/^Moving to /);
    await expect(inPlayer(there, 'Play')).toBeVisible();
    await expect(strip(page)).toHaveText(/ did not answer\. Paused here\.$/, { timeout: 15_000 });
    await page.waitForTimeout(2_000);
    for (const window of [there, page]) expect(await isHeard(window), 'nothing starts by itself').toBe(false);
    await expect(player(page)).toContainText('Song 1');

    const here = devices(page).getByRole('button', { name: 'Play here', exact: true });
    const [icon, words] = [await here.locator('svg').boundingBox(), await here.getByText('Play here').boundingBox()];
    expect(words!.x - icon!.x - icon!.width, 'the triangle stands beside its word').toBeCloseTo(8, 0);
    await here.click();
    await expect(strip(page)).toHaveCount(0);
    await onlyHeardIn(page, there);
    expect(room.moves).toEqual(['claim_active', 'transfer_to']);
  } finally {
    await kitchen.close();
  }
});

test('Stop controlling ends control at once while the connection is gone, and also afterwards', async ({ baseURL, browser, context, page }) => {
  const { kitchen, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    await room.cut();
    await expect(reconnecting(page)).toBeVisible();
    await stopControlling(page);
    await expect(reconnecting(page)).toHaveCount(0);
    await expect(player(page)).not.toContainText('Song 1');

    room.mend();
    await expect.poll(() => room.joins, { timeout: 60_000 }).toBe(2);
    await page.waitForTimeout(3_000);
    await expect(elsewhere(page)).toHaveCount(0);
    await expect(player(page)).not.toContainText('Song 1');
    await expect(inPlayer(there, 'Pause')).toBeVisible();
    expect(room.commands).toEqual([]);
  } finally {
    await kitchen.close();
  }
});

test('Play here brings the music of a window that is gone, and it does not play twice when that one is back', async ({ baseURL, browser, context, page }) => {
  const { kitchen, library, room, roomThere, there } = await openTwoWindows(browser, context, page, baseURL!);
  try {
    // A third window becomes the active one. Its own silence is not what the listener asked for.
    const third = await kitchen.newPage();
    await library.serve(third);
    await openLibrary(third);
    await expect(elsewhere(third)).toBeVisible();

    await roomThere.cut();
    await expect(reconnecting(page)).toBeVisible();
    await playHere(page);
    await expect(reconnecting(page)).toHaveCount(0);
    await expect(elsewhere(page)).toHaveCount(0);
    await expect(player(page)).toContainText('Song 1');
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    expect(room.told).not.toContain('claim_active');
    expect(room.commands).toEqual([]);

    await expect(inPlayer(there, 'Pause')).toBeVisible();
    roomThere.mend();
    await expect.poll(() => room.commands, { timeout: 60_000 }).toEqual([{ type: 'pause' }]);
    await page.waitForTimeout(3_000);
    expect(room.commands).toHaveLength(1);
    await expect(player(page)).toContainText('Song 1');
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    await expect(elsewhere(page)).toHaveCount(0);
  } finally {
    await kitchen.close();
  }
});

for (const choice of ['Keep', 'Drop'] as const) {
  test(`${choice} on the other window also counts for the queue that comes back here`, async ({ baseURL, browser, context, page }) => {
    const { kitchen, there } = await openTwoWindows(browser, context, page, baseURL!);
    try {
      await playHere(page);
      await expect(elsewhere(page)).toHaveCount(0);
      await expect(inPlayer(page, 'Pause')).toBeVisible();
      await transfer(page);
      await expect(drop(page)).toBeVisible();

      await (choice === 'Keep' ? keep(page) : drop(page)).click();
      for (const window of [there, page]) {
        await expect(player(window)).toContainText(choice === 'Keep' ? 'Song 1' : 'Song 2');
        await expect(drop(window)).toHaveCount(choice === 'Keep' ? 0 : 1);
      }
      await stopControlling(page);
      await expect(elsewhere(page)).toHaveCount(0);
      await expect(inPlayer(page, 'Play')).toBeVisible();
      await expect(player(page)).toContainText(choice === 'Keep' ? 'Song 1' : 'Song 2');
      await expect(drop(page)).toHaveCount(choice === 'Keep' ? 0 : 1);
    } finally {
      await kitchen.close();
    }
  });
}

test('a favorite with five stars keeps both when the music moves, in both directions', async ({ baseURL, browser, context, page }) => {
  const { kitchen, there } = await openTwoWindows(browser, context, page, baseURL!);
  const isFavorite = async (window: Page) => {
    await expect(player(window)).toContainText('Song 5');
    await expect(inPlayer(window, 'Favorited')).toBeVisible();
    await expect(player(window).getByRole('button', { name: /^Rated 5 out of 5 stars/ })).toBeVisible();
  };
  try {
    await there.getByRole('main').getByText('Song 5', { exact: true }).click();
    for (const window of [there, page]) await isFavorite(window);

    await playHere(page);
    await expect(elsewhere(page)).toHaveCount(0);
    await expect(inPlayer(page, 'Pause')).toBeVisible();
    await page.waitForTimeout(1_000);
    for (const window of [there, page]) await isFavorite(window);

    await transfer(page);
    await expect(elsewhere(there)).toHaveCount(0);
    await page.waitForTimeout(1_000);
    for (const window of [there, page]) await isFavorite(window);
  } finally {
    await kitchen.close();
  }
});

test('a deletion that was asked about before the break is not confirmed during it', async ({ baseURL, browser, context, page }) => {
  const { kitchen, library, room, there } = await openTwoWindows(browser, context, page, baseURL!);
  await page.route('**/api/curation/guard-preview/s5', (route) => route.fulfill({ json: {
    song_id: 's5', is_pending_discovery: false, can_delete: true, sole_owner: true, other_listeners: [], own_playlists: [], block_reason: null,
  } }));
  try {
    await there.getByRole('main').getByText('Song 5', { exact: true }).click();
    await openLibrary(page);
    await expect(player(page)).toContainText('Song 5');
    await playerHasSettled(page);
    await page.getByRole('main').getByRole('button', { name: 'More actions for Song 5', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Delete from Library' }).click();
    const sure = page.getByRole('dialog').getByRole('button', { name: 'Delete Permanently' });
    await expect(sure).toBeVisible();

    await room.cut();
    await expect(reconnecting(page)).toBeVisible();
    await sure.click();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page.getByText(/^Couldn’t reach .* Nothing was changed\.$/).first()).toBeVisible();
    // Undo would have been over by now.
    await page.waitForTimeout(7_000);
    expect(library.decisions).toEqual([]);
  } finally {
    await kitchen.close();
  }
});

for (const [width, height, words] of [[320, 568, true], [390, 844, true], [568, 320, false], [360, 440, false]] as const) {
  test.describe(`the full player at ${width} by ${height}`, () => {
    test.use({ viewport: { width, height } });

    test('says where the music is beside an Undo, and what is pressed stands where it stands without it', async ({ baseURL, browser, context, page }) => {
      const { kitchen, there } = await openTwoWindows(browser, context, page, baseURL!);
      try {
        const full = (window: Page) => window.getByRole('dialog', { name: 'Now Playing' });
        const box = async (at: Locator) => (await at.boundingBox())!;
        const places = async (window: Page) => {
          const sheet = full(window);
          const found: Record<string, unknown> = { title: await sheet.getByRole('heading').boundingBox() };
          for (const name of ['Previous track', 'Next track', 'Devices']) {
            found[name] = await sheet.getByRole('button', { name, exact: true }).boundingBox();
          }
          for (const [at, button] of (await sheet.locator('[data-decision]').getByRole('button').all()).entries()) {
            found[`choice ${at}`] = await button.boundingBox();
          }
          return found;
        };
        for (const window of [there, page]) {
          await window.getByRole('button', { name: 'Expand Now Playing' }).filter({ visible: true }).first().click();
          await expect(full(window).getByRole('heading')).toHaveText('Song 1');
        }
        // The other window plays the same song itself, without the line.
        const line = full(page).locator('[data-music-strip]:visible');
        await expect(full(there).locator('[data-music-strip]:visible')).toHaveCount(0);
        await expect(line).toHaveAccessibleName('Playing on Another browser');
        if (words) await expect(line).toHaveText('Playing on Another browser');
        else expect(await box(line)).toMatchObject({ width: 44, height: 44 });
        expect(await places(page)).toEqual(await places(there));

        await full(page).getByRole('button', { name: 'Drop', exact: true }).click();
        const undo = full(page).locator('[data-undo]').locator('..');
        await expect(undo).toBeVisible();
        await undo.evaluate((node) => Promise.all(node.getAnimations().map((animation) => animation.finished)));
        await expect(full(page).getByRole('heading')).toHaveText('Song 2');
        const [notice, about] = [await box(undo), await box(line)];
        expect(notice.y, 'below the line').toBeGreaterThanOrEqual(about.y + about.height);
        expect(notice.x).toBeGreaterThanOrEqual(0);
        expect(notice.x + notice.width).toBeLessThanOrEqual(width);
      } finally {
        await kitchen.close();
      }
    });
  });
}
