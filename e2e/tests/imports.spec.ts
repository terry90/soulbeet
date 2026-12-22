// The import queue end to end: one import at a time per library with
// waiting rows, repeat clicks that join the running download, a skipped
// import kept for a Retry, an import with a match picked from what beets
// found, a typed MusicBrainz link or the file's own tags, and a MusicBrainz
// outage reported as a failure.
// These tests script the MusicBrainz stub and reset the stubs, so the project
// runs serially after everything else. Each test downloads releases no other
// spec touches: the app's transfer registry outlives a stub reset.

import type { BrowserContext, Locator, Page } from '@playwright/test';
import { expect, test } from '@playwright/test';
import { basename } from 'node:path';
import {
  disableBackgroundDownloads,
  downloadTrackRow,
  expectTransferState,
  freshSession,
  loginViaApi,
  openDownloadsPanel,
  performSearch,
  transferRow,
  uniqueUser,
} from '../helpers/app.js';
import { mbRequests, resetStubs, setMbMode, stubState } from '../helpers/control.js';
import { downloadsDirOnHost, navidromeEnabled } from '../helpers/env.js';
import { createNavidromeUser, subsonicAs } from '../helpers/navidrome.js';
import {
  expectFileAppears,
  importedAlbumTrackPath,
  importedTrackPath,
  libraryItems,
  listFilesRecursive,
} from '../helpers/files.js';
import { shot } from '../helpers/shots.js';
import { weakTitle } from '../stubs/src/mb-server.js';
import {
  ashLullaby,
  bellwether,
  cinderPsalm,
  cinderPsalmChoir,
  copperSeason,
  ferryLights,
  findPeer,
  quietRelay,
  saltRoads,
  thimbleHymn,
  tinMoons,
  vesperBells,
  type FixtureRelease,
  type PeerShare,
} from '../fixtures/dataset.js';

test.describe.configure({ timeout: 240_000 });

test.afterEach(async () => {
  await resetStubs();
});

/** The release's files on collector_01, the source auto-select picks. */
function sharesOf(release: FixtureRelease): PeerShare[] {
  const mbids = new Set(release.tracks.map((track) => track.mbid));
  return (findPeer('collector_01')?.shares ?? []).filter((share) =>
    mbids.has(share.recordingMbid),
  );
}

/**
 * The Download button of the search result titled exactly `title`: "Cinder
 * Psalm" is also part of the MB-only "Cinder Psalm (Choir Version)", which no
 * peer shares.
 */
function downloadButton(page: Page, title: string) {
  return page
    .locator('li')
    .filter({ has: page.getByText(title, { exact: true }) })
    .getByRole('button', { name: 'Download' });
}

function trackRow(page: Page, title: string) {
  return page
    .locator('li')
    .filter({ has: page.getByText(title, { exact: true }) })
    .first();
}

function drawer(page: Page) {
  return page.getByTestId('downloads-drawer-panel');
}

async function expectAllInLibrary(page: Page, release: FixtureRelease, folderName: string) {
  for (const share of sharesOf(release)) {
    await expectTransferState(page, share.remotePath, 'In Library', 180_000);
  }
  for (const track of release.tracks) {
    await expectFileAppears(
      importedAlbumTrackPath(
        folderName,
        release.artist,
        release.title,
        track.position,
        track.title,
        'flac',
      ),
      30_000,
    );
  }
}

/**
 * Downloads the single's track with MusicBrainz weak for beets and waits for
 * its row to end Needs Match with "No close match". MusicBrainz stays weak, so a
 * later import can only go through by the choice the test makes.
 */
async function skippedRow(
  context: BrowserContext,
  page: Page,
  release: FixtureRelease,
  folderName: string,
) {
  await setMbMode('weak');
  const { folder } = await freshSession(context, page, folderName);

  await performSearch(page, release.title, 'TRACK');
  await downloadTrackRow(trackRow(page, release.tracks[0]!.title));
  await openDownloadsPanel(page);

  const [share] = sharesOf(release);
  const row = transferRow(page, share!.remotePath);
  await expect(row.getByText('Needs Match', { exact: true })).toBeVisible({ timeout: 120_000 });
  await expect(row.getByText(/^No close match/)).toBeVisible();
  return { folder, row };
}

const moreActions = (row: Locator) => row.getByRole('button', { name: 'More actions', exact: true });
const suggestions = (row: Locator) => row.getByRole('radiogroup', { name: 'Suggested matches' });

