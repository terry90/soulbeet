// The favorites as a section of Library: how a section is reached, what stands there while there are
// no songs, and what a press on a heart does. The library is answered here, so every request can be
// held back, fail or come late.

import { type BrowserContext, expect, type Locator, type Page, test, type WebSocketRoute } from '@playwright/test';
import { freshSession, loginViaUi, registerUser, uniqueUser } from '../helpers/app.js';

type Answer = 'yes' | 'refused' | 'unreachable' | 'down' | 'missing';
type Library = {
  linked: boolean;
  count: number;
  /** Every song is called this and its number. */
  title: string;
  /** What the next requests for the favorites and for a heart are answered. */
  favorites: () => Promise<Answer> | Answer;
  heart: () => Promise<Answer> | Answer;
  playlists: Answer;
  /** The page learns after this who is signed in. */
  account: () => Promise<void> | void;
  /** Every heart the server was asked for. */
  hearts: { song_id: string; starred: boolean }[];
  asked: number;
  /** Tells the page that a heart changed elsewhere, so it asks for the favorites again. */
  changed: () => void;
};

const song = (n: number, title: string) => ({
  id: `song-${n}`, title: `${title} ${n}`, artist: 'Hollow Pines', artistId: 'h', album: 'Night Garden', albumId: 'night',
  duration: 200, suffix: 'flac', userRating: n % 5, starred: new Date(1_780_000_000_000 - n * 60_000).toISOString(),
});

/** What Soulbeet answers when Navidrome did not take a heart. */
const heartFailed = (code: string, retry: string, message: string, status: number | null) => {
  const details = {
    code, stage: 'library_check', message, retry, cause: { service: 'navidrome', status, raw: message },
    retry_after_seconds: null, user_action: null,
  };
  return {
    status: 409,
    json: {
      message: `error running server function: ${message} (details: Some(Object {}))`, code: 409,
      data: { ServerError: { message, code: 409, details } },
    },
  };
};
const gone = heartFailed('navidrome_refused', 'not_retryable', 'data not found', 70);
const unreachable = heartFailed('navidrome_unreachable', 'same_source_later', 'connection refused (os error 111)', null);
const down = { status: 503, json: { message: 'connection refused (os error 111)', code: 503 } };

/** A minute of nothing, so that a song plays. */
const silence = (() => {
  const wav = Buffer.alloc(44 + 60 * 8000, 128);
  wav.write('RIFF');
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(8000, 24);
  wav.writeUInt32LE(8000, 28);
  wav.writeUInt16LE(1, 32);
  wav.writeUInt16LE(8, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(wav.length - 44, 40);
  return wav;
})();

/** Opens `path`, or the same page anew, and waits for the app to start: a busy computer needs longer for that. */
async function visit(page: Page, path?: string): Promise<void> {
  await (path ? page.goto(path) : page.reload());
  await expect(main(page)).toBeVisible({ timeout: 60_000 });
}

/** Signs in and answers for the music server the way the library it gives says at that moment. */
async function signIn(context: BrowserContext, page: Page, start: Partial<Library> = {}): Promise<Library> {
  const library = await answerFor(page, start);
  await freshSession(context, page, 'favorites');
  return library;
}

async function answerFor(page: Page, start: Partial<Library> = {}): Promise<Library> {
  const sockets: WebSocketRoute[] = [];
  let rev = 1_000;
  const changed = () => {
    rev += 1;
    const event = Buffer.from(JSON.stringify({ DomainChanged: { domain: 'curation', rev } }));
    for (const socket of sockets) socket.send(event);
  };
  const library: Library = {
    linked: true, count: 3, title: 'Song', favorites: () => 'yes', heart: () => 'yes', playlists: 'yes', account: () => undefined, hearts: [], asked: 0,
    changed, ...start,
  };
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    socket.connectToServer();
    sockets.push(socket);
  });
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    await library.account();
    const boot = (await response.json()) as { user?: { username?: string } };
    const navidrome = library.linked
      ? {
          base_url: '/api/navidrome-proxy', username: boot.user?.username ?? 'listener', subsonic_salt: 's', subsonic_token: 't',
          api_version: '1.16.1', client_name: 'Soulbeet', server_version: '0.55.0',
        }
      : null;
    return route.fulfill({ response, json: { ...boot, navidrome } });
  });
  await page.route('**/rest/**', async (route) => {
    const method = new URL(route.request().url()).pathname.split('/').pop()!.replace('.view', '');
    const answer = (data: Record<string, unknown>) =>
      route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...data } } });
    if (method === 'stream') return route.fulfill({ contentType: 'audio/wav', body: silence });
    if (method === 'getStarred2') {
      library.asked += 1;
      const songs = Array.from({ length: library.count }, (_, n) => song(n, library.title));
      const verdict = await library.favorites();
      return verdict === 'yes' ? answer({ starred2: { song: songs } }) : route.fulfill(down);
    }
    if (method === 'getPlaylists') {
      return library.playlists === 'yes' ? answer({ playlists: { playlist: [] } }) : route.fulfill(down);
    }
    return answer({ albumList2: {}, artists: {} });
  });
  await page.route('**/api/curation/star', async (route) => {
    const { req } = route.request().postDataJSON() as { req: { song_id: string; starred: boolean } };
    library.hearts.push({ song_id: req.song_id, starred: req.starred });
    if (route.request().resourceType() === 'ping') return route.fulfill({ status: 200 });
    const verdict = await library.heart();
    if (verdict === 'down') return route.fulfill(down);
    // What a proxy says while Soulbeet restarts.
    if (verdict === 'missing') return route.fulfill({ status: 404, contentType: 'text/html', body: '<h1>404 page not found</h1>' });
    if (verdict === 'refused') return route.fulfill(gone);
    if (verdict === 'unreachable') return route.fulfill(unreachable);
    return route.fulfill({
      json: {
        song_id: req.song_id, action: req.starred ? 'starred' : 'unstarred', message: '', starred: req.starred,
        promoted_discovery: false, archival_upgrade_queued: false, deleted_from_disk: false,
      },
    });
  });
  return library;
}

