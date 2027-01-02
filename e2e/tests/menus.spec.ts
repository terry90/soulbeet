// The dots and the menu behind them: where it opens, how it is used without a mouse, and the row
// of buttons it belongs to. The library is answered here, so nothing in it moves by itself.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { type BrowserContext, expect, type Locator, type Page, test, type WebSocketRoute } from '@playwright/test';
import { freshSession } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';
import { shot } from '../helpers/shots.js';

const ok = (data: Record<string, unknown>) => ({
  json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...data } },
});
const songs = Array.from({ length: 24 }, (_, i) => ({
  id: `s${i}`, title: `Song ${i + 1}`, artist: 'Hollow Pines', album: 'Night Garden', albumId: 'night',
  track: i + 1, duration: 200 + i, suffix: 'flac',
}));

/**
 * Signs in to a linked library with one album, one playlist and one mix, whose songs come with `ready`.
 * Playlist and mix describe themselves with `about`, the playlist is called `name`.
 */
async function openLibrary(
  context: BrowserContext, page: Page, ready?: Promise<void>, about?: string, name = 'Slow Evenings',
): Promise<void> {
  const mix = {
    slug: 'drive', kind: 'moment', i18n_key: 'drive', owned_pct: 75, offline_priority: true, custom_description: about,
    exclude_from_core_taste: false, track_count: songs.length, target_tracks: songs.length,
  };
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
    const method = new URL(route.request().url()).pathname.split('/').pop()!.replace('.view', '');
    if (method === 'getAlbum' || method === 'getPlaylist') await ready;
    const album = { id: 'night', name: 'Night Garden', artist: 'Hollow Pines', artistId: 'h', year: 2016, songCount: songs.length };
    const playlist = { id: 'p', name, songCount: songs.length, owner: 'listener', comment: about };
    const answers: Record<string, Record<string, unknown>> = {
      getAlbum: { album: { ...album, song: songs } },
      getAlbumList2: { albumList2: { album: [album] } },
      getPlaylists: { playlists: { playlist: [playlist] } },
      getPlaylist: { playlist: { ...playlist, entry: songs } },
      getStarred2: { starred2: {} },
      getArtists: { artists: {} },
    };
    return route.fulfill(ok(answers[method] ?? {}));
  });
  await page.route(/\/api\/discovery\/contextual-mixes(\?|$)/, (route) => route.fulfill({ json: [mix] }));
  await page.route('**/api/discovery/contextual-mixes/playlist**', async (route) => {
    await ready;
    return route.fulfill({ json: {
      summary: mix,
      tracks: songs.map(({ id, title, artist }) => ({ song_id: id, title, artist, owned: true })),
    } });
  });
  await freshSession(context, page, 'menus');
}

async function openAlbum(context: BrowserContext, page: Page): Promise<Locator> {
  await openLibrary(context, page);
  await page.goto('/album/night');
  const dots = page.getByRole('main').getByRole('button', { name: 'Album actions', exact: true });
  await expect(dots).toBeEnabled();
  return dots;
}

/** The box that is seen around the entries. */
const surface = (page: Page) => page.locator('[data-menu-surface]');

/** Where the menu is, and what it has to stay clear of. */
async function placed(page: Page, dots: Locator) {
  const [box, button] = [await surface(page).boundingBox(), await dots.boundingBox()];
  const bars = await page.locator('[data-bottom-bar]:visible').evaluateAll((all) =>
    all.map((bar) => bar.getBoundingClientRect().top));
  const { width, height } = page.viewportSize()!;
  const margin = width < 640 ? 14 : width < 768 ? 21 : width < 1024 ? 24 : 32;
  return { box: box!, button: button!, margin, width, floor: Math.min(height - margin, ...bars) };
}