async function expectImportActions(row: Locator, offered: boolean) {
  const count = offered ? 1 : 0;
  await expect(row.getByRole('button', { name: /^(Show|Hide) matches/ })).toHaveCount(count);
  await expect(moreActions(row)).toHaveCount(count);
  for (const name of ['Retry import', 'Import as-is', 'Discard downloaded files…']) {
    await expect(row.getByRole('button', { name, exact: true })).toHaveCount(0);
  }
}

/** The paths beets asked MusicBrainz for after the first `from`. */
async function mbPathsSince(from: number): Promise<string[]> {
  return (await mbRequests()).slice(from);
}

test('every row of an album batch ends at In Library', async ({ context, page }) => {
  const { folder } = await freshSession(context, page, 'imports-album');

  await performSearch(page, copperSeason.title, 'ALBUM');
  await downloadButton(page, copperSeason.title).click();
  await openDownloadsPanel(page);

  await expectAllInLibrary(page, copperSeason, folder.name);
});

test('two albums to one library show Waiting then In Library', async ({ context, page }) => {
  // Every beets lookup takes 6 s (under beets' 10 s HTTP timeout, so each 2-call
  // album import holds the library for ~12 s). Searching the shared artist lets
  // us start both album downloads back-to-back so the second queues behind the
  // first in Waiting instead of arriving after it finished.
  await setMbMode('normal', 6000);
  const { folder } = await freshSession(context, page, 'imports-wait');

  await performSearch(page, ferryLights.artist, 'ALBUM');
  await downloadButton(page, ferryLights.title).click();
  await downloadButton(page, saltRoads.title).click();
  await openDownloadsPanel(page);

  const waiting = drawer(page)
    .locator('[data-testid="download-album-card"], div.group')
    .filter({ hasText: 'Waiting for library (1 ahead)' })
    .filter({ has: page.getByText('Waiting', { exact: true }) });
  await expect(waiting.first()).toBeVisible({ timeout: 120_000 });

  await expectAllInLibrary(page, ferryLights, folder.name);
  await expectAllInLibrary(page, saltRoads, folder.name);
});

test('rapid re-clicks give one transfer and no tick copies', async ({ context, page }) => {
  const { folder } = await freshSession(context, page, 'imports-reclick');

  await performSearch(page, tinMoons.title, 'ALBUM');
  let requests = 0;
  page.on('request', (request) => {
    if (request.method() === 'POST' && request.url().endsWith('/api/auto-download')) {
      requests++;
    }
  });
  // The icon disables itself once it re-renders, so a user's fast clicks are
  // dispatched in one go: each reaches the handler and sends a request.
  await downloadButton(page, tinMoons.title).evaluate((button: HTMLElement) => {
    button.click();
    button.click();
    button.click();
  });
  await expect.poll(() => requests).toBe(3);
  await openDownloadsPanel(page);
  await expectAllInLibrary(page, tinMoons, folder.name);

  // slskd itself refuses a second enqueue of an unfinished file, so one
  // transfer per file alone would not show the app joined the repeats: it
  // must never have asked slskd twice.
  const { rejections, transfers } = await stubState();
  expect(rejections).toEqual({ alreadyInProgress: 0, throttled: 0 });
  for (const share of sharesOf(tinMoons)) {
    expect(
      transfers.filter((t) => t.filename === share.remotePath),
      share.remotePath,
    ).toHaveLength(1);
  }
  const tickCopies = listFilesRecursive(downloadsDirOnHost).filter((path) =>
    /_\d{18}\./.test(basename(path)),
  );
  expect(tickCopies).toEqual([]);
});

test('a skipped row shows the reason, the kept folder and the beets output', async ({
  context,
  page,
}) => {
  const { folder, row } = await skippedRow(context, page, vesperBells, 'imports-skip');
  // Kept folder path and raw importer output live behind the Technical details disclosure.
  await moreActions(row).focus();
  await page.keyboard.press('Enter');
  await expect(moreActions(row)).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Escape');
  await expect(moreActions(row)).toHaveAttribute('aria-expanded', 'false');
  await expect(moreActions(row)).toBeFocused();
  await moreActions(row).click();
  await row.locator('summary', { hasText: 'Technical details' }).click();
  // A track search names its batch folder after the track.
  await expect(row.getByText(/^Kept in .*Vesper Bells \[[0-9a-z]{8}\]/)).toBeVisible();
  await expect(row.locator('pre')).not.toBeEmpty();

  // It is no history, and an older app that clears it all the same leaves it to be retried.
  const clearHistory = drawer(page).getByRole('button', { name: /^Clear history/ });
  await expect(clearHistory).toHaveCount(0);
  const [share] = sharesOf(vesperBells);
  const forget = await context.request.post('/api/downloads/forget-retries', {
    data: { items: [share!.remotePath] },
  });
  expect(forget.ok()).toBeTruthy();

  await setMbMode('normal');
  await row.getByRole('button', { name: 'Retry import' }).click();
  await expect(row.getByText('In Library', { exact: true })).toBeVisible({ timeout: 120_000 });
  const imported = importedTrackPath(
    folder.name,
    vesperBells.artist,
    vesperBells.title,
    vesperBells.tracks[0]!.title,
    'flac',
  );
  await expectFileAppears(imported, 30_000);

  await clearHistory.click();
  await expect(row).toHaveCount(0);
  await expect(clearHistory).toHaveCount(0);
  await expectFileAppears(imported, 1_000);
});