/** A page that crashed still shows its songs, so nothing else would tell. */
let crashes: string[] = [];
test.beforeEach(({ page }) => {
  crashes = [];
  page.on('console', (line) => { if (line.text().startsWith('panicked at')) crashes.push(line.text()); });
});
test.afterEach(() => expect(crashes).toEqual([]));

/** A promise and the function that settles it. */
function gate<T>(): [Promise<T>, (value: T) => void] {
  let open: (value: T) => void = () => undefined;
  return [new Promise<T>((resolve) => { open = resolve; }), (value) => open(value)];
}

const main = (page: Page) => page.getByRole('main');
const list = (page: Page) => main(page).getByRole('list', { name: 'Favorite songs', exact: true });
const rows = (page: Page) => list(page).getByRole('listitem');
const button = (page: Page, name: string | RegExp) => main(page).getByRole('button', { name, exact: true });
const heart = (page: Page, n: number) => button(page, `Remove Song ${n} from favorites`);
/** One bar tells what happened, and Undo in it takes it back. */
const undo = (page: Page) => page.getByRole('button', { name: 'Undo', exact: true });
/** Longer than Undo stands. */
const undone = { timeout: 8_000 };
const sections = (page: Page) => main(page).getByRole('combobox', { name: 'Library sections' });

const names = ['Playlists', 'Tracks', 'Albums', 'Artists', 'Favorites', 'Discovery', 'Care', 'Stats'];
const slugs = ['playlists', 'tracks', 'albums', 'artists', 'starred', 'discovery', 'care', 'stats'];

/** How far everything but the list `inside` is scrolled. */
const scrolled = (page: Page) =>
  page.evaluate(() => {
    const moved = Array.from(document.querySelectorAll('*')).filter((e) => !e.closest('[role=listbox]') && (e.scrollTop || e.scrollLeft));
    return [window.scrollX, window.scrollY, ...moved.map((e) => `${e.tagName} ${e.scrollLeft} ${e.scrollTop}`)];
  });

/** Whether all of `item` is inside the box of `frame` and of the window. */
async function inView(page: Page, item: Locator, frame: Locator): Promise<void> {
  await expect.poll(async () => {
    const [a, b] = [(await item.boundingBox())!, (await frame.boundingBox())!];
    const { width, height } = page.viewportSize()!;
    const bars = await page.locator('[data-bottom-bar]:visible').evaluateAll((all) => all.map((bar) => bar.getBoundingClientRect().top));
    return a.x >= Math.max(0, b.x) && a.y >= b.y - 0.5 && a.x + a.width <= Math.min(width, b.x + b.width) + 0.5
      && a.y + a.height <= Math.min(height, b.y + b.height, ...bars) + 0.5;
  }).toBe(true);
}

