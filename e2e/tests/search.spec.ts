// Unified single-box catalog search through the UI on the MusicBrainz stub: canonical ranking,
// compilation deduplication, karaoke filtering, album tracklists and artist discographies.

import type { BrowserContext, Locator, Page, WebSocketRoute } from '@playwright/test';
import { expect, test } from '@playwright/test';
import {
  catalogRow,
  catalogSection,
  countDownloads,
  downloadTrackRow,
  freshSession,
  noticeCard,
  openSoulseekSearch,
  performSearch,
  searchTrackSources,
} from '../helpers/app.js';
import {
  atticSignals,
  collectedDispatches,
  glassAtlas,
  liveAtTheAnnex,
  liveAtTheExchange,
  maritime,
  morseBloom,
  pylonSong,
  semaphoreGardens,
  wirelessOrchards,
} from '../fixtures/dataset.js';

// The app spaces MusicBrainz requests out (1 req/s by design), so its
// results can queue up behind other workers' searches.
const RESULT_TIMEOUT = 45_000;

// Orchid Telegraph's releases as the app lists them: studio albums, then
// studio EPs, then compilations before live albums before demos, then
// singles, each oldest first. The demo's release has no status; its bootleg
// is left out.
const discography = [
  { album: wirelessOrchards, facts: '2014 · Album' },
  { album: semaphoreGardens, facts: '2017 · Album' },
  { album: morseBloom, facts: '2015 · EP' },
  { album: collectedDispatches, facts: '2020 · Album · Compilation' },
  { album: liveAtTheExchange, facts: '2018 · Album · Live' },
  { album: atticSignals, facts: '2012 · Album · Demo' },
  { album: pylonSong, facts: '2019 · Single' },
];

test('collapses compilation duplicates and strips karaoke versions for a single-box query', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-reaper');

  await performSearch(page, 'Blue oyster the reaper', 'ALL');

  const catalog = catalogSection(page);
  // One canonical studio track on Agents of Fortune, zero compilation duplicates,
  // and zero karaoke/tribute spam.
  const trackRows = catalog.getByRole('list', { name: 'Tracks' }).getByRole('listitem');
  await expect(trackRows).toHaveCount(1);
  await expect(trackRows.first()).toContainText("(Don't Fear) The Reaper");
  await expect(trackRows.first()).toContainText('Blue Öyster Cult');
  await expect(trackRows.first()).toContainText('Agents of Fortune');

  await expect(catalog.getByText('Greatest Hits')).toHaveCount(0);
  await expect(catalog.getByText(/Karaoke/i)).toHaveCount(0);
});

test('filters by tab and opens album tracklists and artist discographies', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-drilldown');

  await performSearch(page, 'Blue oyster', 'ALL');

  const catalog = catalogSection(page);
  await expect(catalog.getByRole('heading', { name: 'Artists', exact: true })).toBeVisible();
  await expect(catalog.getByRole('heading', { name: 'Tracks', exact: true })).toBeVisible();
  await expect(catalog.getByRole('heading', { name: 'Albums', exact: true })).toBeVisible();
  await expect(catalog.getByText(/Tribute Band/i)).toHaveCount(0);

  // The Tracks tab shows only tracks.
  await page.getByRole('tab', { name: 'Tracks', exact: true }).click();
  await expect(catalog.getByRole('heading', { name: 'Tracks', exact: true })).toBeVisible();
  await expect(catalog.getByRole('heading', { name: 'Albums', exact: true })).toHaveCount(0);
  await expect(catalog.getByRole('heading', { name: 'Artists', exact: true })).toHaveCount(0);

  // The Albums tab shows albums and opens Agents of Fortune's tracklist.
  await page.getByRole('tab', { name: 'Albums', exact: true }).click();
  await expect(catalog.getByRole('heading', { name: 'Albums', exact: true })).toBeVisible();
  await expect(catalog.getByRole('heading', { name: 'Tracks', exact: true })).toHaveCount(0);

  const albumRow = catalogRow(page, 'Agents of Fortune');
  await expect(albumRow).toContainText('Blue Öyster Cult');
  await albumRow.getByText('Agents of Fortune', { exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Agents of Fortune', exact: true })).toBeVisible({
    timeout: RESULT_TIMEOUT,
  });
  await expect(page.getByText(/^1976 · /)).toBeVisible({ timeout: RESULT_TIMEOUT });
  for (const title of [
    "This Ain't the Summer of Love",
    'True Confessions',
    "(Don't Fear) The Reaper",
    'E.T.I. (Extra Terrestrial Intelligence)',
  ]) {
    await expect(page.getByText(title, { exact: true })).toBeVisible({
      timeout: RESULT_TIMEOUT,
    });
  }

  // The Artists tab leads to the page of an artist. MusicBrainz knows no top tracks.
  await page.getByRole('tab', { name: 'Artists', exact: true }).click();
  await expect(catalog.getByRole('heading', { name: 'Artists', exact: true })).toBeVisible();
  await catalog.getByRole('button', { name: /Blue Öyster Cult/ }).click();

  await expect(page.getByRole('heading', { name: 'Blue Öyster Cult', exact: true })).toBeVisible({
    timeout: RESULT_TIMEOUT,
  });
  await expect(
    page.getByRole('heading', { name: 'Albums, EPs & Singles', exact: true }),
  ).toBeVisible({ timeout: RESULT_TIMEOUT });
  await expect(page.getByRole('heading', { name: 'Top Tracks', exact: true })).toHaveCount(0);
  await expect(page.getByText('Agents of Fortune').first()).toBeVisible();
  await expect(page.getByText('Fire of Unknown Origin').first()).toBeVisible();

  await page.getByRole('button', { name: 'Back to results' }).click();
  await expect(catalog).toBeVisible();
});