test('a skipped row imports with the match picked from what beets found', async ({
  context,
  page,
}) => {
  const { folder, row } = await skippedRow(context, page, cinderPsalm, 'imports-pick');
  await expect(row.getByText('No close match (2 candidates)', { exact: true })).toBeVisible();
  await expectImportActions(row, true);
  await shot(row, '01-skipped-row');

  await row.getByRole('button', { name: 'Show matches' }).click();
  await expect(row.getByRole('button', { name: 'Hide matches (2)' })).toBeVisible();
  await expect(suggestions(row).getByRole('radio')).toHaveCount(2);
  await expect(row.getByRole('textbox')).toHaveCount(0);
  const submit = row.getByRole('button', { name: 'Import with this match' });
  await expect(submit).toBeDisabled();
  const own = weakTitle(cinderPsalm.tracks[0]!.title);
  await expect(row.getByRole('radio', { name: own })).toBeVisible();
  // The other match, a weaker fit than the file's own recording.
  const picked = cinderPsalmChoir.tracks[0]!;
  const pickedTitle = weakTitle(picked.title);
  await suggestions(row).getByText(own, { exact: true }).click();
  await page.keyboard.press('ArrowDown');
  const selected = suggestions(row).getByRole('radio', { name: pickedTitle });
  await expect(selected).toBeChecked();
  await expect(submit).toBeEnabled();

  // Switching methods keeps drafts separate. The hidden link must never override the pick.
  await row.getByText('MusicBrainz', { exact: true }).click();
  await expect(submit).toBeDisabled();
  await row.getByRole('textbox').fill(cinderPsalm.tracks[0]!.mbid);
  await row.getByText('Edit tags', { exact: true }).click();
  const artist = row.getByRole('textbox', { name: 'Artist (required)', exact: true });
  await artist.fill('Temporary artist');
  await row.getByText('MusicBrainz', { exact: true }).click();
  await expect(row.getByRole('textbox')).toHaveValue(cinderPsalm.tracks[0]!.mbid);
  await row.getByText('Edit tags', { exact: true }).click();
  await expect(artist).toHaveValue('Temporary artist');
  await row.getByText('Matches', { exact: true }).click();
  await expect(selected).toBeChecked();
  await expect(row.getByRole('textbox')).toHaveCount(0);
  await shot(row, '02-picker-open');

  // The picker fits a phone without scrolling sideways, and so do the
  // drawer's list and the page.
  await page.setViewportSize({ width: 412, height: 839 });
  await expect.poll(() => row.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  const list = drawer(page).locator(':scope > div.overflow-y-auto');
  await expect.poll(() => list.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  await expect
    .poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth))
    .toBeLessThanOrEqual(0);
  const box = await row.boundingBox();
  expect(box!.x + box!.width).toBeLessThanOrEqual(412);
  await shot(drawer(page), '03-picker-phone');
  await page.setViewportSize({ width: 1280, height: 720 });

  const asked = (await mbRequests()).length;
  await row.getByRole('button', { name: 'Import with this match' }).click();
  await expect(row.getByText('In Library', { exact: true })).toBeVisible({ timeout: 120_000 });
  await expectImportActions(row, false);
  await shot(row, '04-picked-row');

  await expectFileAppears(
    importedTrackPath(folder.name, cinderPsalm.artist, cinderPsalm.title, pickedTitle, 'flac'),
    30_000,
  );
  expect(libraryItems(folder.name)).toEqual([{ title: pickedTitle, mbTrackId: picked.mbid }]);
  // beets looked up the picked recording and nothing else.
  expect(await mbPathsSince(asked)).toEqual([`/ws/2/recording/${picked.mbid}`]);
});