/** The button names the open section in full, and the open list has it marked and in view. */
async function marked(page: Page, name: string, control = sections(page)): Promise<void> {
  await expect(control).toHaveText(new RegExp(`^${name}`));
  await inView(page, control.getByText(name, { exact: true }), control);
  const before = await scrolled(page);
  await control.click();
  const open = page.getByRole('listbox');
  await expect(open.getByRole('option')).toHaveCount(names.length);
  const chosen = open.getByRole('option', { selected: true });
  await expect(chosen).toHaveText(name);
  await inView(page, chosen, open);
  expect(await scrolled(page)).toEqual(before);
  // Whoever scrolls the list is left alone.
  const end = await open.evaluate((menu) => { menu.scrollTop = menu.scrollHeight; return menu.scrollTop; });
  await page.evaluate(() => new Promise((done) => { requestAnimationFrame(() => requestAnimationFrame(done)); }));
  expect(await open.evaluate((menu) => menu.scrollTop)).toBe(end);
  await page.keyboard.press('Escape');
  await expect(open).toHaveCount(0);
  await expect(control).toBeFocused();
}

for (const [width, height] of [[320, 568], [390, 844]] as const) {
  test(`the open section is named and marked in view at ${width} px`, async ({ context, page }) => {
    // It starts the app a dozen times.
    test.slow();
    await page.setViewportSize({ width, height });
    await signIn(context, page);
    for (const [n, slug] of slugs.entries()) {
      await visit(page, `/library?tab=${slug}`);
      await marked(page, names[n]!);
    }

    // From the command search, with another section open.
    await visit(page, '/library?tab=playlists');
    await expect(sections(page)).toHaveText(/^Playlists/);
    await page.keyboard.press('Control+k');
    const search = page.getByRole('dialog');
    await search.getByRole('textbox').fill('library care');
    await search.getByRole('option', { name: /Library Care/ }).first().click();
    await expect(page).toHaveURL(/tab=care$/);
    await marked(page, 'Care');

    // From the list, and back to it by its address.
    await sections(page).click();
    await page.getByRole('option', { name: 'Stats', exact: true }).click();
    await expect(page).toHaveURL(/tab=stats$/);
    await marked(page, 'Stats');
    await visit(page);
    await marked(page, 'Stats');

    // In another language, whose names are longer.
    await visit(page, '/settings');
    await page.getByRole('combobox', { name: 'Display language' }).click();
    await page.getByRole('option', { name: /Русский/ }).click();
    await expect(page.locator('html')).toHaveAttribute('lang', 'ru');
    await visit(page, '/library?tab=stats');
    const control = main(page).getByRole('combobox').first();
    const name = (await control.locator('span > span').first().textContent())!;
    expect(name).not.toBe('Stats');
    await marked(page, name.trim(), control);
  });

  test(`songs stand on the page margin and nothing moves while they load at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    const [ready, answer] = gate<Answer>();
    await signIn(context, page, { favorites: () => ready });
    await visit(page, '/library?tab=starred');
    await expect(main(page).getByRole('status', { name: 'Loading favorites' })).toBeVisible();
    await expect(button(page, 'Play All')).toHaveAttribute('aria-disabled', 'true');
    const line = await button(page, 'Shuffle').boundingBox();
    answer('yes');
    await expect(rows(page)).toHaveCount(3);
    expect(await button(page, 'Shuffle').boundingBox()).toEqual(line);

    const places = await rows(page).evaluateAll((all) => all.map((row) => {
      const cover = row.querySelector('button[aria-hidden="true"]')!.getBoundingClientRect();
      const dots = row.querySelector('[aria-label^="More actions"] svg')!.getBoundingClientRect();
      return { top: row.getBoundingClientRect().top, cover: cover.left, dots: dots.right };
    }));
    expect(places.map(({ cover }) => cover)).toEqual([14, 14, 14]);
    expect(places.map(({ top }) => Math.round(top - places[0]!.top))).toEqual([0, 66, 132]);
    // The outer dot ends 2 px inside its icon.
    expect(places.map(({ dots }) => dots)).toEqual([width - 12, width - 12, width - 12]);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  });
}

for (const [language, tag, make, bring] of [
  ['English', 'en', 'New Playlist', 'Import Playlist'], ['Deutsch', 'de', 'Neue Playlist', 'Playlist importieren'],
  ['Русский', 'ru', 'Новый плейлист', 'Импорт плейлиста'],
] as const) {
  test(`both buttons above the playlists share one line at 320 px, ${language}`, async ({ context, page }) => {
    await page.setViewportSize({ width: 320, height: 568 });
    await signIn(context, page);
    if (tag !== 'en') {
      await visit(page, '/settings');
      await page.getByRole('combobox', { name: 'Display language' }).click();
      await page.getByRole('option', { name: new RegExp(language) }).click();
      await expect(page.locator('html')).toHaveAttribute('lang', tag);
    }
    await visit(page, '/library?tab=playlists');
    // The page without playlists offers the import once more, below.
    const boxes = async () => [(await button(page, make).boundingBox())!, (await button(page, bring).first().boundingBox())!];
    await expect(button(page, make)).toBeVisible();
    const [first, second] = await boxes();
    expect([second!.y, second!.height]).toEqual([first!.y, first!.height]);
    expect(first!.x).toBe(14);
    expect(first!.x + first!.width).toBeLessThan(second!.x);
    expect(second!.x + second!.width).toBeLessThanOrEqual(306);
    for (const box of [first!, second!]) expect(box.width).toBeGreaterThanOrEqual(44);
  });
}

test('every section is a tab where all names fit, and the keys go through them', async ({ context, page }) => {
  await signIn(context, page);
  await visit(page, '/library?tab=starred');
  const tabs = main(page).getByRole('tablist', { name: 'Library sections' }).getByRole('tab');
  await expect(tabs).toHaveCount(names.length);
  await expect(sections(page)).toHaveCount(0);
  const chosen = main(page).getByRole('tablist', { name: 'Library sections' }).getByRole('tab', { selected: true });
  // The line under the tabs says how many, so no tab moves when a number comes or changes.
  await expect(main(page)).toContainText('3 songs');
  expect((await tabs.allInnerTexts()).map((text) => text.trim())).toEqual(names);
  await chosen.focus();
  for (const [key, name] of [['ArrowRight', 'Discovery'], ['End', 'Stats'], ['ArrowRight', 'Playlists'], ['ArrowLeft', 'Stats'], ['Home', 'Playlists']]) {
    await page.keyboard.press(key!);
    await expect(chosen).toHaveText(new RegExp(`^${name}`));
    await expect(chosen).toBeFocused();
  }
  await expect(page).toHaveURL(/tab=playlists$/);
});

test('nothing is called missing before the connection and the songs are known', async ({ context, page }) => {
  const library = await signIn(context, page, { linked: false });
  await visit(page, '/library?tab=starred');
  await expect(main(page)).toContainText('Link Navidrome to see your favorite songs.');
  await expect(button(page, 'Play All')).toHaveAttribute('aria-disabled', 'true');
  await button(page, 'Connect Navidrome').click();
  await expect(page).toHaveURL(/\/settings\?tab=account/);

  // Playlists that do not answer leave the favorites alone.
  const [first, fail] = gate<Answer>();
  Object.assign(library, { linked: true, count: 0, playlists: 'down', favorites: () => first });
  await visit(page, '/library?tab=starred');
  await expect(main(page).getByRole('status', { name: 'Loading favorites' })).toBeVisible();
  await expect(main(page)).not.toContainText('Tap the heart on any song');
  fail('down');
  await expect(main(page)).toContainText('Couldn’t load favorites');
  await expect(main(page)).not.toContainText('os error');

  const [second, succeed] = gate<Answer>();
  library.favorites = () => second;
  const asked = library.asked;
  await button(page, 'Retry').click();
  await button(page, 'Retry').click({ force: true });
  await expect.poll(() => library.asked).toBe(asked + 1);
  succeed('yes');
  await expect(main(page)).toContainText('Tap the heart on any song to find it here.');
  expect(library.asked).toBe(asked + 1);
  await button(page, 'Find a song').click();
  await expect(page).toHaveURL(/\/search/);
});

for (const [width, language] of [[320, 'en'], [390, 'en'], [390, 'de'], [1280, 'en']] as const) {
  test(`songs stay when they cannot be asked for again, and no button changes for Retry at ${width} px in ${language}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    const library = await signIn(context, page);
    if (language === 'de') {
      await visit(page, '/settings');
      await page.getByRole('combobox', { name: 'Display language' }).click();
      await page.getByRole('option', { name: /Deutsch/ }).click();
      await expect(page.locator('html')).toHaveAttribute('lang', 'de');
    }
    const [play, mix, again, failed, count, songs] = language === 'de'
      ? ['Alle abspielen', 'Zufall', 'Erneut versuchen', 'Nicht aktualisiert', '3 Titel', 'Favoriten']
      : ['Play All', 'Shuffle', 'Retry', 'Couldn’t refresh', '3 songs', 'Favorite songs'];
    const rows = (page: Page) => main(page).getByRole('list', { name: songs, exact: true }).getByRole('listitem');
    const places = async () => [await button(page, play!).boundingBox(), await button(page, mix!).boundingBox()];
    await visit(page, '/library?tab=starred');
    await expect(rows(page)).toHaveCount(3);
    const before = await places();
    library.favorites = () => 'down';
    library.changed();
    const reason = main(page).locator('[data-list-status] p');
    await expect(reason).toHaveText(new RegExp(`^${failed}`));
    await expect(rows(page)).toHaveCount(3);
    await expect(main(page)).not.toContainText('Couldn’t load favorites');
    expect(await places()).toEqual(before);
    // All of the reason can be read, and Retry stands 8 px after it with nothing of Play All in reach.
    expect(await reason.evaluate((e) => e.scrollWidth <= e.clientWidth && e.scrollHeight <= e.clientHeight)).toBe(true);
    const words = await reason.evaluate((e) => {
      const range = document.createRange();
      range.selectNodeContents(e);
      return range.getBoundingClientRect().right;
    });
    const retry = (await button(page, again!).boundingBox())!;
    expect(Math.abs(retry.x - words - 8)).toBeLessThanOrEqual(1.5);
    expect(retry.x + retry.width).toBeLessThanOrEqual(before[0]!.x);

    const [late, succeed] = gate<Answer>();
    library.favorites = () => late;
    const asked = library.asked;
    await button(page, again!).click();
    await expect.poll(() => library.asked).toBe(asked + 1);
    // It turns, and a second press asks nothing.
    await expect(button(page, again!).locator('.animate-spin')).toHaveCount(1);
    await button(page, again!).click({ force: true });
    expect(await places()).toEqual(before);
    succeed('yes');
    await expect(main(page)).toContainText(count!);
    await expect(button(page, again!)).toHaveCount(0);
    expect(library.asked).toBe(asked + 1);
    expect(await places()).toEqual(before);
  });
}