test('finds a song with its artist and album', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-track');

  await performSearch(page, 'Northern Line', 'TRACK');

  const catalog = catalogSection(page);
  await expect(catalog.getByText('Northern Line', { exact: true })).toBeVisible();
  await expect(catalog.getByText(glassAtlas.artist).first()).toBeVisible();
  await expect(catalog.getByText(glassAtlas.title).first()).toBeVisible();
});

test('narrows a track search with artist and title in the single box', async ({ context, page }) => {
  await freshSession(context, page, 'search-artist');

  await performSearch(page, 'Maritime', 'TRACK', maritime.artist);

  const catalog = catalogSection(page);
  await expect(catalog.getByText(maritime.artist).first()).toBeVisible({ timeout: RESULT_TIMEOUT });
  await expect(catalog.getByText('Maritime', { exact: true }).first()).toBeVisible();
});

test('finds a MusicBrainz album and opens its tracklist', async ({ context, page }) => {
  await freshSession(context, page, 'search-album');

  await performSearch(page, glassAtlas.title, 'ALBUM');

  const albumRow = catalogRow(page, glassAtlas.title);
  await expect(albumRow).toBeVisible({ timeout: RESULT_TIMEOUT });
  await albumRow.getByText(glassAtlas.title, { exact: true }).click();
  await expect(page.getByRole('heading', { name: glassAtlas.title, exact: true })).toBeVisible({
    timeout: RESULT_TIMEOUT,
  });

  for (const track of glassAtlas.tracks) {
    await expect(page.getByText(track.title, { exact: true })).toBeVisible({
      timeout: RESULT_TIMEOUT,
    });
  }
});

test('shows the empty state when nothing matches', async ({ context, page }) => {
  await freshSession(context, page, 'search-empty');

  const missing = 'definitely not in the catalog';
  await performSearch(page, missing, 'ALL');

  await expect(noticeCard(page)).toContainText('No catalog matches', { timeout: RESULT_TIMEOUT });
  await expect(noticeCard(page)).toContainText(`Check “${missing}” or search another source.`);
});

test('opens a MusicBrainz artist discography (studio first, singles last) and its albums', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-discography');

  await performSearch(page, wirelessOrchards.artist, 'ARTIST');

  await catalogSection(page)
    .getByRole('button', { name: new RegExp(wirelessOrchards.artist) })
    .click();

  await expect(
    page.getByRole('heading', { name: wirelessOrchards.artist, exact: true }),
  ).toBeVisible();
  // The name is there at once, the releases take several questions to MusicBrainz.
  await expect(
    page.getByRole('heading', { name: 'Albums, EPs & Singles', exact: true }),
  ).toBeVisible({ timeout: RESULT_TIMEOUT });

  const releases = page.getByRole('list', { name: 'Albums, EPs & Singles' });
  const releaseRows = releases.getByRole('listitem');
  await expect(releaseRows).toHaveCount(discography.length);
  await expect(releaseRows).toContainText(discography.map(({ album }) => album.title));
  await expect(releaseRows).toContainText(discography.map(({ facts }) => facts.slice(0, 4)));
  await expect(page.getByText(liveAtTheAnnex.title)).toHaveCount(0);

  // Opens both an official release and one whose release has no status, each with its way back.
  for (const { album, facts } of discography.filter(({ album }) =>
    [wirelessOrchards, atticSignals].includes(album),
  )) {
    await releaseRows
      .filter({ hasText: album.title })
      .first()
      .getByRole('button', { name: album.title, exact: true })
      .click();
    await expect(page.getByRole('heading', { name: album.title, exact: true })).toBeVisible();
    await expect(page.getByText(facts).first()).toBeVisible();
    for (const track of album.tracks) {
      await expect(page.getByText(track.title, { exact: true })).toBeVisible({
        timeout: RESULT_TIMEOUT,
      });
    }
    await page.getByRole('button', { name: `Back to ${album.artist}` }).click();
    await expect(releaseRows).toHaveCount(discography.length);
  }
});