test('a skipped row imports as-is with its own tags, without asking MusicBrainz', async ({
  context,
  page,
}) => {
  const { folder, row } = await skippedRow(context, page, ashLullaby, 'imports-asis');
  const track = ashLullaby.tracks[0]!;

  const asked = (await mbRequests()).length;
  await moreActions(row).click();
  await row.getByRole('button', { name: 'Import as-is' }).click();
  await expect(row.getByText('In Library', { exact: true })).toBeVisible({ timeout: 120_000 });
  await expect(row.getByText('Imported as-is (untagged)', { exact: true })).toBeVisible();
  await expectImportActions(row, false);
  await shot(row, '05-as-is-row');

  await expectFileAppears(
    importedTrackPath(folder.name, ashLullaby.artist, ashLullaby.title, track.title, 'flac'),
    30_000,
  );
  expect(libraryItems(folder.name)).toEqual([{ title: track.title, mbTrackId: '' }]);
  expect(await mbPathsSince(asked)).toEqual([]);
  // beets moved the file in, so nothing of it is left in the downloads.
  const left = listFilesRecursive(downloadsDirOnHost).filter((path) =>
    basename(path).includes(track.title),
  );
  expect(left).toEqual([]);
});

test('a typed MusicBrainz recording link imports with it, and a release link is refused', async ({
  context,
  page,
}) => {
  const { folder, row } = await skippedRow(context, page, thimbleHymn, 'imports-link');
  await row.getByRole('button', { name: 'Show matches' }).click();
  // beets did not find the recording the link names.
  const linked = bellwether.tracks[0]!;
  const linkedTitle = weakTitle(linked.title);
  await expect(suggestions(row).getByRole('radio')).toHaveCount(1);
  await expect(row.getByRole('radio', { name: linkedTitle })).toHaveCount(0);

  await row.getByText('MusicBrainz', { exact: true }).click();
  const field = row.getByRole('textbox', { name: 'MusicBrainz recording link or ID' });
  const importButton = row.getByRole('button', { name: 'Import with this match' });
  const asked = (await mbRequests()).length;
  await field.fill(`https://musicbrainz.org/release/${thimbleHymn.releaseMbid}`);
  await importButton.click();
  // The refusal shows in the picker, and the skip reason stays.
  await expect(row.getByRole('status')).toHaveText(
    'Track imports need a MusicBrainz recording, not a release',
  );
  await expect(row.getByText(/^No close match/)).toBeVisible();
  await expect(row.getByText('Needs Match', { exact: true })).toBeVisible();
  expect(await mbPathsSince(asked)).toEqual([]);

  // The refusal leaves the picker as it was, to correct the link.
  await field.fill(`https://musicbrainz.org/recording/${linked.mbid}`);
  await importButton.click();
  await expect(row.getByText('In Library', { exact: true })).toBeVisible({ timeout: 120_000 });
  await expectFileAppears(
    importedTrackPath(folder.name, thimbleHymn.artist, thimbleHymn.title, linkedTitle, 'flac'),
    30_000,
  );
  expect(libraryItems(folder.name)).toEqual([{ title: linkedTitle, mbTrackId: linked.mbid }]);
});