test('all favorites play, in pages of a hundred, newest first', async ({ context, page }) => {
  await signIn(context, page, { count: 121 });
  await visit(page, '/library?tab=starred');
  await expect(main(page)).toContainText('121 songs');
  await expect(rows(page)).toHaveCount(100);
  await expect(rows(page).first()).toContainText('Song 0');
  await rows(page).last().scrollIntoViewIfNeeded();
  await expect(rows(page)).toHaveCount(121);
  await expect(rows(page).last()).toContainText('Song 120');
  await button(page, 'Play All').click();
  await expect(page.getByLabel('Audio player')).toContainText('Song 0');
});

test('a heart is taken off at once, asked for once, and an older list does not bring the song back', async ({ context, page }) => {
  const library = await signIn(context, page);
  await visit(page, '/library?tab=starred');
  await expect(main(page)).toContainText('3 songs');

  const [saved, save] = gate<Answer>();
  library.heart = () => saved;
  // The second press of a double click falls on the song that moved up.
  await heart(page, 0).dblclick();
  await expect(rows(page)).toHaveCount(2);
  await expect(main(page)).toContainText('2 songs');
  await expect(heart(page, 1)).toBeVisible();
  await expect(page.getByText('Removed from Favorites: Song 0')).toBeVisible();
  expect(library.hearts).toEqual([]);
  await expect.poll(() => library.hearts, undone).toEqual([{ song_id: 'song-0', starred: false }]);
  await expect(undo(page)).toHaveCount(0);
  // The list from before the press is still what the server says.
  const asked = library.asked;
  library.changed();
  await expect.poll(() => library.asked).toBeGreaterThan(asked);
  await expect(rows(page)).toHaveCount(2);
  save('yes');
  await expect(rows(page)).toHaveCount(2);

  library.heart = () => 'refused';
  await heart(page, 1).click();
  const notice = page.locator('#soulbeet-notice');
  await expect(notice).toHaveText('Couldn’t remove “Song 1” from favorites. It is no longer in your library.', undone);
  // The reason stands last, so it must not be what a small screen cuts off.
  await page.setViewportSize({ width: 320, height: 720 });
  expect(await notice.locator('.beet-notice-label').evaluate((text) => text.scrollHeight - text.clientHeight)).toBeLessThanOrEqual(1);
  await page.setViewportSize({ width: 1280, height: 720 });
  await expect(rows(page).first()).toContainText('Song 1');
  await expect(main(page)).toContainText('2 songs');

  // Another place counts at once, however soon it is pressed.
  library.heart = () => 'yes';
  await heart(page, 2).click();
  await heart(page, 1).click();
  await expect(main(page)).toContainText('Your favorite songs');
  await expect(button(page, 'Shuffle')).toHaveAttribute('aria-disabled', 'true');
  await expect.poll(() => library.hearts.length, undone).toBe(4);
});