test('looking around downloads nothing, and every way to get a song asks once', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-once');
  // Accepted and never done, so the song stays on its way.
  let request = {};
  await page.route('**/api/acquire-and-play', async (route) => {
    request = route.request().postDataJSON();
    await route.fulfill({
      json: {
        request_id: 'req-1',
        status: { kind: 'started', batch_id: 'b-1', job_id: 'j-1', backend_ids: ['slskd'] },
      },
    });
  });
  const asked = countDownloads(page);
  await performSearch(page, 'Blue oyster the reaper', 'ALL');
  const title = "(Don't Fear) The Reaper";
  const row = catalogRow(page, title);

  // Title, cover, artist and album, the sources, and the menu.
  const back = page.getByRole('button', { name: 'Back to results' });
  await row.getByRole('button', { name: title, exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Agents of Fortune', exact: true })).toBeVisible();
  await back.click();
  await expect(row.getByRole('button', { name: title, exact: true })).toBeFocused();
  await row.getByRole('button', { name: 'Blue Öyster Cult', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Blue Öyster Cult', exact: true })).toBeVisible();
  await back.click();
  await searchTrackSources(row);
  await expect(page.getByRole('heading', { name: 'Download options', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Back', exact: true }).click();
  const more = row.getByRole('button', { name: /^More options for / });
  await more.click();
  await page.keyboard.press('Escape');
  await expect(more).toBeFocused();
  expect(asked).toEqual([]);

  // A double tap on the cloud, then the same song on the page of its album and in both menus.
  await row.getByRole('button', { name: `Download and play ${title}` }).dblclick();
  await expect(row).toContainText('Downloading…');
  await row.getByRole('button', { name: title, exact: true }).click();
  const listed = page.getByRole('listitem').filter({ hasText: title });
  await expect(listed.getByRole('button', { name: `Downloading ${title}` })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  await listed.getByRole('button', { name: /^More options for / }).click();
  for (const name of ['Download & play', 'Download only']) {
    await expect(page.getByRole('menuitem', { name })).toBeDisabled();
  }
  // Transfers shows the request while its source is looked for.
  await expect(page.getByRole('menuitem', { name: 'View transfer' })).toBeVisible();
  expect(asked).toEqual(['/api/acquire-and-play']);
  expect(request).toMatchObject({ req: { play_now: true } });
});

test('Download only asks once and starts no music', async ({ context, page }) => {
  await freshSession(context, page, 'search-only');
  let request = {};
  await page.route('**/api/acquire-and-play', async (route) => {
    request = route.request().postDataJSON();
    await route.fulfill({
      json: {
        request_id: 'req-2',
        status: { kind: 'started', batch_id: 'b-2', job_id: 'j-2', backend_ids: ['slskd'] },
      },
    });
  });
  const asked = countDownloads(page);
  await performSearch(page, 'Blue oyster the reaper', 'TRACK');
  const row = catalogRow(page, 'The Reaper');
  await downloadTrackRow(row);
  await expect(row).toContainText('Downloading…');
  expect(asked).toEqual(['/api/acquire-and-play']);
  expect(request).toMatchObject({ req: { prefer_fast: false, play_now: false } });
});

type Row = Record<string, unknown> & { item: string };

const song = (title: string, over: Record<string, unknown> = {}) => ({
  id: `track-${title}`, title, artist: 'Static Harbor', artist_id: 'artist-1',
  album_id: 'album-1', album_title: 'Driftwood Codes', duration_secs: 245, provider: 'musicbrainz', ...over,
});
const record = (title: string, over: Record<string, unknown> = {}) => ({
  id: `album-${title}`, title, artist: 'Static Harbor', artist_id: 'artist-1',
  release_date: '2019-05-10', release_types: ['Album'], track_count: 3, provider: 'musicbrainz', ...over,
});

/** The catalog answers with exactly this. */
async function answerCatalog(page: Page, found: { tracks?: object[]; albums?: object[]; artists?: object[] }) {
  await page.route('**/api/metadata/search/unified', (route) =>
    route.fulfill({ json: { query: 'tidal', provider: 'musicbrainz', tracks: [], albums: [], artists: [], ...found } }));
}

/** The transfers are what a test says they are. `drop` ends the connection, and the app makes a new one, which brings no list
 * while the server `isAway`. */
async function answerTransfers(page: Page) {
  const open = new Set<WebSocketRoute>();
  const list = { rows: [] as Row[], connections: 0, isAway: false };
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    list.connections += 1;
    if (list.isAway) return void socket.close();
    open.add(socket);
    socket.onClose(() => open.delete(socket));
    setTimeout(() => socket.send(Buffer.from(JSON.stringify({ Snapshot: list.rows }))), 50);
  });
  return Object.assign(list, {
    say: (event: object) => open.forEach((socket) => socket.send(Buffer.from(JSON.stringify(event)))),
    drop: async () => {
      const before = list.connections;
      const sockets = [...open];
      open.clear();
      await Promise.all(sockets.map((socket) => socket.close()));
      await expect.poll(() => list.connections, { timeout: 45_000 }).toBeGreaterThan(before);
    },
  });
}

const file = (item: string, over: Record<string, unknown> = {}): Row => ({
  id: item, source: 'peer', item, size: 100, transferred: 42, state: 'InProgress', percent: 42, speed: 0, error: null,
  backend: 'slskd', batch_id: null, batch_label: null, index: null, ...over,
});

/** The same row on the way, by the name of its button. */
const isComing = (row: Locator) => row.getByRole('button', { name: /^Downloading / });

test('a download marks the song and the album with its whole name and no other', async ({ context, page }) => {
  const transfers = await answerTransfers(page);
  transfers.rows = [
    file('Music\\Static Harbor\\Glass Atlas\\01 - Northern Line.flac'),
    file('new\\01 Undertow.flac', {
      batch_id: 'b1', batch_label: 'Hollow Pines - Greatest Hits',
      asked_album: { artist: 'Hollow Pines', title: 'Greatest Hits' },
    }),
  ];
  await answerCatalog(page, {
    tracks: [song('Northern Line'), song('Northern Line (Live)'), song('Glass Atlas')],
    albums: [record('Greatest Hits'), record('Greatest Hits', { id: 'album-2', artist: 'Hollow Pines' })],
  });
  await freshSession(context, page, 'search-names');
  const asked = countDownloads(page);
  await performSearch(page, 'northern line', 'ALL');
  const rows = catalogSection(page).getByRole('listitem');
  await expect(isComing(rows.nth(0))).toHaveAccessibleName('Downloading Northern Line, 42%');
  for (const free of [1, 2]) await expect(isComing(rows.nth(free))).toHaveCount(0);
  const [other, asksFor] = [rows.filter({ hasText: 'Static Harbor' }).last(), rows.last()];
  await expect(isComing(asksFor)).toHaveAccessibleName('Downloading Greatest Hits, 42%');
  await expect(other.getByRole('button', { name: 'Download Greatest Hits' })).toBeEnabled();
  // Asked for on another device, so it is not asked for again.
  await isComing(asksFor).click({ force: true });
  expect(asked).toEqual([]);
});

test('an album whose last message was lost is free after the connection came back', async ({ context, page }) => {
  const transfers = await answerTransfers(page);
  await answerCatalog(page, { albums: [record('Driftwood Codes')] });
  await page.route('**/api/auto-download', (route) => route.fulfill({ json: { Accepted: { batch_id: 'batch-1' } } }));
  await freshSession(context, page, 'search-lost');
  const asked = countDownloads(page);
  await performSearch(page, 'driftwood', 'ALL');
  const row = catalogRow(page, 'Driftwood Codes');
  const arrow = row.getByRole('button', { name: 'Download Driftwood Codes' });
  await arrow.click();
  await expect(isComing(row)).toBeVisible();
  expect(asked).toHaveLength(1);

  // The server said that it failed while nobody listened.
  await transfers.drop();
  await expect(arrow).toBeVisible({ timeout: 15_000 });
  await arrow.click();
  await expect(isComing(row)).toBeVisible();
  expect(asked).toHaveLength(2);

  // This time its files are among the transfers.
  const album = { batch_id: 'batch-1', batch_label: 'Driftwood Codes' };
  transfers.rows = [file('new\\01 Tidal Memory.flac', album), file('new\\02 Undertow.flac', { ...album, percent: 0 })];
  await transfers.drop();
  await expect(isComing(row)).toHaveAccessibleName('Downloading Driftwood Codes, 21%');
  transfers.rows = transfers.rows.map((one) => ({ ...one, state: 'ImportSkipped', percent: 100 }));
  transfers.say({ Progress: transfers.rows });
  await expect(row).toContainText('Couldn’t download');
  await row.getByRole('button', { name: /^More options for / }).click();
  await expect(row.getByText('Could not be added to your library')).toBeVisible();
  await expect(row.getByRole('menuitem', { name: 'View transfer' })).toBeVisible();
});

test('nothing is asked for while the list of transfers is old, and Search says why', async ({ context, page }) => {
  const transfers = await answerTransfers(page);
  transfers.rows = [file('Music\\Static Harbor\\Glass Atlas\\01 - Northern Line.flac')];
  await answerCatalog(page, { tracks: [song('Northern Line'), song('Undertow')], albums: [record('Driftwood Codes')] });
  await page.route('**/api/auto-download', (route) => route.fulfill({ json: { Accepted: { batch_id: 'batch-1' } } }));
  await freshSession(context, page, 'search-old-list');
  const asked = countDownloads(page);
  await performSearch(page, 'northern line', 'ALL');
  const coming = catalogRow(page, 'Northern Line');
  await expect(isComing(coming)).toHaveAccessibleName('Downloading Northern Line, 42%');

  transfers.isAway = true;
  await transfers.drop();
  await expect(coming).toContainText('Last update · 42%', { timeout: 15_000 });
  const album = page.getByRole('button', { name: 'Download Driftwood Codes' });
  const why = page.getByText('No connection to the server. You can download when it is back.');
  for (const button of [page.getByRole('button', { name: 'Download and play Undertow' }), album]) {
    await expect(why).toBeHidden({ timeout: 15_000 });
    await button.click();
    await expect(why).toBeVisible();
  }
  expect(asked).toEqual([]);

  transfers.isAway = false;
  await expect(isComing(coming)).toHaveAccessibleName('Downloading Northern Line, 42%', { timeout: 45_000 });
  await album.click();
  // The row of a song names its album as well.
  await expect(isComing(catalogSection(page).getByRole('list', { name: 'Albums' }))).toBeVisible();
  expect(asked).toHaveLength(1);
});

test('the focus comes back to what opened a page, one page at a time', async ({ context, page }) => {
  const name = 'Blue Öyster Cult';
  await page.route('**/api/metadata/artist', async (route) => {
    const response = await route.fetch();
    const catalog = (await response.json()) as { albums: object[] };
    catalog.albums.push(record('Driftwood Single', { artist: name, release_types: ['Single'] }));
    return route.fulfill({ response, json: catalog });
  });
  await freshSession(context, page, 'search-focus');
  await performSearch(page, 'Blue oyster', 'ALL');
  const row = catalogRow(page, 'Agents of Fortune');
  const back = page.getByRole('button', { name: 'Back to results' });

  // The tile of an artist, and from their page an album and the way back to them.
  const tile = catalogSection(page).locator('.grid').getByRole('button', { name: new RegExp(`^${name}`) });
  await tile.click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  const release = page.getByRole('list', { name: 'Albums, EPs & Singles' }).getByRole('button', {
    name: 'Agents of Fortune', exact: true,
  });
  await release.click();
  await expect(page.getByRole('heading', { name: 'Agents of Fortune', exact: true })).toBeVisible();
  await page.getByRole('button', { name: `Back to ${name}` }).click();
  await expect(release).toBeFocused();

  // The tab they were going through is still chosen.
  const singles = page.getByRole('tab', { name: 'Singles' });
  await singles.click();
  const single = page.getByRole('list', { name: 'Albums, EPs & Singles' }).getByRole('button', {
    name: 'Driftwood Single', exact: true,
  });
  await single.click();
  await page.getByRole('button', { name: `Back to ${name}` }).click();
  await expect(singles).toHaveAttribute('aria-selected', 'true');
  await expect(single).toBeFocused();
  await back.click();
  await expect(tile).toBeFocused();

  // The artist of an album, on its page.
  await row.getByRole('button', { name: 'Agents of Fortune', exact: true }).click();
  const artist = page.getByRole('main').getByRole('button', { name, exact: true }).first();
  await artist.click();
  await page.getByRole('button', { name: 'Back to Agents of Fortune' }).click();
  await expect(artist).toBeFocused();
});

/** A music server that finds exactly this, once `held` is over. */
async function answerLibrary(page: Page, found: object, held?: Promise<void>) {
  await page.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    const navidrome = {
      base_url: 'http://navidrome.invalid', username: 'ann', subsonic_salt: '', subsonic_token: '',
      api_version: '1.16.1', client_name: 'soulbeet',
    };
    return route.fulfill({ response, json: { ...((await response.json()) as object), navidrome } });
  });
  await page.route('http://navidrome.invalid/rest/**', async (route) => {
    const isSearch = route.request().url().includes('search3');
    if (isSearch) await held;
    await route.fulfill({
      headers: { 'access-control-allow-origin': '*' },
      json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...(isSearch && { searchResult3: found }) } },
    });
  });
}

const ownSong = (at: number) => ({
  id: `own-${at}`, title: `Tidal Song ${at}`, artist: 'Mira Vale', album: 'Glasshouse', duration: 200,
});

/** A search on a phone whose library has not answered yet, and `answer` lets it. */
async function searchBeforeTheLibrary(
  context: BrowserContext, page: Page, found: object, user: string, catalog: { artists?: object[]; songs?: number } = {},
) {
  await page.setViewportSize({ width: 390, height: 700 });
  let answer = () => {};
  const held = new Promise<void>((resolve) => {
    answer = resolve;
  });
  await answerLibrary(page, found, held);
  const { artists, songs = 20 } = catalog;
  await answerCatalog(page, { tracks: Array.from({ length: songs }, (_, at) => song(`Wave ${at}`)), artists });
  await freshSession(context, page, user);
  await openSoulseekSearch(page);
  await page.locator('#search-query').fill('tidal');
  // The catalog does not wait longer than this for the library.
  await expect(catalogRow(page, 'Wave 0')).toBeVisible({ timeout: 5_000 });
  return answer;
}

const top = async (row: Locator) => Math.round((await row.boundingBox())!.y);

test('a library that answers late moves no row from under the finger', async ({ context, page }) => {
  // It has the first song of the catalog, whose row goes away.
  const first = { id: 'own-wave', title: 'Wave 0', artist: 'Static Harbor', duration: 245 };
  const found = { song: [first, ...[0, 1, 2, 3, 4, 5].map(ownSong)] };
  const answer = await searchBeforeTheLibrary(context, page, found, 'search-late');
  const row = catalogRow(page, 'Wave 1');
  const before = await top(row);
  answer();
  await expect(page.getByText('Tidal Song 0')).toBeAttached();
  await expect.poll(() => top(row)).toBe(before);
});

test('a library that answers late moves no artist from under the finger', async ({ context, page }) => {
  const artists = Array.from({ length: 20 }, (_, at) => ({ id: `choir-${at}`, name: `Choir ${at}`, provider: 'deezer' }));
  const found = { artist: [{ id: 'own', name: 'Tidal Choir', albumCount: 1 }] };
  const answer = await searchBeforeTheLibrary(context, page, found, 'search-late-artists', { artists });
  await page.getByRole('tab', { name: 'Artists', exact: true }).click();
  const card = page.getByRole('tabpanel').getByRole('button', { name: /^Choir 2\b/ });
  await expect(card).toBeVisible();
  const before = await top(card);
  answer();
  await expect(page.getByText('Tidal Choir')).toBeAttached();
  await page.waitForTimeout(100);
  expect(Math.abs((await top(card)) - before)).toBeLessThanOrEqual(1);
});

test('a library that answers late moves no row of a short list', async ({ context, page }) => {
  const found = { song: [0, 1, 2, 3].map(ownSong) };
  const answer = await searchBeforeTheLibrary(context, page, found, 'search-late-short', { songs: 2 });
  const row = catalogRow(page, 'Wave 1');
  const before = await top(row);
  answer();
  await expect(page.getByText('Tidal Song 0')).toBeAttached();
  await page.waitForTimeout(100);
  expect(Math.abs((await top(row)) - before)).toBeLessThanOrEqual(1);

  // The room that this took under the rows goes with the listener's own scroll.
  const main = page.getByRole('main');
  const room = () => main.evaluate((box) => box.scrollHeight);
  const taken = await room();
  await main.evaluate((box) => { box.scrollTop = 0; });
  await expect(page.getByText('Tidal Song 0')).toBeInViewport();
  await expect.poll(room).toBeLessThan(taken);
});

test('a late library leaves the list where the listener has scrolled it', async ({ context, page }) => {
  const answer = await searchBeforeTheLibrary(context, page, {}, 'search-late-scroll');
  const row = catalogRow(page, 'Wave 3');
  const before = await top(row);
  const answered = page.waitForResponse((response) => response.url().includes('search3'));
  answer();
  await answered;
  await page.waitForTimeout(100);
  await page.mouse.move(195, 400);
  await page.mouse.wheel(0, 120);
  await expect.poll(() => top(row)).toBeLessThan(before - 100);
  const scrolled = await top(row);
  // Anything that changes in the list afterwards.
  await page.evaluate(async () => {
    document.querySelector('[role=tabpanel][id^=search-]')!.append(document.createElement('i'));
    await new Promise(requestAnimationFrame);
  });
  expect(await top(row)).toBe(scrolled);
});

test('the library shows artists, tracks and albums in the order of the catalog', async ({ context, page }) => {
  await answerLibrary(page, {
    artist: [{ id: 'a', name: 'Tidal Glass', albumCount: 1 }],
    album: [{ id: 'l', name: 'Tidal Garden', artist: 'Mira Vale', artistId: 'm', songCount: 9 }],
    song: [ownSong(0)],
  });
  await answerCatalog(page, { tracks: [song('Wave')], albums: [record('Driftwood Codes')] });
  await freshSession(context, page, 'search-order');
  await performSearch(page, 'tidal', 'ALL');
  await expect(page.getByText('Tidal Song 0')).toBeVisible();
  const headings = page.getByRole('tabpanel').getByRole('heading');
  await expect(headings.filter({ hasText: /^(Artists|Tracks|Albums)$/ })).toHaveText([
    'Artists', 'Tracks', 'Albums', 'Tracks', 'Albums',
  ]);
});

test('Enter and Space on a row open it or download once, whichever has the focus', async ({ context, page }) => {
  await answerCatalog(page, { tracks: [song('Tidal Memory')] });
  await page.route('**/api/acquire-and-play', (route) =>
    route.fulfill({
      json: { request_id: 'r', status: { kind: 'started', batch_id: 'b', job_id: 'j', backend_ids: ['slskd'] } },
    }));
  await freshSession(context, page, 'search-keys');
  const asked = countDownloads(page);
  await performSearch(page, 'tidal', 'ALL');
  const row = catalogRow(page, 'Tidal Memory');
  const title = row.getByRole('button', { name: 'Tidal Memory', exact: true });
  for (const key of ['Enter', 'Space']) {
    await title.focus();
    await page.keyboard.press(key);
    await expect(page.getByRole('heading', { name: 'Driftwood Codes', exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Back to results' }).press(key);
    await expect(title).toBeFocused();
  }
  expect(asked).toEqual([]);
  await row.getByRole('button', { name: 'Download and play Tidal Memory' }).focus();
  await page.keyboard.press('Space');
  await page.keyboard.press('Enter');
  await expect(isComing(row)).toBeFocused();
  expect(asked).toEqual(['/api/acquire-and-play']);
});

/** Where the head and the tabs stand. */
async function placesOf(page: Page) {
  const field = page.locator('#search-query');
  const others = page.getByRole('radio').or(page.getByRole('tab'));
  return Promise.all([field, ...(await others.all())].map((part: Locator) => part.boundingBox()));
}

for (const width of [320, 390, 1280]) {
  test(`nothing in the head and the tabs moves at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 844 });
    await freshSession(context, page, `search-still-${width}`);
    await openSoulseekSearch(page);
    const field = page.locator('#search-query');
    const before = await placesOf(page);
    let answer = () => {};
    const held = new Promise<void>((resolve) => {
      answer = resolve;
    });
    await page.route('**/api/metadata/search/unified', async (route) => {
      await held;
      await route.continue();
    });

    await field.fill('Blue oyster the reaper');
    await expect(page.getByText('Searching…', { exact: true })).toBeVisible();
    expect(await placesOf(page)).toEqual(before);
    answer();
    const row = catalogRow(page, 'The Reaper');
    await expect(row).toBeVisible({ timeout: RESULT_TIMEOUT });
    expect(await placesOf(page)).toEqual(before);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);

    // Field, tabs, headings and rows share the margins of the page.
    const cover = await row.locator('button').first().boundingBox();
    const heading = await page.getByRole('heading', { name: 'Catalog', exact: true }).boundingBox();
    expect(Math.abs(cover!.x - heading!.x)).toBeLessThan(1);

    await page.getByRole('button', { name: 'Clear search' }).click();
    await expect(field).toHaveValue('');
    await expect(field).toBeFocused();
    expect(await placesOf(page)).toEqual(before);
  });
}

test('a link with words fills the field, and Back leads to what was found', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-link');
  await page.goto('/search?q=Blue%20oyster');
  const field = page.locator('#search-query');
  await expect(field).toHaveValue('Blue oyster');
  await page.getByRole('tab', { name: 'Albums', exact: true }).click();
  const row = catalogRow(page, 'Agents of Fortune');
  await row.getByRole('button', { name: 'Agents of Fortune', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Agents of Fortune', exact: true })).toBeVisible();
  await expect(field).toHaveValue('Blue oyster');
  await page.getByRole('button', { name: 'Back to results' }).click();
  await expect(row).toBeVisible();
  await expect(page.getByRole('tab', { name: 'Albums', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );
});

test('Music and Sources are one choice, by keyboard too', async ({ context, page }) => {
  await freshSession(context, page, 'search-in');
  await openSoulseekSearch(page);
  const choice = (name: string) => page.getByRole('radio', { name, exact: true });
  const [music, sources] = [choice('Music'), choice('Sources')] as const;
  await expect(music).toBeChecked();
  await expect(page.getByRole('button', { name: /^Direct search/ })).toHaveCount(0);
  await page.locator('#search-query').focus();
  await page.keyboard.press('Tab');
  await expect(music).toBeFocused();
  for (const [key, chosen] of [['ArrowRight', sources], ['ArrowLeft', music], ['End', sources], ['Home', music]] as const) {
    await page.keyboard.press(key);
    await expect(chosen).toBeFocused();
    await expect(chosen).toBeChecked();
  }
  await page.keyboard.press('Tab');
  await expect(page.getByRole('tab', { name: 'All', exact: true })).toBeFocused();
});

test('the shortcut for Search opens it with the field ready for the next letters', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-key');
  await page.goto('/activity');
  await expect(page.getByRole('heading', { name: 'Activity', exact: true }).first()).toBeVisible();
  const field = page.locator('#search-query');
  await page.keyboard.press('/');
  await expect(field).toBeFocused();
  await page.keyboard.type('Blue oyster');
  await expect(field).toHaveValue('Blue oyster');
});

test('without a folder nothing downloads until one was chosen in Settings', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'search-folder');
  let folder: 'fails' | 'none' | 'chosen' = 'fails';
  await page.route('**/api/folder', async (route) => {
    if (folder === 'chosen') {
      await route.continue();
    } else {
      await route.fulfill(folder === 'none' ? { json: null } : { status: 503, body: '' });
    }
  });
  const asked = countDownloads(page);
  await performSearch(page, 'Blue oyster the reaper', 'TRACK');
  const catalog = catalogSection(page);
  const again = catalog.getByRole('button', { name: 'Try Again' });
  await expect(again).toBeVisible();
  const cloud = catalogRow(page, 'The Reaper').getByRole('button', { name: /^Download and play / });
  const place = await cloud.boundingBox();
  await cloud.click({ force: true });

  folder = 'none';
  await again.click();
  const settings = catalog.getByRole('button', { name: 'Open Settings' });
  await expect(settings).toHaveCount(1);
  await cloud.click({ force: true });
  expect(asked).toEqual([]);
  await settings.click();
  await expect(page.getByRole('tab', { name: 'My Library', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );

  folder = 'chosen';
  await page.goBack();
  await expect(catalog.getByText('Download & play')).toBeVisible({ timeout: RESULT_TIMEOUT });
  await expect(cloud).not.toHaveAttribute('aria-disabled', 'true');
  expect(await cloud.boundingBox()).toEqual(place);
});

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

  test('the dots of the header lead everywhere the buttons did', async ({ context, page }) => {
    await freshSession(context, page, 'search-dots');
    await openSoulseekSearch(page);
    const dots = page.getByRole('banner').getByRole('button', { name: /^More/ });
    await dots.tap();
    for (const name of [
      'Search MusicBrainz',
      'Transfers',
      'Notifications',
      'Command Palette',
      'Settings',
    ]) {
      await expect(page.getByRole('menuitem', { name: new RegExp(`^${name}`) })).toBeVisible();
    }
    // Nothing is written yet.
    await expect(page.getByRole('menuitem', { name: 'Search MusicBrainz' })).toBeDisabled();
    await page.getByRole('menuitem', { name: /^Transfers/ }).tap();
    const drawer = page.getByTestId('downloads-drawer-panel');
    await expect(drawer.getByRole('heading', { name: 'Transfers', exact: true })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(dots).toBeFocused();
  });
});