test('playlist decisions use the kept download even without the Transfers socket', async ({
  context,
  page,
}) => {
  test.skip(!navidromeEnabled, 'requires Navidrome to create a playlist');
  const user = uniqueUser('decisions');
  await createNavidromeUser(user);
  await loginViaApi(context, user);
  await disableBackgroundDownloads(context);
  await setMbMode('weak');
  await page.routeWebSocket('**/api/downloads/updates**', (socket) => socket.close());
  const tracks = [cinderPsalm, ashLullaby].map(({ title, artist }) => ({
    artist, title, album: title, duration_s: 30,
  }));
  const committed = await context.request.post('/api/playlists/import/commit', {
    data: { req: { target: { kind: 'create', name: 'Choir singles' }, tracks } },
  });
  expect(committed.ok()).toBeTruthy();
  const result = await committed.json();
  expect(result.queued_for_download).toBe(2);

  const choices: string[] = [];
  const decisions: string[] = [];
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname;
    if (path === '/api/playlists/import/jobs/choices') choices.push(request.postDataJSON().job_id);
    if (path === '/api/playlists/import/jobs/decide') decisions.push(request.postDataJSON().job_id);
  });
  await page.goto('/');
  await page.getByRole('link', { name: /^Activity/ }).click();
  await page.getByRole('tab', { name: /^Imports/ }).click();
  const imports = page.getByRole('tabpanel');
  const importRow = (title: string) => imports.getByRole('group', { name: title, exact: true });
  // Earlier transfer failures can require a source choice across accounts, even after resetStubs.
  for (const { title } of tracks) {
    const row = importRow(title);
    const source = row.getByRole('button', { name: 'collector_01 FLAC', exact: true });
    const decision = row.getByText('Needs decision', { exact: true });
    await expect(source.or(decision)).toBeVisible({ timeout: 120_000 });
    if (await source.isVisible()) await source.click();
  }
  await expect(imports.getByText('Needs decision', { exact: true })).toHaveCount(2, { timeout: 120_000 });
  await expect(imports.getByRole('button', { name: 'Show matches', exact: true })).toHaveCount(2);
  await expect(imports.getByRole('button', { name: 'Import as-is', exact: true })).toHaveCount(0);
  expect(choices).toEqual([]);
  const jobs: { title: string; job_id: string }[] =
    await (await context.request.get('/api/playlists/import/jobs')).json();
  // Dismissing the first row moves the open picker to the top of the list.
  expect(jobs).toHaveLength(2);
  const first = jobs[0]!;
  const second = jobs[1]!;
  const pick = importRow(second.title);
  const skip = importRow(first.title);
  const release = second.title === cinderPsalm.title ? cinderPsalm : ashLullaby;
  const title = weakTitle(release.tracks[0]!.title);
  await expect(pick.getByText('No close match', { exact: false })).toBeVisible();
  await pick.getByRole('button', { name: 'Show matches' }).click();
  await suggestions(pick).getByText(title, { exact: true }).click();
  await expect(suggestions(pick).getByRole('radio', { name: title })).toBeChecked();
  await moreActions(pick).click();
  await expect(suggestions(pick)).toHaveCount(0);
  await moreActions(pick).click();
  await expect(suggestions(pick).getByRole('radio', { name: title })).toBeChecked();
  expect(choices).toEqual([second.job_id]);
  await moreActions(skip).click();
  const discard = skip.getByRole('button', { name: 'Discard downloaded files…' });
  await discard.focus();
  await page.keyboard.press('Escape');
  await expect(moreActions(skip)).toBeFocused();
  await expect(discard).toHaveCount(0);
  const discarded = first.title === cinderPsalm.title ? cinderPsalm : ashLullaby;
  const keptFiles = () =>
    listFilesRecursive(downloadsDirOnHost)
      .map((path) => basename(path))
      .filter((name) => name.includes(discarded.tracks[0]!.title));
  const kept = keptFiles();
  expect(kept).toHaveLength(1);
  await moreActions(skip).click();
  await discard.click();
  const review = page.getByRole('dialog');
  await expect(review.getByRole('listitem')).toHaveText(kept);
  await expect(review.getByRole('button', { name: 'Keep files' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(review).toHaveCount(0);
  await expect(discard).toBeFocused();
  expect(keptFiles()).toEqual(kept);
  await discard.click();
  await review.getByRole('button', { name: 'Delete 1 file' }).click();
  await expect(skip.getByText('Dismissed')).toBeVisible();
  await expect(discard).toHaveCount(0);
  expect(keptFiles()).toEqual([]);
  await expect(imports.getByRole('group').first()).toHaveAccessibleName(second.title);
  await expect(suggestions(pick).getByRole('radio', { name: title })).toBeChecked();
  await pick.getByRole('button', { name: 'Import with this match' }).click();
  await expect(pick.getByText('Imported', { exact: true })).toBeVisible({ timeout: 90_000 });
  expect(decisions).toEqual([second.job_id]);
  expect(choices).toHaveLength(1);
  await expect.poll(async () => {
    const response = await subsonicAs(user, 'getPlaylist', { id: result.playlist_id });
    const playlist = response.playlist as { entry?: { title: string }[] };
    return playlist.entry?.map((song) => song.title);
  }, { timeout: 60_000 }).toEqual([title]);

  const { transfers, rejections } = await stubState();
  expect(rejections).toEqual({ alreadyInProgress: 0, throttled: 0 });
  for (const share of [...sharesOf(cinderPsalm), ...sharesOf(ashLullaby)]) {
    expect(transfers.filter((t) => t.filename === share.remotePath)).toHaveLength(1);
  }
});

test('a lookup outage is reported as a failure, not a skip', async ({ context, page }) => {
  // beets retries a 503 for about 30 s before it gives up on the lookup.
  await setMbMode('unavailable');
  await freshSession(context, page, 'imports-outage');

  await performSearch(page, quietRelay.title, 'TRACK');
  await downloadTrackRow(trackRow(page, quietRelay.title));
  await openDownloadsPanel(page);

  const [share] = sharesOf(quietRelay);
  const row = transferRow(page, share!.remotePath);
  await expect(row.getByText('Failed', { exact: true })).toBeVisible({ timeout: 150_000 });
  await expect(row.getByText(/^Lookup failed in MusicBrainz/)).toBeVisible();
});