test('Undo puts a favorite back where it was, and the server never hears of it', async ({ context, page }) => {
  const library = await signIn(context, page);
  await visit(page, '/library?tab=starred');
  await heart(page, 1).click();
  await expect(rows(page)).toHaveCount(2);
  // What waits for Undo does not play.
  await button(page, 'Play All').click();
  const player = page.getByLabel('Audio player');
  await expect(player).toContainText('Song 0');
  await player.getByRole('button', { name: 'Next track' }).first().click();
  await expect(player).toContainText('Song 2');
  await undo(page).click();
  await expect(rows(page).nth(1)).toContainText('Song 1');
  await expect(heart(page, 1)).toBeVisible();
  await page.waitForTimeout(6_000);
  expect(library.hearts).toEqual([]);
  await expect(rows(page)).toHaveCount(3);
});

for (const [language, title, heartOff] of [
  ['English', 'The Long Way Home Through Every Town Between the Two Rivers', /^Remove .* 0 from favorites$/],
  ['Deutsch', 'Sonnenuntergang', / 0 aus Favoriten entfernen$/],
] as const) {
  test(`the notice names the song in two whole lines at 320 px, ${language}`, async ({ context, page }) => {
    await page.setViewportSize({ width: 320, height: 568 });
    await signIn(context, page, { title });
    if (language !== 'English') {
      await visit(page, '/settings');
      await page.getByRole('combobox', { name: 'Display language' }).click();
      await page.getByRole('option', { name: new RegExp(language) }).click();
      await expect(page.locator('html')).toHaveAttribute('lang', 'de');
    }
    await visit(page, '/library?tab=starred');
    await button(page, heartOff).click();
    const words = page.locator('p:has(+ [data-undo])');
    await expect(words).toContainText(title);
    const seen = await words.evaluate((e, first) => {
      const text = document.createTreeWalker(e, NodeFilter.SHOW_TEXT).nextNode() as Text;
      const bottom = e.getBoundingClientRect().bottom + 1;
      const lines = (from: number, to: number) => {
        const range = document.createRange();
        range.setStart(text, from);
        range.setEnd(text, to);
        return Array.from(range.getClientRects()).filter((line) => line.bottom <= bottom).map((line) => Math.round(line.top));
      };
      const at = text.data.indexOf(first);
      return { lines: new Set(lines(0, text.length)).size, title: lines(at, at + first.length).length };
    }, title.split(' ')[0]!);
    expect(seen).toEqual({ lines: 2, title: 1 });
  });
}