for (const [width, height] of [[320, 640], [375, 740], [390, 844], [430, 932], [480, 854], [640, 900], [1280, 800]] as const) {
  test(`a menu hangs on its dots inside the page margin at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    const dots = await openAlbum(context, page);
    await dots.click();
    const { box, button, margin, floor } = await placed(page, dots);
    const rows = await page.getByRole('menuitem').evaluateAll((all) =>
      all.map((row) => row.getBoundingClientRect().height));

    expect(rows.every((row) => row === 44), `${rows}`).toBe(true);
    // Under the dots, and above them only where the player leaves too little room.
    const below = button.y + button.height + 4;
    const fits = below + box.height <= floor;
    expect(box.y).toBeCloseTo(fits ? below : button.y - 4 - box.height, 0);
    expect(box.x + box.width).toBeCloseTo(Math.min(Math.max(button.x + button.width, margin + box.width), width - margin), 0);
    expect(box.x).toBeGreaterThanOrEqual(margin - 0.5);
    expect(box.x + box.width).toBeLessThanOrEqual(width - margin + 0.5);
    expect(box.width).toBeGreaterThanOrEqual(208);
    expect(box.width).toBeLessThanOrEqual(288);
    expect(box.y + box.height).toBeLessThanOrEqual(floor);
    // The last entry can be pressed: nothing lies over it.
    await page.getByRole('menuitem', { name: 'Delete Album' }).click({ trial: true });
  });
}

test('the menu of the lowest song opens upwards and stays above the player', async ({ context, page }) => {
  for (const [width, height] of [[390, 844], [1280, 800]] as const) {
    await page.setViewportSize({ width, height });
    if (width === 390) await openAlbum(context, page);
    const floor = Math.min(...await page.locator('[data-bottom-bar]:visible').evaluateAll((all) =>
      all.map((bar) => bar.getBoundingClientRect().top)));
    // The song that ends closest to the bar while its dots can still be pressed.
    const all = page.getByRole('main').getByRole('button', { name: /^More actions for/ });
    const tops = await all.evaluateAll((dots) => dots.map((d) => d.getBoundingClientRect().bottom));
    const lowest = tops.findLastIndex((bottom) => bottom < floor);
    const dots = all.nth(lowest);
    await dots.click();
    const { box, button } = await placed(page, dots);
    expect(box.y + box.height, `${width}`).toBeCloseTo(button.y - 4, 0);
    expect(box.y).toBeGreaterThanOrEqual(14);
    await page.keyboard.press('Escape');
    await expect(dots).toBeFocused();
  }
});

test('the menu is used by keyboard alone', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const dots = await openAlbum(context, page);
  const entry = (name: string) => page.getByRole('menuitem', { name });

  for (const key of ['Enter', 'Space', 'ArrowDown']) {
    await dots.focus();
    await page.keyboard.press(key);
    await expect(entry('Add to Queue'), key).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(dots, key).toBeFocused();
  }

  await page.keyboard.press('ArrowDown');
  for (const [key, name] of [
    ['ArrowDown', 'Add to Playlist'], ['ArrowUp', 'Add to Queue'], ['ArrowUp', 'Delete Album'],
    ['ArrowDown', 'Add to Queue'], ['End', 'Delete Album'], ['Home', 'Add to Queue'], ['s', 'Share Album'],
    ['e', 'Editions'], ['a', 'Add to Queue'], ['a', 'Add to Playlist'], ['Tab', 'Share Album'],
    ['Shift+Tab', 'Add to Playlist'],
  ] as const) {
    await page.keyboard.press(key);
    await expect(entry(name), key).toBeFocused();
    // Letters typed in a row are one word.
    await page.waitForTimeout(550);
  }
  // Nothing behind the menu heard any of that.
  await expect(page.getByRole('menu')).toHaveCount(1);
  await page.mouse.click(5, 300);
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(dots).toBeFocused();
});

test('a menu without room above or below becomes a sheet and goes back', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const dots = await openAlbum(context, page);
  await dots.click();
  await page.keyboard.press('End');
  const last = page.getByRole('menuitem', { name: 'Delete Album' });
  await expect(last).toBeFocused();

  for (const [width, height, sheet] of [[390, 300, true], [844, 300, true], [390, 844, false]] as const) {
    await page.setViewportSize({ width, height });
    const dialog = page.getByRole('dialog', { name: 'Hollow Pines Night Garden' });
    await expect(dialog).toHaveCount(sheet ? 1 : 0);
    await expect(last).toBeFocused();
    await expect(last).toBeInViewport({ ratio: 1 });
    const box = (await surface(page).boundingBox())!;
    if (sheet) {
      expect(box.width).toBe(width < 768 ? width : 360);
      expect(box.y).toBeGreaterThanOrEqual(14);
      if (width < 768) expect(box.y + box.height).toBe(height);
      await expect(dialog.getByRole('button', { name: 'Close' }).locator('svg')).toBeInViewport({ ratio: 1 });
      await page.keyboard.press('Home');
      await page.keyboard.press('End');
      await expect(last).toBeFocused();
      const row = (await last.boundingBox())!;
      expect(row.height).toBe(48);
      // The list cuts off whatever lies outside its entries, so the ring lies inside them.
      expect(await last.evaluate((entry) => getComputedStyle(entry).boxShadow)).toMatch(/ 0px 0px 0px 2px inset/);
      // The line under the title is inset like the one above the last entry.
      const lines = await page.locator('[data-menu-surface] [role="separator"], [data-menu-surface] [id$="-title"]')
        .evaluateAll((all) => all.map((line) => [line.getBoundingClientRect().left, line.getBoundingClientRect().right]));
      expect.soft(lines).toEqual([lines[0], lines[0]]);
      expect.soft(lines[0]![0]! - box.x).toBeCloseTo(width < 768 ? 16 : 17, 0);
      expect(box.y + box.height - row.y - row.height).toBeCloseTo(width < 768 ? 16 : 17, 0);
    }
  }
  await page.setViewportSize({ width: 390, height: 360 });
  await page.getByRole('dialog').getByRole('button', { name: 'Close' }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(dots).toBeFocused();
});

test('a sheet that does not show every entry says so, and stays where it was scrolled to', async ({ context, page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  await openLibrary(context, page);
  await page.goto('/playlist/p');
  await page.getByRole('main').getByRole('button', { name: 'More actions for Song 1', exact: true }).click();
  const [menu, last] = [page.getByRole('menu'), page.getByRole('menuitem').last()];
  const places = async () => {
    const [box, row, word] = [await menu.boundingBox(), await last.boundingBox(), await last.locator('span span').boundingBox()];
    return { end: box!.y + box!.height, row: row!.y + row!.height, word: word! };
  };
  await expect(page.getByRole('dialog')).toHaveCount(1);
  const before = await places();
  expect.soft(before.end, 'the entries run to the lower edge').toBe(640);
  expect(before.row, 'there is more').toBeGreaterThan(640);
  expect.soft(before.word.y + before.word.height / 2, 'its word is seen').toBeLessThan(640 - 4);

  await menu.evaluate((all) => { all.scrollTop = all.scrollHeight; });
  const after = await places();
  expect.soft(after.end - after.row).toBeCloseTo(16, 0);

  await page.setViewportSize({ width: 568, height: 320 });
  // At its old size the list can only scroll by 31.
  await expect.poll(() => menu.evaluate((all) => { all.scrollTop = 150; return all.scrollTop; })).toBe(150);
  await page.setViewportSize({ width: 568, height: 340 });
  await page.waitForTimeout(200);
  expect(await menu.evaluate((all) => all.scrollTop)).toBe(150);
});

test('rating a song from its menu gives focus back, and the stars end where the line does', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openAlbum(context, page);
  const dots = page.getByRole('main').getByRole('button', { name: 'More actions for Song 1', exact: true });
  const star = page.getByRole('group').getByRole('radio', { name: /4/ });

  await dots.click();
  const [ink, line] = [await star.locator('xpath=../*[last()]').locator('svg').boundingBox(), await page.getByRole('separator').first().boundingBox()];
  // The star fills 20 of the 24 units of its drawing.
  expect.soft(ink!.x + ink!.width * (22 / 24)).toBeCloseTo(line!.x + line!.width, 0);
  await star.click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(dots).toBeFocused();

  await page.keyboard.press('Enter');
  await page.keyboard.press('Shift+Tab');
  await expect(page.getByRole('radio').and(page.locator(':focus'))).toHaveCount(1);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(dots).toBeFocused();
});

test('a press beside the entries leaves the keys to the menu', async ({ context, page }) => {
  for (const [width, height] of [[1280, 800], [390, 360]] as const) {
    await page.setViewportSize({ width, height });
    if (width === 1280) await openAlbum(context, page);
    const dots = page.getByRole('main').getByRole('button', { name: 'More actions for Song 1', exact: true });
    await dots.click();
    const sheet = height === 360;
    const beside = [page.getByText('Rate', { exact: true }), ...(sheet ? [page.getByRole('dialog').getByText('Song 1', { exact: true })] : [])];
    for (const word of beside) {
      await word.click();
      await expect(page.getByRole('menu')).toHaveCount(1);
      await page.keyboard.press('q');
      await page.keyboard.press('ArrowDown');
      await expect(page.getByRole('menuitem').first()).toBeFocused();
    }
    // A single key on a star does not reach the page either.
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('q');
    await beside[0]!.click();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(dots).toBeFocused();
    await expect(page.getByRole('complementary').getByText('Up Next')).toHaveCount(0);
  }
});

test('the dots of a shared song open the same menu', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openLibrary(context, page);
  await page.route('**/api/shares/batch/**', (route) => route.fulfill({ json: {
    batch_id: 'b', sender_username: 'friend', is_recipient: true, created_at: '2026-12-12T12:00:00Z', is_album: false,
    tracks: songs.slice(0, 3).map(({ id, title, artist, album }) => ({
      share_id: `share-${id}`, title, artist, album, song_id: id, status: 'ready',
    })),
  } }));
  await page.goto('/shared/b');
  const rows = page.getByRole('dialog').getByText('Song 2', { exact: true });
  const before = await rows.boundingBox();
  const dots = page.getByRole('button', { name: 'More actions for Song 1', exact: true });
  await dots.click();
  await expect(page.getByRole('menuitem')).toHaveText(['Play Next', 'Add to Queue']);
  expect(await rows.boundingBox()).toEqual(before);
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(dots).toBeFocused();
  await expect(rows).toBeVisible();
});

test('a copy of a mix does not get the mark of the mix', async ({ context, page }) => {
  await openLibrary(context, page, undefined, 'soulbeet:contextual:rainy_day');
  const sent: unknown[] = [];
  await page.route('**/api/playlists/create', (route) => {
    sent.push(route.request().postDataJSON());
    return route.fulfill({ json: { id: 'copy', name: 'Slow Evenings (Copy)', comment: '', public: false, song_count: 24, duration: 0 } });
  });
  await page.goto('/playlist/p');
  await page.getByRole('main').getByRole('button', { name: 'Playlist actions', exact: true }).click();
  await expect(page.getByText('soulbeet:contextual')).toHaveCount(0);
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect.poll(() => sent.length).toBe(1);
  expect(sent[0]).toMatchObject({ name: 'Slow Evenings (Copy)', comment: null });
});

test('Duplicate says that a playlist is being changed while a copy is made', async ({ context, page }) => {
  await openLibrary(context, page);
  await page.route('**/api/playlists/create', () => undefined);
  await page.goto('/playlist/p');
  const dots = page.getByRole('main').getByRole('button', { name: 'Playlist actions', exact: true });
  await dots.click();
  const copy = page.getByRole('menuitem', { name: 'Duplicate' });
  await expect(copy).toHaveText('Duplicate');
  await copy.click();
  await dots.click();
  await expect(copy).toBeDisabled();
  await expect(copy).toContainText('A playlist is being changed.');
});

test('an open menu keeps its size when the copy ends', async ({ context, page }) => {
  await openLibrary(context, page);
  let end = () => {};
  await page.route('**/api/playlists/create', async (route) => {
    await new Promise<void>((resolve) => { end = resolve; });
    return route.fulfill({ status: 500, json: { message: 'offline' } });
  });
  await page.goto('/playlist/p');
  const dots = page.getByRole('main').getByRole('button', { name: 'Playlist actions', exact: true });
  const copy = page.getByRole('menuitem', { name: 'Duplicate' });
  await dots.click();
  await copy.click();
  await dots.click();
  const reason = page.getByText('A playlist is being changed.');
  await expect(reason).toBeVisible();
  const places = async () => [
    await page.locator('[data-menu-surface]').boundingBox(),
    await page.getByRole('menuitem', { name: 'Delete Playlist' }).boundingBox(),
  ];
  const before = await places();
  end();
  await expect(copy).toBeEnabled();
  await expect(reason).toBeHidden();
  expect(await places()).toEqual(before);
  await page.keyboard.press('Escape');
  await dots.click();
  await expect(copy).toBeVisible();
  await expect(reason).toHaveCount(0);
});

test('a playlist called like a mix keeps its own cover and menu, and only a mix has the cover of one', async ({ context, page }) => {
  const main = page.getByRole('main');
  const header = main.locator('section').filter({ has: page.getByRole('heading', { level: 1 }) });
  const sleeve = header.locator('[data-mix-sleeve-host]');
  await openLibrary(context, page, undefined, 'The drive to work, after Soulbeet Discovery', 'Drive Mix');
  await page.goto('/playlist/p');
  await expect(header.getByRole('heading', { name: 'Drive Mix' })).toBeVisible();
  await header.getByRole('button', { name: 'Playlist actions', exact: true }).click();
  await expect(page.getByRole('menuitem')).toHaveText(['Rename / Edit', 'Duplicate', 'Delete Playlist']);
  await expect(sleeve).toHaveCount(0);

  await page.route('**/rest/getPlaylist*', (route) => {
    const mix = { id: 'p', name: 'Deep Focus', songCount: 24, owner: 'listener', comment: 'soulbeet:contextual:focus' };
    return route.fulfill(ok(route.request().url().includes('getPlaylists')
      ? { playlists: { playlist: [mix] } }
      : { playlist: { ...mix, entry: songs } }));
  });
  await page.goto('/playlist/p');
  await expect(header.getByRole('heading', { name: 'Deep Focus' })).toBeVisible();
  const artwork = sleeve.locator('img');
  await expect(artwork).toBeVisible();
  await artwork.evaluate((image: HTMLImageElement) => image.decode());
});

test('a playlist of another listener can be copied, not changed', async ({ context, page }) => {
  await openLibrary(context, page);
  const mine = { id: 'p', name: 'Slow Evenings', songCount: 24, owner: 'listener' };
  const theirs = { id: 't', name: 'Friday Party', songCount: 24, owner: 'housemate' };
  const theirMix = { ...theirs, id: 'm', name: 'Their Drive', comment: 'soulbeet:contextual:drive' };
  await page.route('**/rest/getPlaylist*', (route) => {
    const url = new URL(route.request().url());
    const one = [mine, theirs, theirMix].find((playlist) => playlist.id === url.searchParams.get('id'));
    return route.fulfill(ok(one ? { playlist: { ...one, entry: songs } } : { playlists: { playlist: [mine, theirs, theirMix] } }));
  });
  const main = page.getByRole('main');
  await page.goto('/library?tab=playlists');
  await expect(main.getByText('Friday Party', { exact: true })).toBeVisible();
  await expect(main.getByText('Their Drive', { exact: true })).toBeVisible();
  for (const [id, entries] of [
    ['p', ['Rename / Edit', 'Duplicate', 'Delete Playlist']], ['t', ['Duplicate']], ['m', ['Duplicate']],
  ] as const) {
    await page.goto(`/playlist/${id}`);
    await main.getByRole('button', { name: 'Playlist actions', exact: true }).click();
    await expect(page.getByRole('menuitem')).toHaveText([...entries]);
    await page.keyboard.press('Escape');
  }
  await main.getByRole('button', { name: 'More actions for Song 1', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Add to Playlist' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByText('Slow Evenings', { exact: true })).toBeVisible();
  await expect(dialog.getByText('Friday Party', { exact: true })).toHaveCount(0);
  await expect(dialog.getByText('Their Drive', { exact: true })).toHaveCount(0);
});

test('the whole album goes to the queue once, and a closed playlist dialog gives focus back', async ({ context, page }) => {
  const dots = await openAlbum(context, page);
  const asked: string[] = [];
  page.on('request', (request) => {
    if (request.url().includes('/api/metadata/editions')) asked.push(request.url());
  });
  await dots.click();
  await page.getByRole('menuitem', { name: 'Add to Queue' }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(page.getByRole('status').filter({ hasText: /queue/i })).toHaveCount(1);
  await page.getByRole('button', { name: 'Toggle Queue' }).click();
  await expect(page.getByRole('complementary').getByText('Song 24', { exact: true })).toHaveCount(1);

  await dots.click();
  await page.getByRole('menuitem', { name: 'Add to Playlist' }).click();
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(dots).toBeFocused();
  expect(asked).toEqual([]);
});

test('editions are asked for once, when somebody wants to see them', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const dots = await openAlbum(context, page);
  let asked = 0;
  await page.route('**/api/metadata/editions', (route) => {
    asked += 1;
    return route.fulfill({ json: [
      { id: 'e1', title: 'Night Garden', year: '2016', country: 'FR', disambiguation: null, track_count: 24, format: 'CD', release_group_id: 'g' },
    ] });
  });
  await dots.click();
  expect(asked).toBe(0);
  for (const again of [false, true]) {
    if (again) await dots.click();
    await page.getByRole('menuitem', { name: /^Editions/ }).click();
    const picker = page.getByRole('dialog');
    await expect(picker.getByText('FR', { exact: false }).first()).toBeVisible();
    expect(asked).toBe(1);
    await picker.getByRole('button', { name: 'Close' }).click();
    await expect(picker).toHaveCount(0);
  }
});

test('a menu closes when its button goes away, and focus moves to what took its place', async ({ context, page }) => {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    sockets.push(socket);
  });
  await freshSession(context, page, 'menus-gone');
  sockets.length = 0;
  await page.goto('/activity?tab=transfers');
  await expect.poll(() => sockets.length).toBeGreaterThan(0);
  const failed = (item: string) => ({
    id: item, source: 'peer', item, size: 100, transferred: 50, state: { Failed: 'Peer offline' }, percent: 50, speed: 0,
    error: 'Peer offline', backend: 'slskd', batch_id: null, batch_label: null, index: null,
  });
  const send = (event: unknown) => {
    for (const socket of sockets) socket.send(Buffer.from(JSON.stringify(event)));
  };
  send({ Progress: [failed('First.flac'), failed('Second.flac')] });
  const dots = page.getByRole('main').getByRole('button', { name: /^Actions for/ });
  await expect(dots).toHaveCount(2);

  await dots.first().click();
  await expect(page.getByRole('menuitem').first()).toBeFocused();
  send({ Replaced: { previous_item: 'First.flac', entry: failed('Second.flac') } });
  await expect(dots).toHaveCount(1);
  await expect(page.getByRole('menu')).toHaveCount(0);
  // The list of transfers has a rule of its own: it takes the focus of a row that leaves.
  await expect(page.getByRole('main').locator('[data-focus-list]')).toBeFocused();

  // The button stays, but nobody can see it any more.
  await dots.click();
  await expect(page.getByRole('menu')).toHaveCount(1);
  const button = (await dots.elementHandle())!;
  await button.evaluate((el) => { el.style.display = 'none'; });
  await page.setViewportSize({ width: 700, height: 700 });
  await expect(page.getByRole('menu')).toHaveCount(0);

  // The row stays without its button, so another button of the row gets the focus.
  await button.evaluate((el) => { el.style.display = ''; });
  await dots.click();
  await expect(page.getByRole('menuitem').first()).toBeFocused();
  await button.evaluate((el) => el.parentElement!.remove());
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => !!document.activeElement?.closest('[data-focus-row]'))).toBe(true);
});

for (const [width, locale, size] of [[320, 'de', 100], [320, 'ru', 100], [390, 'de', 150], [1280, 'ru', 100]] as const) {
  test.describe(`${width} px in ${locale} with text at ${size} percent`, () => {
    test.use({ locale, viewport: { width, height: 844 } });

    test('every word of a menu is whole', async ({ context, page }) => {
      await openLibrary(context, page);
      await page.goto('/album/night');
      await page.addStyleTag({ content: `html { font-size: ${size}% }` });
      await expect(page.locator('html')).toHaveAttribute('lang', locale);
      const dots = page.getByRole('main').locator('button[aria-haspopup="menu"]');
      for (const menu of ['of the album', 'of a song']) {
        await dots.nth(menu === 'of a song' ? 1 : 0).click();
        const box = (await page.locator('[data-menu-surface]').boundingBox())!;
        expect(box.x, menu).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width, menu).toBeLessThanOrEqual(width);
        const cut = await page.getByRole('menuitem').evaluateAll((all) => all.flatMap((entry) => [entry, ...Array.from(entry.querySelectorAll('span'))])
          .filter((part) => part.scrollWidth > part.clientWidth + 1 && getComputedStyle(part).display !== 'inline')
          .map((part) => part.textContent));
        expect(cut, menu).toEqual([]);
        await page.keyboard.press('Escape');
        await expect(page.getByRole('menu')).toHaveCount(0);
      }
    });
  });
}

/** Whether the row under the title has room for the word of Shuffle. */
const hasRoomForShuffle = (page: Page) =>
  page.getByRole('main').locator('section').first().evaluate((card) => {
    const width = (part: Element | Range) => part.getBoundingClientRect().width;
    const shuffle = Array.from(card.querySelectorAll('button')).filter((button) => button.getBoundingClientRect().height >= 40)[1]!;
    const word = document.createRange();
    word.selectNodeContents(shuffle.querySelector('span')!);
    const [line, side, icon, gap] = [1, 15, 16, 8];
    const row = shuffle.parentElement!;
    const others = Array.from(row.children).filter((part) => part !== shuffle && width(part) > 0);
    const whole = 2 * (line + side) + icon + gap + width(word);
    return others.reduce((sum, part) => sum + width(part) + gap, whole) <= width(row) + 0.5;
  });

/** The buttons under the title, from left to right. */
const buttonRow = (page: Page) =>
  page.getByRole('main').locator('section').first().locator('button:visible').evaluateAll((all) =>
    all
      .map((button) => ({ name: button.textContent!.trim(), ...button.getBoundingClientRect().toJSON() }))
      .filter((button) => button.height >= 40) as (DOMRect & { name: string })[]);

for (const [width, locale, height, words] of [
  // The page brings its own letters. The Russian ones are those of the computer, so there it depends on them.
  [320, 'en', 44, 2], [320, 'de', 44, 1], [320, 'ru', 44, null], [360, 'de', 44, 2], [390, 'ru', 44, null], [1280, 'de', 40, 2],
] as const) {
  test.describe(`${width} px in ${locale}`, () => {
    test.use({ locale, viewport: { width, height: 844 } });

    test('the buttons of an album stay on one line', async ({ context, page }) => {
      await openLibrary(context, page);
      await page.goto('/album/night');
      await expect(page.getByText('Song 24', { exact: true })).toHaveCount(1);
      await expect(page.locator('html')).toHaveAttribute('lang', locale);
      const row = await buttonRow(page);
      const card = (await page.getByRole('main').locator('section').first().boundingBox())!;

      expect(row.length).toBe(width < 768 ? 3 : 4);
      expect(new Set(row.map((button) => button.top)).size, 'one line').toBe(1);
      expect(row.map((button) => button.height)).toEqual(row.map(() => height));
      row.slice(1).forEach((button, i) => expect(button.left - row[i]!.right).toBeCloseTo(8, 0));
      expect(row.at(-1)!.right).toBeLessThanOrEqual(card.x + card.width - 14);
      expect(row.at(-1)!.width).toBe(height);
      // Play keeps its word. Shuffle gives its word up first.
      expect(row[0]!.width).toBeGreaterThan(height + 20);
      const fits = await hasRoomForShuffle(page);
      if (words !== null) expect(fits ? 2 : 1).toBe(words);
      expect(row[1]!.width > height).toBe(fits);
    });
  });
}

for (const width of [390, 1280]) {
  for (const place of ['/album/night', '/playlist/p', '/mix/drive', 'Slow Evenings', 'Drive Mix']) {
    test(`the buttons of ${place} are there before its songs at ${width} px and stay where they are`, async ({ context, page }) => {
      await page.setViewportSize({ width, height: 844 });
      let answer = () => {};
      const ready = new Promise<void>((resolve) => { answer = resolve; });
      if (place.startsWith('/')) {
        await openLibrary(context, page, ready, place === '/playlist/p' ? 'Quiet songs for the way home' : undefined);
        await page.goto(place);
      } else {
        await openLibrary(context, page, ready, 'Quiet songs for the way home, picked from what you play after work. '.repeat(3));
        const main = page.getByRole('main');
        if (place === 'Drive Mix') {
          await page.goto('/discover');
          await main.getByRole('button', { name: /^Open .*Drive Mix/ }).first().click();
        } else {
          await page.goto('/library?tab=playlists');
          await main.getByText(place, { exact: true }).first().click();
        }
      }
      const play = page.getByRole('main').getByRole('button', { name: 'Play', exact: true });
      await expect(play).toBeDisabled();
      const before = await buttonRow(page);
      answer();
      await expect(play).toBeEnabled();
      const places = (row: { top: number; left: number; width: number }[]) =>
        row.map(({ top, left, width: wide }) => ({ top: Math.round(top), left, wide }));
      expect(places(await buttonRow(page))).toEqual(places(before));
    });
  }
}

test('leaving the page during the check closes the dialog', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openLibrary(context, page);
  const checks: (() => void)[] = [];
  await page.route(/\/api\/curation\/(album-)?guard-preview\//, async (route) => {
    await new Promise<void>((resolve) => { checks.push(resolve); });
    return route.fulfill({ status: 500, json: { message: 'late' } });
  });
  for (const [button, entry] of [['Album actions', 'Delete Album'], ['More actions for Song 1', 'Delete from Library']]) {
    await page.goto('/library?tab=albums');
    await page.getByRole('main').getByText('Night Garden', { exact: true }).first().click();
    await page.getByRole('main').getByRole('button', { name: button!, exact: true }).click();
    await page.getByRole('menuitem', { name: entry! }).click();
    await expect(page.getByRole('dialog').getByRole('heading')).toHaveText(/^Checking/);
    await expect.poll(() => checks.length).toBe(1);
    await page.goBack();
    await expect(page).toHaveURL(/library/);
    await expect(page.getByRole('dialog')).toHaveCount(0);
    checks.shift()!();
    await page.waitForTimeout(300);
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page.getByText('Nothing was deleted', { exact: false })).toHaveCount(0);
  }
});

test('deleting an album checks first, and a check nobody waits for any more changes nothing', async ({ context, page }) => {
  const dots = await openAlbum(context, page);
  const answers: (() => void)[] = [];
  let status = 200;
  const found = {
    album_id: 'night', album_name: 'Night Garden', artist: 'Hollow Pines', total_tracks: 24, deletable_tracks: 0,
    pending_discovery_tracks: 0, protected_tracks: 24, hard_blocked_tracks: 0,
    other_listeners: [{ kind: 'other_listener_mark', summary: 'Someone else starred 24 tracks' }],
  };
  await page.route('**/api/curation/album-guard-preview/night', async (route) => {
    const answer = status;
    await new Promise<void>((resolve) => { answers.push(resolve); });
    return route.fulfill(answer === 200 ? { json: found } : { status: answer, json: { message: 'offline' } });
  });
  const deletions: string[] = [];
  page.on('request', (request) => {
    if (request.url().includes('/api/curation/drop-album')) deletions.push(request.url());
  });
  const ask = async () => {
    await dots.click();
    await page.getByRole('menuitem', { name: 'Delete Album' }).click();
    await expect(page.getByRole('dialog').getByRole('heading')).toHaveText('Checking album files...');
  };

  await ask();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(dots).toBeFocused();
  answers.shift()!();
  await page.waitForTimeout(300);
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await ask();
  await expect.poll(() => answers.length).toBe(1);
  answers.shift()!();
  await expect(page.getByRole('dialog').getByRole('heading')).toHaveText('Album protected by other listeners');
  await expect(page.getByRole('dialog').getByRole('button', { name: /^Delete/ })).toHaveCount(0);
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await expect(dots).toBeFocused();

  status = 500;
  await ask();
  await expect.poll(() => answers.length).toBe(1);
  answers.shift()!();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByText('Couldn’t check the files. Nothing was deleted.')).toBeVisible();
  expect(deletions).toEqual([]);
});

/** What the check of an album or a song can find, and the button that comes with it. */
const nobody = { is_pending_discovery: false, other_listeners: [], own_playlists: [], block_reason: null };
const someone = { kind: 'other_listener_mark', summary: 'Someone else starred it' };
const noSong = {
  album_id: 'night', album_name: 'Night Garden', artist: 'Hollow Pines', total_tracks: 24, deletable_tracks: 0,
  pending_discovery_tracks: 0, protected_tracks: 0, hard_blocked_tracks: 0, deletable_bytes: 0,
};
const removals = [
  {
    what: 'an album', entry: 'Delete Album', check: '**/api/curation/album-guard-preview/night', drop: '/api/curation/drop-album',
    answers: [
      ['Delete Album', { ...noSong, deletable_tracks: 24, deletable_bytes: 118_000_000 }],
      ['Delete 12 Tracks', {
        ...noSong, deletable_tracks: 12, protected_tracks: 9, hard_blocked_tracks: 3, deletable_bytes: 59_000_000,
        own_playlists: ['Slow Evenings', 'Rain'], other_listeners: Array(12).fill(someone), block_reasons: ['The file is in use'],
      }],
      ['Hide from my mixes', { ...noSong, protected_tracks: 24, other_listeners: [someone] }],
      [null, { ...noSong, hard_blocked_tracks: 24, block_reasons: ['The file is not inside one of your library folders'] }],
    ],
  },
  {
    what: 'a song', entry: 'Delete from Library', check: '**/api/curation/guard-preview/s0', drop: '/api/curation/drop',
    answers: [
      ['Delete Permanently', { ...nobody, song_id: 's0', can_delete: true, sole_owner: true }],
      ['Drop Track', { ...nobody, song_id: 's0', is_pending_discovery: true, can_delete: true, sole_owner: true }],
      ['Hide from my mixes', { ...nobody, song_id: 's0', can_delete: false, sole_owner: false, other_listeners: Array(12).fill(someone) }],
      [null, { ...nobody, song_id: 's0', can_delete: false, sole_owner: false, block_reason: 'The file is not inside one of your library folders' }],
    ],
  },
] as const;

for (const { what, entry, check, drop, answers } of removals) {
  for (const width of [320, 390, 1280]) {
    test(`Cancel of ${what} to delete keeps its place whatever the check finds at ${width} px`, async ({ context, page }) => {
      await page.setViewportSize({ width, height: 844 });
      const albumDots = await openAlbum(context, page);
      const dots = what === 'an album' ? albumDots
        : page.getByRole('main').getByRole('button', { name: 'More actions for Song 1', exact: true });
      let [release, found, checks]: [() => void, unknown, number] = [() => {}, null, 0];
      await page.route(check, async (route) => {
        await new Promise<void>((resolve) => { release = resolve; checks += 1; });
        return route.fulfill({ json: found });
      });
      const sent: string[] = [];
      page.on('request', (request) => {
        if (/\/api\/curation\/(drop|star|rate)/.test(request.url())) sent.push(request.url());
      });

      const dialog = page.getByRole('dialog');
      const title = dialog.getByRole('heading');
      const body = dialog.locator('[id$="-body"]');
      const actions = body.locator('+ div').getByRole('button');
      const ask = async () => {
        await dots.click();
        await page.getByRole('menuitem', { name: entry }).click();
        await expect(title).toHaveText(/^Checking/);
        // The fade at the end of a list follows the scrolling and never ends.
        await dialog.evaluate((all) => Promise.all(all.getAnimations({ subtree: true })
          .filter((move) => move.timeline === document.timeline && move.effect?.getTiming().iterations === 1)
          .map((move) => move.finished)));
      };
      const places = async () => ({ panel: await body.locator('..').boundingBox(), cancel: await actions.first().boundingBox() });
      const middle = (box: { x: number; y: number; width: number; height: number }) =>
        [box.x + box.width / 2, box.y + box.height / 2] as const;

      let red = [0, 0] as readonly [number, number];
      for (const [button, answer] of answers) {
        found = answer;
        await ask();
        await expect(actions).toHaveCount(1);
        await actions.first().focus();
        const before = await places();
        const spoken = await dialog.getByRole('status').elementHandle();
        const checking = await spoken!.textContent();
        release();
        await expect(title).not.toHaveText(/^Checking/);
        // A screen reader follows the region it knows, a new one stays unheard.
        expect(await spoken!.evaluate((region) => region.isConnected)).toBe(true);
        expect(await spoken!.textContent()).not.toBe(checking);
        expect(await places(), `${button}`).toEqual(before);
        await expect(actions.first()).toBeFocused();
        await expect(actions).toHaveText(button ? ['Cancel', button] : ['Close'], { useInnerText: true });
        if (button) red = middle((await actions.last().boundingBox())!);
        // Somebody who meant Cancel while the album was checked and presses now.
        await page.mouse.click(...middle(before.cancel!));
        await expect(dialog).toHaveCount(0);
        expect(sent, `${button}`).toEqual([]);
      }

      // The room of the red button is empty until there is something to delete.
      [, found] = answers[0];
      await ask();
      await page.mouse.click(...red);
      await expect(title).toHaveText(/^Checking/);
      release();
      await expect(actions).toHaveCount(2);

      if (what === 'an album') {
        const lines = await body.getByText(/^24.\(/).evaluate((count) => {
          const words = document.createRange();
          words.selectNodeContents(count);
          return new Set(Array.from(words.getClientRects(), (line) => line.top)).size;
        });
        expect.soft(lines, 'the number and its unit stay together').toBe(1);
      }

      // A song leaves with Undo, see below. An album stays where it is while it works, when the dialog
      // can only be left, and after it failed.
      if (what === 'a song') return;
      const before = await places();
      let fail = () => {};
      await page.route(`**${drop}`, async (route) => {
        await new Promise<void>((resolve) => { fail = resolve; });
        return route.fulfill({ status: 500, json: { message: 'offline' } });
      });
      await actions.last().click();
      await expect(actions).toHaveText(['Close', 'Deleting...'], { useInnerText: true });
      expect(await places()).toEqual(before);
      await expect.poll(() => sent.length).toBe(1);
      const checked = checks;
      fail();
      if (what === 'an album') {
        // Some of it can be gone, so it is looked at again before it is offered again.
        await expect.poll(() => checks).toBe(checked + 1);
        await expect(actions.last()).toHaveText('Deleting...', { useInnerText: true });
        release();
      }
      await expect(actions.last()).toHaveText(answers[0][0], { useInnerText: true });
      expect(await places()).toEqual(before);
    });
  }
}

/** What speaks against a deletion: two playlists, or what somebody else did with the song. */
const against = {
  playlists: { ...nobody, song_id: 's0', can_delete: true, sole_owner: true, own_playlists: ['Slow Evenings', 'Rain on the Roof'] },
  listeners: {
    ...nobody, song_id: 's0', can_delete: false, sole_owner: false, other_listeners: [
      { kind: 'other_listener_mark', summary: 'Another listener gave this song 5 stars' },
      { kind: 'other_listener_playlist', summary: 'Another listener has it in a playlist' },
    ],
  },
  album: {
    ...noSong, deletable_tracks: 23, protected_tracks: 1, deletable_bytes: 118_000_000, own_playlists: ['Slow Evenings', 'Rain on the Roof'],
    other_listeners: [{ kind: 'other_listener_mark', summary: 'Another listener gave Song 4 5 stars' }],
  },
};
for (const locale of ['en', 'de', 'fr', 'ru']) {
  for (const [width, height] of [[320, 640], [390, 844], [844, 390], [1280, 800]] as const) {
    test.describe(`${width} px in ${locale}`, () => {
      test.use({ locale, viewport: { width, height } });

      test('what speaks against a deletion is in sight without scrolling', async ({ context, page }) => {
        const t = inLanguage(locale);
        await openLibrary(context, page);
        await page.goto('/album/night');
        for (const [what, found] of Object.entries(against)) {
          const isAlbum = what === 'album';
          await page.route(removals[isAlbum ? 0 : 1]!.check, (route) => route.fulfill({ json: found }));
          const dots = page.getByRole('main').getByRole('button', {
            name: isAlbum ? t['library.album_actions']! : t['track_row.more_actions_for']!.replace('{title}', 'Song 1'), exact: true,
          });
          await dots.click();
          await page.getByRole('menuitem', { name: t[isAlbum ? 'guard.delete_album_btn' : 'player.delete_from_library']! }).click();
          const dialog = page.getByRole('dialog');
          await expect(dialog.getByRole('listitem').first()).toBeAttached();
          const hidden = await dialog.locator('[id$="-body"]').evaluate((body) => {
            const end = body.getBoundingClientRect().bottom;
            return Math.max(...Array.from(body.querySelectorAll('li'), (line) => Math.round(line.getBoundingClientRect().bottom - end)));
          });
          expect.soft(hidden, what).toBeLessThanOrEqual(0);
          await shot(dialog, `guard-${what}-${locale}-${width}`);
          await page.keyboard.press('Escape');
          await expect(dialog).toHaveCount(0);
        }
      });
    });
  }
}

/** A refusal of the server, whose own words nobody reads. */
const refusal = (code: string) => {
  const error = { message: 'said in English', code: 409, details: { code, stage: 'input', message: 'said in English', retry: 'not_retryable' } };
  return { status: 409, json: { message: 'said in English', code: 409, data: { ServerError: error } } };
};

test('a deletion that runs can be left, and its end leaves the next question alone', async ({ context, page }) => {
  const dots = await openAlbum(context, page);
  const row = page.getByRole('main').getByRole('button', { name: 'More actions for Song 1', exact: true });
  const [ofAlbum, ofSong] = removals;
  await page.route(ofAlbum.check, (route) => route.fulfill({ json: ofAlbum.answers[0][1] }));
  await page.route(ofSong.check, (route) => route.fulfill({ json: ofSong.answers[0][1] }));
  let end = () => {};
  await page.route(`**${ofAlbum.drop}`, async (route) => {
    await new Promise<void>((resolve) => { end = resolve; });
    return route.fulfill(refusal('delete_in_use'));
  });
  const dialog = page.getByRole('dialog');

  await dots.click();
  await page.getByRole('menuitem', { name: ofAlbum.entry }).click();
  await dialog.getByRole('button', { name: 'Delete Album' }).click();
  await expect(dialog.getByRole('button', { name: 'Deleting...' })).toBeVisible();
  // The other Close is the cross in the corner.
  await dialog.locator('button').filter({ hasText: 'Close' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(dots).toBeFocused();

  await row.click();
  await page.getByRole('menuitem', { name: ofSong.entry }).click();
  const remove = dialog.getByRole('button', { name: 'Delete Permanently' });
  await expect(remove).toBeEnabled();
  end();
  await expect(page.getByText('This music is in use right now and cannot be deleted yet. (Night Garden)')).toBeVisible();
  await expect(remove).toBeEnabled();
});

for (const end of ['the server does not know the album', 'the album has no songs']) {
  test(`a deletion whose answer is lost is over when ${end}`, async ({ context, page }) => {
    const dots = await openAlbum(context, page);
    const [album] = removals;
    const tracks = songs.map(({ id, title }) => ({
      song_id: id, title, can_delete: true, is_pending_discovery: false, protected_by_other_listener: false,
    }));
    let gone = false;
    await page.route(album.check, (route) => {
      if (!gone) return route.fulfill({ json: { ...album.answers[0][1], tracks } });
      return route.fulfill(end === 'the album has no songs' ? { json: { ...noSong, total_tracks: 0, tracks: [] } } : refusal('unknown_handle'));
    });
    await page.route(`**${album.drop}`, (route) => {
      gone = true;
      return route.fulfill({ status: 504, body: '' });
    });
    await dots.click();
    await page.getByRole('menuitem', { name: album.entry }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Delete Album' }).click();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page.getByText('Deleted: Night Garden')).toBeVisible();
    await expect(page).not.toHaveURL(/album\/night/);
  });
}

test('an album that is still being deleted opens its running window again, and is asked for once', async ({ context, page }) => {
  const dots = await openAlbum(context, page);
  const [album] = removals;
  const dialog = page.getByRole('dialog');
  let [checks, sent] = [0, 0];
  let gone = false;
  await page.route(album.check, (route) => {
    checks += 1;
    return route.fulfill(gone ? refusal('unknown_handle') : { json: album.answers[0][1] });
  });
  await page.route(`**${album.drop}`, (route) => {
    sent += 1;
    return route.fulfill({ status: 504, body: '' });
  });
  await dots.click();
  await page.getByRole('menuitem', { name: album.entry }).click();
  await dialog.getByRole('button', { name: 'Delete Album' }).click();
  const waits = dialog.getByText('The server has not said whether the album was deleted. Soulbeet keeps checking.');
  await expect(waits).toBeVisible();
  await expect.poll(() => checks).toBe(2);
  await dialog.locator('button').filter({ hasText: 'Close' }).click();
  await expect(dialog).toHaveCount(0);

  await dots.click();
  await page.getByRole('menuitem', { name: album.entry }).click();
  await expect(waits).toBeVisible();
  gone = true;
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText('Deleted: Night Garden')).toBeVisible();
  expect(sent).toBe(1);
});

test('what a deletion did is told without the words of the server', async ({ context, page }) => {
  const dots = await openAlbum(context, page);
  const [album] = removals;
  await page.route(album.check, (route) => route.fulfill({ json: album.answers[1][1] }));
  await page.route(`**${album.drop}`, (route) => route.fulfill({ json: {
    album_id: 'night', album_name: 'Night Garden', deleted_tracks: 1, dropped_discovery_tracks: 0, protected_tracks: 1,
    blocked_tracks: 1, deleted_song_ids: ['s0'], protected_song_ids: ['s1'], blocked_song_ids: ['s2'], message: 'said in English',
  } }));
  await dots.click();
  await page.getByRole('menuitem', { name: album.entry }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Delete 12 Tracks' }).click();
  const notice = page.locator('#soulbeet-notice');
  await expect(notice).toHaveText('1 of 3 songs deleted: Night Garden');

  const [, song] = removals;
  await page.route('**/api/curation/guard-preview/s3', (route) => route.fulfill({ json: { ...song.answers[2][1], song_id: 's3' } }));
  await page.route(/\/api\/curation\/(star|rate)$/, (route) => route.fulfill({ status: 409, json: { message: 'said in English', code: 409 } }));
  await page.getByRole('main').getByRole('button', { name: 'More actions for Song 4', exact: true }).click();
  await page.getByRole('menuitem', { name: song.entry }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Hide from my mixes' }).click();
  // After the five seconds of Undo.
  await expect(notice).toContainText('Song 4', { timeout: 9_000 });
  await expect(notice).not.toContainText('said in English');
  await expect(notice).toHaveText('Not hidden. Something went wrong. Try again. (Song 4)');
});

test('an album that is only hidden is never called deleted', async ({ context, page }) => {
  const dots = await openAlbum(context, page);
  const [album] = removals;
  const dialog = page.getByRole('dialog');
  let [checks, answer] = [0, () => {}];
  await page.route(album.check, async (route) => {
    checks += 1;
    if (checks > 1) await new Promise<void>((resolve) => { answer = resolve; });
    return route.fulfill({ json: album.answers[2][1] });
  });
  await page.route(`**${album.drop}`, (route) => route.fulfill({ status: 504, body: '' }));
  await dots.click();
  await page.getByRole('menuitem', { name: album.entry }).click();
  const [title, found] = [dialog.getByRole('heading'), dialog.getByRole('status').first()];
  const hide = dialog.getByRole('button', { name: 'Hide from my mixes' });
  await expect(hide).toBeVisible();
  const [question, says] = [await title.textContent(), await found.innerText()];
  await hide.click();
  await expect.poll(() => checks).toBe(2);
  await expect(dialog.getByRole('button', { name: 'Applying...' })).toBeVisible();
  await expect(title).toHaveText(question!);
  expect(await found.innerText()).toBe(says);
  answer();
  await expect(page.locator('#soulbeet-notice')).toHaveText('Still in the library. You can try again: Night Garden');
  await expect(hide).toBeVisible();
});

test('after the last look the album is still there, and the server is not called away', async ({ context, page }) => {
  await page.clock.install();
  const dots = await openAlbum(context, page);
  const [album] = removals;
  const dialog = page.getByRole('dialog');
  let checks = 0;
  await page.route(album.check, (route) => {
    checks += 1;
    return route.fulfill({ json: album.answers[0][1] });
  });
  await page.route(`**${album.drop}`, (route) => route.fulfill({ status: 504, body: '' }));
  await dots.click();
  await page.getByRole('menuitem', { name: album.entry }).click();
  await dialog.getByRole('button', { name: 'Delete Album' }).click();
  // The question, a look at once and one after each pause.
  for (const [look, pause] of [0, 2_000, 5_000, 10_000, 20_000, 30_000].entries()) {
    await page.clock.runFor(pause);
    await expect.poll(() => checks).toBe(look + 2);
  }
  await expect(page.locator('#soulbeet-notice')).toHaveText('Still in the library. You can try again: Night Garden');
  await expect(dialog.getByRole('button', { name: 'Delete Album' })).toBeEnabled();
});

const inLanguage = (locale: string): Record<string, string> =>
  Object.assign({}, ...['errors', 'library', 'player'].map((file) =>
    JSON.parse(readFileSync(join(e2eRoot, '..', 'locales', locale, `${file}.json`), 'utf8'))));

for (const locale of ['en', 'de', 'fr', 'es', 'ru']) {
  test.describe(`in ${locale}`, () => {
    test.use({ locale });

    test('of what is said after a deletion only the name is cut', async ({ context, page }) => {
      const name = 'The Rise and Fall of the Red Kite Island';
      const words = inLanguage(locale);
      const [album, song] = removals;
      await openLibrary(context, page);
      await page.route('**/rest/getAlbum*', (route) => (/getAlbum(\.view)?\?/.test(route.request().url())
        ? route.fulfill(ok({ album: {
          id: 'night', name, artist: 'Hollow Pines', artistId: 'h', songCount: 1, song: [{ ...songs[0], title: name, album: name }],
        } }))
        : route.fallback()));
      let found: unknown = album.answers[0][1];
      let answer: { status?: number; json: unknown } = { json: {} };
      await page.route(album.check, (route) => route.fulfill({ json: found }));
      await page.route(song.check, (route) => route.fulfill({ json: song.answers[0][1] }));
      await page.route(new RegExp(`(${album.drop}|${song.drop})$`), (route) => route.fulfill(answer));
      const done = (deleted: number, kept: number) => ({ json: {
        album_id: 'night', album_name: name, deleted_tracks: deleted, dropped_discovery_tracks: 0, protected_tracks: kept, blocked_tracks: 0,
        deleted_song_ids: Array.from({ length: deleted }, (_, i) => `d${i}`), protected_song_ids: Array.from({ length: kept }, (_, i) => `k${i}`),
        message: '',
      } });
      const longest = refusal('delete_blocked_by_other_user');
      const reason = words['errors.code.delete_blocked_by_other_user'];

      const notice = page.locator('#soulbeet-notice');
      const dots = page.getByRole('main').locator('button[aria-haspopup="menu"]');
      for (const [what, start, reply, check] of [
        ['a part', words['library.partly_deleted_toast'], done(20, 4), album.answers[1][1]],
        ['hidden', words['library.kept_hidden_toast'], done(0, 24), album.answers[2][1]],
        ['refused', reason, longest, album.answers[0][1]],
        ['still there', words['library.album_still_there_toast'], { status: 500, json: {} }, album.answers[0][1]],
        ['a song', reason, longest, null],
      ] as const) {
        await page.goto('/album/night');
        await expect(page.locator('html')).toHaveAttribute('lang', locale);
        [found, answer] = [check, reply];
        await (check ? dots.first() : dots.last()).click();
        await page.getByRole('menuitem').last().click();
        const actions = page.getByRole('dialog').locator('[id$="-body"] + div').getByRole('button');
        await expect(actions).toHaveCount(2);
        await actions.last().click();
        await expect(notice).toContainText(name, { timeout: 9_000 });
        for (const width of [1280, 390, 320]) {
          await page.setViewportSize({ width, height: 844 });
          const shown = await notice.locator('.beet-notice-label').evaluate((label, name) => {
            const text = label.firstChild as Text;
            const [end, at] = [label.getBoundingClientRect().bottom, text.data.lastIndexOf(name)];
            const lines = (from: number, to: number) => {
              const part = document.createRange();
              part.setStart(text, from);
              part.setEnd(text, to);
              return Array.from(part.getClientRects());
            };
            // The first letter of the name shows as well, and what follows it is at most a bracket.
            const all = [...lines(0, at + 1), ...(text.data.length - at - name.length > 1 ? lines(at + name.length, text.data.length) : [])];
            return { text: text.data, cut: Math.max(...all.map((line) => line.bottom)) > end + 1 };
          }, name);
          expect.soft(shown, `${what} at ${width} px`).toEqual({ text: expect.stringContaining((start ?? name).split('{')[0]!), cut: false });
        }
      }
    });
  });
}

for (const [locale, width] of [['de', 390], ['ru', 390], ['de', 320], ['ru', 1280]] as const) {
  test.describe(`${width} px in ${locale}, from the check to the end`, () => {
    test.use({ locale, viewport: { width, height: 844 } });

    test('the line with the album keeps its place', async ({ context, page }) => {
      await openLibrary(context, page);
      await page.goto('/album/night');
      await expect(page.locator('html')).toHaveAttribute('lang', locale);
      const [album] = removals;
      const waiting: (() => void)[] = [];
      let found: unknown = null;
      const held = () => new Promise<void>((resolve) => { waiting.push(resolve); });
      const go = async () => {
        await expect.poll(() => waiting.length).toBe(1);
        waiting.pop()!();
      };
      await page.route(album.check, async (route) => {
        await held();
        return route.fulfill({ json: found });
      });
      await page.route(`**${album.drop}`, async (route) => {
        await held();
        return route.fulfill({ status: 500, json: {} });
      });
      const dialog = page.getByRole('dialog');
      const line = dialog.getByText('Night Garden · Hollow Pines');
      const title = dialog.getByRole('heading');
      const actions = dialog.locator('[id$="-body"] + div').getByRole('button');
      const ask = async () => {
        await page.getByRole('main').locator('button[aria-haspopup="menu"]').first().click();
        await page.getByRole('menuitem').last().click();
        await expect(line).toBeVisible();
        await dialog.evaluate((all) => Promise.all(all.getAnimations({ subtree: true })
          .filter((move) => move.timeline === document.timeline && move.effect?.getTiming().iterations === 1)
          .map((move) => move.finished)));
      };
      const places: Record<string, unknown> = {};
      let checking = '';
      for (const [button, answer] of [...album.answers].reverse()) {
        found = answer;
        await ask();
        checking = (await title.textContent())!;
        places[`check of ${button}`] = await line.boundingBox();
        await go();
        await expect(title).not.toHaveText(checking);
        places[`${button}`] = await line.boundingBox();
        if (button === 'Delete Album') continue;
        await page.keyboard.press('Escape');
        await expect(dialog).toHaveCount(0);
      }
      await actions.last().click();
      await expect(actions.last()).toHaveAttribute('aria-busy', 'true');
      places['deleting'] = await line.boundingBox();
      await go();
      await expect(title).toHaveText(checking);
      places['looking'] = await line.boundingBox();
      await go();
      await expect(title).not.toHaveText(checking);
      places['asked again'] = await line.boundingBox();
      const [first] = Object.values(places);
      expect(places).toEqual(Object.fromEntries(Object.keys(places).map((state) => [state, first])));
    });
  });
}

test('an album without songs says why nothing can be done with it', async ({ context, page }) => {
  await openLibrary(context, page);
  await page.route('**/rest/getAlbum*', (route) => (/getAlbum(\.view)?\?/.test(route.request().url())
    ? route.fulfill(ok({ album: { id: 'night', name: 'Night Garden', artist: 'Hollow Pines', artistId: 'h', songCount: 0, song: [] } }))
    : route.fallback()));
  await page.goto('/album/night');
  await page.getByRole('main').getByRole('button', { name: 'Album actions', exact: true }).click();
  for (const entry of ['Add to Queue', 'Add to Playlist', 'Share Album', 'Delete Album']) {
    const item = page.getByRole('menuitem', { name: entry });
    await expect(item).toBeDisabled();
    await expect(item).toContainText('No tracks in this album.');
  }
});

test('a song is deleted once, and only after the check, the question and five seconds of Undo', async ({ context, page }) => {
  await openAlbum(context, page);
  const main = page.getByRole('main');
  const dots = main.getByRole('button', { name: 'More actions for Song 1', exact: true });
  const dialog = page.getByRole('dialog');
  let release = () => {};
  await page.route('**/api/curation/guard-preview/s0', async (route) => {
    await new Promise<void>((resolve) => { release = resolve; });
    return route.fulfill({ json: { ...nobody, song_id: 's0', can_delete: true, sole_owner: true } });
  });
  await page.route('**/api/curation/drop', (route) => route.fulfill({
    json: {
      song_id: 's0', action: 'deleted_from_library', promoted_discovery: false, deleted_from_disk: true,
      archival_upgrade_queued: false, message: 'Deleted from your library',
    },
  }));
  const sent: unknown[] = [];
  page.on('request', (request) => {
    if (/\/api\/curation\/(drop|star|rate)/.test(request.url())) sent.push(request.postDataJSON());
  });
  const ask = async () => {
    await dots.click();
    await page.getByRole('menuitem', { name: 'Delete from Library' }).click();
    await expect(dialog.getByRole('heading')).toHaveText(/^Checking/);
  };
  const answer = async () => {
    release();
    await expect(dialog.getByRole('button', { name: 'Delete Permanently' })).toBeVisible();
  };

  await ask();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
  release();
  await ask();
  await answer();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);

  await ask();
  await answer();
  await dialog.getByRole('button', { name: 'Delete Permanently' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(dots).toHaveCount(0);
  await expect(page.getByText('Deleting “Song 1” from Library')).toBeVisible();
  await page.getByRole('button', { name: 'Undo', exact: true }).click();
  await expect(dots).toBeVisible();
  await page.waitForTimeout(6_000);
  expect(sent).toEqual([]);

  await ask();
  await answer();
  await dialog.getByRole('button', { name: 'Delete Permanently' }).click();
  const pressed = Date.now();
  await expect(dots).toHaveCount(0);
  await expect.poll(() => sent.length, { intervals: [50] }).toBe(1);
  expect(Date.now() - pressed).toBeGreaterThan(4_500);
  await page.waitForTimeout(6_000);
  expect(sent).toEqual([{ req: expect.objectContaining({ song_id: 's0', confirm_delete: true }) }]);
  await expect(dots).toHaveCount(0);
});

type Sent = { id: string; sure: boolean; at: number };

/** Answers what removes songs, and notes what the server hears and when. */
async function noteRemovals(page: Page): Promise<Sent[]> {
  const sent: Sent[] = [];
  await page.route('**/api/curation/guard-preview/*', (route) => route.fulfill({
    json: { ...nobody, song_id: route.request().url().split('/').pop(), can_delete: true, sole_owner: true },
  }));
  await page.route('**/api/discovery/pending*', (route) => route.fulfill({
    json: ['Silver', 'Amber', 'Coral'].filter((title) => !sent.some(({ id }) => id === title)).map((title) => ({
      id: title, song_id: `song-${title}`, title, artist: 'Hollow Pines', album: 'Night Garden', path: `${title}.flac`,
      folder_id: 'f', profile: 'Balanced', rating: null, status: 'Pending', created_at: new Date().toISOString(),
    })),
  }));
  await page.route('**/api/curation/drop', (route) => {
    const { req } = route.request().postDataJSON() as { req: { song_id: string; discovery_track_id?: string; confirm_delete: boolean } };
    sent.push({ id: req.discovery_track_id ?? req.song_id, sure: req.confirm_delete, at: Date.now() });
    return route.fulfill({ json: {
      song_id: req.song_id, action: req.confirm_delete ? 'deleted_from_library' : 'dropped_discovery', promoted_discovery: false,
      deleted_from_disk: true, archival_upgrade_queued: false, message: 'Done',
    } });
  });
  return sent;
}

const undo = (page: Page) => page.getByRole('button', { name: 'Undo', exact: true });

/** Presses Drop on the New pick on screen, which has to be `title`. */
async function drop(page: Page, title: string): Promise<number> {
  await expect(page.getByRole('main').getByTitle(title, { exact: true })).toBeVisible();
  await page.getByRole('main').getByRole('button', { name: 'Drop', exact: true }).click();
  await expect(page.getByText(`Dropped “${title}”`)).toBeVisible();
  return Date.now();
}

async function deleteSong(page: Page, title: string): Promise<number> {
  await page.getByRole('main').getByRole('button', { name: `More actions for ${title}`, exact: true }).click();
  await page.getByRole('menuitem', { name: 'Delete from Library' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Delete Permanently' }).click();
  await expect(page.getByText(`Deleting “${title}” from Library`)).toBeVisible();
  return Date.now();
}

test('Undo brings a Drop back, and the next Drop sends the one before', async ({ context, page }) => {
  const sent = await noteRemovals(page);
  await openLibrary(context, page);
  await page.goto('/discover');
  await drop(page, 'Silver');
  await undo(page).click();
  await expect(page.getByRole('main').getByTitle('Silver', { exact: true })).toBeVisible();
  await page.waitForTimeout(6_000);
  expect(sent).toEqual([]);

  await drop(page, 'Silver');
  // The song that takes its place takes no press for 0.6 seconds.
  await page.waitForTimeout(700);
  const pressed = await drop(page, 'Amber');
  await expect.poll(() => sent.map(({ id }) => id), { timeout: 2_000 }).toEqual(['Silver']);
  await expect.poll(() => sent.length, { intervals: [50] }).toBe(2);
  expect(sent[1]!.at - pressed).toBeGreaterThan(4_500);
  await page.waitForTimeout(6_000);
  expect(sent.map(({ id, sure }) => [id, sure])).toEqual([['Silver', false], ['Amber', false]]);
  await expect(page.getByRole('main').getByTitle('Coral', { exact: true })).toBeVisible();
});

test('nothing shortens the five seconds of a deletion', async ({ context, page }) => {
  const sent = await noteRemovals(page);
  await openAlbum(context, page);
  const pressed = [await deleteSong(page, 'Song 1'), await deleteSong(page, 'Song 2')];
  await page.getByRole('link', { name: 'Discover', exact: true }).first().click();
  await drop(page, 'Silver');
  await undo(page).click();
  await expect(page.getByRole('main').getByTitle('Silver', { exact: true })).toBeVisible();
  await expect(page.getByText('Deleting “Song 2” from Library')).toBeVisible();
  expect(sent).toEqual([]);

  await expect.poll(() => sent.length, { intervals: [50] }).toBe(2);
  expect(sent.map(({ id, sure }) => [id, sure])).toEqual([['s0', true], ['s1', true]]);
  sent.forEach(({ at }, i) => expect(at - pressed[i]!).toBeGreaterThan(4_500));
  await page.waitForTimeout(6_000);
  expect(sent).toHaveLength(2);
});

test('what still waits for Undo is sent when the page goes', async ({ context, page }) => {
  // Playwright does not hear what a page sends while it goes, so the page writes it down.
  await page.addInitScript(() => {
    window.Blob = class extends Blob {
      said: string;
      constructor(parts: BlobPart[] = [], options?: BlobPropertyBag) {
        super(parts, options);
        this.said = parts.join('');
      }
    };
    navigator.sendBeacon = (url, body) => {
      const before = localStorage.getItem('beacons') ?? '';
      localStorage.setItem('beacons', `${before}${url} ${(body as Blob & { said: string }).said}\n`);
      return true;
    };
  });
  const beacons = async () => (await page.evaluate(() => localStorage.getItem('beacons') ?? ''))
    .split('\n').filter(Boolean).map((line) => {
      const [url, said] = [line.slice(0, line.indexOf('?')), JSON.parse(line.slice(line.indexOf(' ')))];
      return [url, said.req.discovery_track_id ?? said.req.song_id, said.req.confirm_delete];
    });
  const sent = await noteRemovals(page);
  await openAlbum(context, page);
  await deleteSong(page, 'Song 1');
  await page.goto('/discover');
  await drop(page, 'Silver');
  await page.reload();
  await expect(page.getByRole('main').getByTitle('Amber', { exact: true })).toBeVisible();
  await page.waitForTimeout(9_000);
  expect(await beacons()).toEqual([['/api/curation/drop', 's0', true], ['/api/curation/drop', 'Silver', false]]);
  // The next page says a Drop again, which the server takes as done. A deletion it never repeats.
  expect(sent.map(({ id }) => id)).toEqual(['Silver']);
  await expect(page.getByRole('main').getByTitle('Amber', { exact: true })).toBeVisible();
});