test('with the keyboard the focus goes to the next heart, past a song that has none', async ({ context, page }) => {
  await signIn(context, page, { count: 6 });
  await visit(page, '/library?tab=starred');
  // As in Offline Only, where songs that are not saved have no heart.
  for (const n of [0, 1, 3]) await heart(page, n).evaluate((e) => e.removeAttribute('aria-pressed'));
  await heart(page, 2).focus();
  await page.keyboard.press('Enter');
  await expect(rows(page)).toHaveCount(5);
  await expect(heart(page, 4)).toBeFocused();
  await heart(page, 5).focus();
  await page.keyboard.press('Enter');
  await expect(rows(page)).toHaveCount(4);
  await expect(heart(page, 4), 'the last row left').toBeFocused();
});

test('another tab leaves a heart alone as long as Undo can take it back', async ({ context, page }) => {
  const library = await signIn(context, page);
  await visit(page, '/library?tab=starred');
  await expect(rows(page)).toHaveCount(3);
  const [asked, answer] = gate<void>();
  const other = await context.newPage();
  const there = await answerFor(other, { account: () => asked });
  await visit(other, '/library?tab=starred');

  await page.bringToFront();
  await heart(page, 1).click();
  await expect(rows(page)).toHaveCount(2);
  const waiting = await page.evaluate(() => localStorage.getItem('soulbeet.waiting_hearts.v1')!);
  answer();
  await expect(rows(other)).toHaveCount(3);
  await undo(page).click();
  await expect(rows(page)).toHaveCount(3);
  await page.waitForTimeout(8_000);
  expect([...library.hearts, ...there.hearts]).toEqual([]);
  await expect(rows(other)).toHaveCount(3);

  // The tab that has Undo ends without a word. Nobody else would send the heart.
  await page.close();
  await other.evaluate((stored) => {
    const hearts = JSON.parse(stored) as { held_until_ms?: number }[];
    for (const one of hearts) one.held_until_ms = Date.now() + 2_000;
    localStorage.setItem('soulbeet.waiting_hearts.v1', JSON.stringify(hearts));
  }, waiting);
  await visit(other);
  await expect.poll(() => there.hearts, { timeout: 15_000 }).toEqual([{ song_id: 'song-1', starred: false }]);
  await expect(rows(other)).toHaveCount(2);
});

test('two hearts wait for Undo at the same time, each for itself', async ({ context, page }) => {
  const library = await signIn(context, page);
  await visit(page, '/library?tab=starred');
  await heart(page, 0).click();
  await heart(page, 2).click();
  await expect(rows(page)).toHaveCount(1);
  await undo(page).click();
  await expect(rows(page)).toHaveCount(2);
  await expect(rows(page).last()).toContainText('Song 2');
  await expect.poll(() => library.hearts, undone).toEqual([{ song_id: 'song-0', starred: false }]);
  await expect(rows(page)).toHaveCount(2);
});

for (const [name, path, id] of [['Home', '/', 'home-favorites'], ['Search', '/search', 'search-favorites']] as const) {
  test(`a favorite taken off in ${name} waits for Undo and spares the next one`, async ({ context, page }) => {
    const library = await signIn(context, page);
    await visit(page, path);
    const favorites = page.locator(`#${id}`).getByRole('listitem');
    await expect(favorites).toHaveCount(3);
    await heart(page, 0).dblclick();
    await expect(favorites).toHaveCount(2);
    await expect(favorites.first()).toContainText('Song 1');
    await undo(page).click();
    await expect(favorites.first()).toContainText('Song 0');
    await heart(page, 2).click();
    await expect(favorites).toHaveCount(2);
    await expect.poll(() => library.hearts, undone).toEqual([{ song_id: 'song-2', starred: false }]);
  });
}

test('a heart that waits for Undo is sent when the page closes, and signing out sends it too', async ({ context, page }) => {
  const library = await signIn(context, page);
  await visit(page, '/library?tab=starred');
  await heart(page, 1).click();
  await expect(rows(page)).toHaveCount(2);
  await visit(page);
  await expect(rows(page)).toHaveCount(2);
  await expect.poll(() => library.hearts.length).toBeGreaterThan(0);
  expect(library.hearts.every((sent) => sent.song_id === 'song-1' && !sent.starred)).toBe(true);

  await heart(page, 2).click();
  await expect(rows(page)).toHaveCount(1);
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  await expect.poll(() => library.hearts.at(-1)).toEqual({ song_id: 'song-2', starred: false });
});

for (const [who, why] of [['Soulbeet', 'down'], ['Navidrome', 'unreachable'], ['a proxy in front of it', 'missing']] as const) {
  test(`a heart waits while ${who} cannot be reached, and is sent after the page was opened anew`, async ({ context, page }) => {
    const library = await signIn(context, page, { heart: () => why });
    await visit(page, '/library?tab=starred');
    await heart(page, 1).click();
    await expect.poll(() => library.hearts.length, undone).toBe(1);
    // Time for the answer to arrive, which must not bring the song back.
    await page.waitForTimeout(600);
    await expect(rows(page)).toHaveCount(2);
    library.heart = () => 'yes';
    await visit(page);
    await expect(rows(page)).toHaveCount(2);
    await expect.poll(() => library.hearts.length).toBe(2);
    expect(library.hearts[1]).toEqual({ song_id: 'song-1', starred: false });
  });
}

test('a Discovery song whose heart was taken off again does not lose a later heart to the old press', async ({ context, page }) => {
  const library = await signIn(context, page, { count: 0 });
  await page.route('**/api/vibe/capabilities', (route) => route.fulfill({
    json: {
      tier: 'full_audio', analyzed_tracks: 9, full_profile_tracks: 9, total_tracks: 9, indexing_active: false, status_note: null,
      available_styles: [], available_decades: [], presets: [],
    },
  }));
  await page.route('**/api/vibe/preview', (route) => route.fulfill({
    json: {
      matching_count: 1, eligible_total: 9, tier: 'full_audio', summary: '', summary_tags: [], generated_title: '',
      tracks: [{
        song_id: 'song-0', discovery_track_id: 'found-0', artist: 'Hollow Pines', title: 'Song 0', album: 'Night Garden',
        duration_s: 200, owned: false, rating: 0, starred: false, reason: null, culture_bucket: null, suffix: 'flac',
        content_type: 'audio/flac',
      }],
    },
  }));
  await visit(page, '/discover?panel=mood');
  await page.getByRole('button', { name: 'Play Song 0' }).click();
  await expect(page.getByRole('contentinfo', { name: 'Audio player' })).toContainText('Song 0');
  // The heart of a Discovery song stands in Now Playing on a phone.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole('button', { name: 'Expand Now Playing' }).click();

  const choice = (name: string) => page.getByRole('dialog', { name: 'Now Playing' }).getByRole('button', { name, exact: true });
  await choice('Favorite & keep').click();
  await expect.poll(() => library.hearts.length).toBe(1);
  // Right after a decision a press counts for nothing.
  await expect(async () => {
    if (await choice('Favorited').count()) await choice('Favorited').click({ timeout: 1_000 });
    await expect(choice('Favorite')).toBeVisible({ timeout: 500 });
  }).toPass();
  await expect.poll(() => library.hearts).toEqual([{ song_id: 'song-0', starred: true }, { song_id: 'song-0', starred: false }]);
  await expect.poll(() => page.evaluate(() => localStorage.getItem('soulbeet.waiting_hearts.v1'))).toBeNull();

  // The song got its heart for good elsewhere.
  library.count = 3;
  await page.setViewportSize({ width: 1280, height: 720 });
  await visit(page, '/library?tab=starred');
  await expect(rows(page)).toHaveCount(3);
  await expect(rows(page).first()).toContainText('Song 0');
  await page.waitForTimeout(600);
  expect(library.hearts).toHaveLength(2);
});

test('favorites of one listener never show up for the next one', async ({ context, page }) => {
  const library = await signIn(context, page);
  const [late, answer] = gate<Answer>();
  library.favorites = () => late;
  await visit(page, '/library?tab=starred');
  await expect.poll(() => library.asked).toBeGreaterThan(0);
  const next = uniqueUser('next');
  await registerUser(context.request, next);
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  // Nobody opened the page anew, so the old request is still under way.
  library.linked = false;
  await loginViaUi(page, next);
  await page.getByRole('link', { name: 'Library', exact: true }).or(page.getByRole('button', { name: 'Library', exact: true })).first().click();
  await main(page).getByRole('tab', { name: /^Favorites/ }).click();
  await expect(main(page)).toContainText('Link Navidrome to see your favorite songs.');
  answer('yes');
  await page.waitForLoadState('networkidle');
  await expect(rows(page)).toHaveCount(0);
  await expect(main(page)).toContainText('Connect your music library');
});
