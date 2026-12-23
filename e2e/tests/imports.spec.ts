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
import { basename, dirname, relative } from 'node:path';
import {
  detail,
  disableBackgroundDownloads,
  downloadsPanel,
  downloadTrackRow,
  expectImported,
  freshSession,
  loginViaApi,
  openDownloadsPanel,
  openRowDetails,
  performSearch,
  pickRowAction,
  transferRow,
  uniqueUser,
} from '../helpers/app.js';
import { mbRequests, removeStubDownloads, resetStubs, setMbMode, stubState } from '../helpers/control.js';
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
    .getByRole('button', { name: 'Download', exact: true });
}

function trackRow(page: Page, title: string) {
  return page
    .locator('li')
    .filter({ has: page.getByText(title, { exact: true }) })
    .first();
}

async function expectAllInLibrary(page: Page, release: FixtureRelease, folderName: string) {
  for (const share of sharesOf(release)) {
    await expectImported(page, share.remotePath, 180_000);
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
 * its row to need a match, with "No close match" as the reason. MusicBrainz stays weak, so a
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
  const waiting = transferRow(page, share!.remotePath, 'needs-match');
  await expect(waiting).toBeVisible({ timeout: 120_000 });
  const details = await openRowDetails(waiting);
  await expect(detail(details, /^Could not be added to your library.*No close match/)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(details).toHaveCount(0);
  return { folder, row: transferRow(page, share!.remotePath) };
}

/** The copies of the release's first song in the downloads, which every account shares. */
function downloadedCopies(release: FixtureRelease): string[] {
  return listFilesRecursive(downloadsDirOnHost)
    .filter((path) => basename(path).includes(release.tracks[0]!.title))
    .sort();
}

const moreActions = (row: Locator) => row.getByRole('button', { name: /^Actions for / });
const saysImported = (row: Locator) => row.getByText('Imported', { exact: true });
const importSelected = (row: Locator) => row.getByRole('button', { name: 'Import selected song' });
/** Hide matches and Choose match stand in one place, where a second press right away does not count. */
const hideMatches = async (row: Locator) => {
  await row.page().waitForTimeout(600);
  await row.getByRole('button', { name: 'Hide matches' }).click();
  await row.page().waitForTimeout(600);
};
const suggestions = (row: Locator) => row.getByRole('radiogroup', { name: 'Choose match' });

async function expectImportActions(row: Locator, offered: boolean) {
  const count = offered ? 1 : 0;
  await expect(row.getByRole('button', { name: /^(Choose match|Hide matches)$/ })).toHaveCount(count);
  await expect(moreActions(row)).toHaveCount(count);
  if (!offered) return;
  await moreActions(row).click();
  await expect(row.getByRole('menuitem')).toHaveText([
    /^Try matching again/,
    /^Import with current tags/,
    'Details',
    /^Discard downloaded files…/,
  ]);
  await row.page().keyboard.press('Escape');
  await expect(row.getByRole('menuitem')).toHaveCount(0);
}

/** The paths beets asked MusicBrainz for after the first `from`. */
async function mbPathsSince(from: number): Promise<string[]> {
  return (await mbRequests()).slice(from);
}

test('every song of an album ends in the library', async ({ context, page }) => {
  const { folder } = await freshSession(context, page, 'imports-album');

  await performSearch(page, copperSeason.title, 'ALBUM');
  await downloadButton(page, copperSeason.title).click();
  await openDownloadsPanel(page);

  await expectAllInLibrary(page, copperSeason, folder.name);
});

test('two albums to one library wait for each other and end in it', async ({ context, page }) => {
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

  const waiting = downloadsPanel(page)
    .getByTestId('transfers-in-progress')
    .getByTestId('transfer-row')
    .filter({ hasText: 'Waiting for library (1 ahead)' });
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
  await moreActions(row).focus();
  await page.keyboard.press('Enter');
  await expect(moreActions(row)).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Escape');
  await expect(moreActions(row)).toHaveAttribute('aria-expanded', 'false');
  await expect(moreActions(row)).toBeFocused();
  const details = await openRowDetails(row);
  // A track search names its batch folder after the track.
  await expect(detail(details, /Vesper Bells \[[0-9a-z]{8}\]/)).toBeVisible();
  await expect(details.locator('pre')).not.toBeEmpty();
  await details.getByRole('button', { name: 'Close' }).last().click();
  await expect(moreActions(row)).toBeFocused();

  // It is no history, and an older app that clears it all the same leaves it to be retried.
  const clearHistory = downloadsPanel(page).getByRole('button', { name: 'Clear history' });
  await expect(clearHistory).toHaveCount(0);
  const [share] = sharesOf(vesperBells);
  const forget = await context.request.post('/api/downloads/forget-retries', {
    data: { items: [share!.remotePath] },
  });
  expect(forget.ok()).toBeTruthy();

  await setMbMode('normal');
  await pickRowAction(row, 'Try matching again');
  await expect(saysImported(row)).toBeVisible({ timeout: 120_000 });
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
  await expectImportActions(row, true);
  await shot(row, '01-skipped-row');

  await row.getByRole('button', { name: 'Choose match' }).click();
  await expect(row.getByRole('button', { name: 'Hide matches' })).toBeVisible();
  await expect(suggestions(row).getByRole('radio')).toHaveCount(2);
  await expect(row.getByRole('textbox')).toHaveCount(0);
  const submit = importSelected(row);
  await expect(submit).toHaveAttribute('aria-disabled', 'true');
  const own = weakTitle(cinderPsalm.tracks[0]!.title);
  await expect(row.getByRole('radio', { name: own })).toBeVisible();
  // The other match, a weaker fit than the file's own recording.
  const picked = cinderPsalmChoir.tracks[0]!;
  const pickedTitle = weakTitle(picked.title);
  await suggestions(row).getByText(own, { exact: true }).click();
  await page.keyboard.press('ArrowDown');
  const selected = suggestions(row).getByRole('radio', { name: pickedTitle });
  await expect(selected).toBeChecked();
  await expect(submit).toHaveAttribute('aria-disabled', 'false');

  // What is typed in the other ways stays, and never overrides the pick.
  await row.getByRole('button', { name: 'Other ways to import' }).click();
  const link = row.getByRole('button', { name: /^Use a MusicBrainz link/ });
  const tags = row.getByRole('button', { name: /^Edit tags/ });
  await link.click();
  await row.getByRole('textbox').fill(cinderPsalm.tracks[0]!.mbid);
  await tags.click();
  const artist = row.getByRole('textbox', { name: 'Artist (required)', exact: true });
  await artist.fill('Temporary artist');
  await link.click();
  await expect(row.getByRole('textbox')).toHaveValue(cinderPsalm.tracks[0]!.mbid);
  await tags.click();
  await expect(artist).toHaveValue('Temporary artist');
  await tags.click();
  await expect(row.getByRole('textbox')).toHaveCount(0);
  await expect(selected).toBeChecked();

  // The choice is a match, not a place in the list.
  const answerWith = (change: (found: { candidates: { title: string }[] }) => void) =>
    page.route('**/api/downloads/import-choices', async (route) => {
      const response = await route.fetch();
      const found = await response.json();
      change(found);
      await route.fulfill({ response, json: found });
    });
  const reopen = async () => {
    await hideMatches(row);
    await row.getByRole('button', { name: 'Choose match' }).click();
    await expect(suggestions(row)).toBeVisible();
  };
  await answerWith((found) => found.candidates.reverse());
  await reopen();
  await expect(suggestions(row).getByRole('radio').first()).toBeChecked();
  await expect(selected).toBeChecked();
  await page.unroute('**/api/downloads/import-choices');
  await answerWith((found) => {
    found.candidates = found.candidates.filter(({ title }) => title !== pickedTitle);
  });
  await reopen();
  await expect(suggestions(row).getByRole('radio', { checked: true })).toHaveCount(0);
  await expect(submit).toHaveAttribute('aria-disabled', 'true');
  await expect(row.getByText('That release does not fit. Choose another match.')).toBeVisible();
  await page.unroute('**/api/downloads/import-choices');
  await reopen();
  await suggestions(row).getByText(pickedTitle, { exact: true }).click();
  await expect(submit).toHaveAttribute('aria-disabled', 'false');
  await shot(row, '02-picker-open');

  // The picker fits a phone without scrolling sideways, and so do the
  // drawer's list and the page.
  await page.setViewportSize({ width: 412, height: 839 });
  // The touch area of the dots reaches into the margin of the card, the picker does not.
  const card = row.locator('..');
  await expect.poll(() => card.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  const list = downloadsPanel(page).locator(':scope > div.overflow-y-auto');
  await expect.poll(() => list.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  await expect
    .poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth))
    .toBeLessThanOrEqual(0);
  const box = await row.boundingBox();
  expect(box!.x + box!.width).toBeLessThanOrEqual(412);
  for (const part of [suggestions(row), submit]) {
    const at = await part.boundingBox();
    expect(at!.x).toBeGreaterThanOrEqual(box!.x);
    expect(at!.x + at!.width).toBeLessThanOrEqual(box!.x + box!.width);
  }
  await shot(downloadsPanel(page), '03-picker-phone');
  await page.setViewportSize({ width: 1280, height: 720 });

  // Matches of an import that is not the kept one any more import nothing.
  const [share] = sharesOf(cinderPsalm);
  const late = await context.request.post('/api/downloads/retry-import', {
    data: { item: share!.remotePath, choice: 'AsIs', job: 'an import before' },
  });
  expect(late.ok()).toBeFalsy();
  // Only the choice is refused, what is kept can still be imported.
  expect((await late.json()).data.ServerError.details.kept).toBe('Kept');

  const asked = (await mbRequests()).length;
  let sent = 0;
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/downloads/retry-import') sent += 1;
  });
  // A press right after the button moved does not count.
  await page.waitForTimeout(600);
  await submit.dblclick();
  await expect(saysImported(row)).toBeVisible({ timeout: 120_000 });
  expect(sent).toBe(1);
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

test('a skipped row imports with its current tags, without asking MusicBrainz', async ({
  context,
  page,
}) => {
  const others = downloadedCopies(ashLullaby);
  const { folder, row } = await skippedRow(context, page, ashLullaby, 'imports-asis');
  const track = ashLullaby.tracks[0]!;

  // An older app does not say which import it means, and the server passes over what it does not know.
  await page.route('**/api/downloads/retry-import', (route) => {
    const { item, choice } = route.request().postDataJSON();
    return route.continue({ postData: JSON.stringify({ item, choice, unknown: 'new' }) });
  });
  const asked = (await mbRequests()).length;
  await pickRowAction(row, 'Import with current tags');
  await expect(saysImported(row)).toBeVisible({ timeout: 120_000 });
  await expectImportActions(row, false);
  await shot(row, '05-as-is-row');

  await expectFileAppears(
    importedTrackPath(folder.name, ashLullaby.artist, ashLullaby.title, track.title, 'flac'),
    30_000,
  );
  expect(libraryItems(folder.name)).toEqual([{ title: track.title, mbTrackId: '' }]);
  expect(await mbPathsSince(asked)).toEqual([]);
  // beets moved the file in, so nothing of it is left in the downloads.
  expect(downloadedCopies(ashLullaby)).toEqual(others);
});

test('a typed MusicBrainz recording link imports with it, and a release link is refused', async ({
  context,
  page,
}) => {
  const { folder, row } = await skippedRow(context, page, thimbleHymn, 'imports-link');
  await row.getByRole('button', { name: 'Choose match' }).click();
  // beets did not find the recording the link names.
  const linked = bellwether.tracks[0]!;
  const linkedTitle = weakTitle(linked.title);
  await expect(suggestions(row).getByRole('radio')).toHaveCount(1);
  await expect(row.getByRole('radio', { name: linkedTitle })).toHaveCount(0);

  await row.getByRole('button', { name: 'Other ways to import' }).click();
  await row.getByRole('button', { name: /^Use a MusicBrainz link/ }).click();
  const field = row.getByRole('textbox', { name: 'MusicBrainz recording link or ID' });
  const importButton = row.getByRole('button', { name: 'Import with this link' });
  const asked = (await mbRequests()).length;
  await field.fill(`https://musicbrainz.org/release/${thimbleHymn.releaseMbid}`);
  // As long as a listener needs to read what just opened. A press before that does not count.
  await page.waitForTimeout(600);
  await importButton.click();
  // The refusal shows once, beside the button. The row still needs a match.
  await expect(row.getByRole('status').filter({ hasText: 'does not fit' })).toHaveText(
    'That link does not fit. A track needs a MusicBrainz recording, an album a release.',
  );
  await expect(row.getByRole('button', { name: 'Hide matches' })).toBeVisible();
  expect(await mbPathsSince(asked)).toEqual([]);

  // The refusal leaves the picker as it was, to correct the link.
  await expect(field).toHaveValue(`https://musicbrainz.org/release/${thimbleHymn.releaseMbid}`);
  await field.fill(`https://musicbrainz.org/recording/${linked.mbid}`);
  await page.waitForTimeout(600);
  await importButton.click();
  await expect(saysImported(row)).toBeVisible({ timeout: 120_000 });
  await expectFileAppears(
    importedTrackPath(folder.name, thimbleHymn.artist, thimbleHymn.title, linkedTitle, 'flac'),
    30_000,
  );
  expect(libraryItems(folder.name)).toEqual([{ title: linkedTitle, mbTrackId: linked.mbid }]);
});

test('a skipped row imports with the tags typed by hand', async ({ context, page }) => {
  const { folder, row } = await skippedRow(context, page, ashLullaby, 'imports-tags');
  await row.getByRole('button', { name: 'Choose match' }).click();
  await row.getByRole('button', { name: 'Other ways to import' }).click();
  await row.getByRole('button', { name: /^Edit tags/ }).click();
  const send = row.getByRole('button', { name: 'Import with these tags' });
  const title = row.getByRole('textbox', { name: 'Title (required)', exact: true });
  await title.fill('');
  await expect(send).toHaveAttribute('aria-disabled', 'true');
  await row.getByRole('textbox', { name: 'Artist (required)', exact: true }).fill('Marrow Choir');
  await title.fill('Lullaby, Typed');
  const asked = (await mbRequests()).length;
  await title.press('Enter');
  await expect(saysImported(row)).toBeVisible({ timeout: 120_000 });
  expect(libraryItems(folder.name)).toEqual([{ title: 'Lullaby, Typed', mbTrackId: '' }]);
  expect(await mbPathsSince(asked)).toEqual([]);
});

test('discarding a skipped download deletes the files it lists, once confirmed', async ({
  context,
  page,
}) => {
  const others = downloadedCopies(ashLullaby);
  const { row } = await skippedRow(context, page, ashLullaby, 'imports-discard');
  const withKept = downloadedCopies(ashLullaby);
  const kept = withKept.filter((path) => !others.includes(path)).map((path) => basename(path));
  expect(kept).toHaveLength(1);

  await pickRowAction(row, 'Discard downloaded files…');
  const review = page.getByRole('dialog', { name: 'Delete' });
  await expect(review.getByRole('listitem')).toHaveText(kept);
  await expect(review.getByRole('button', { name: 'Keep files' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(review).toHaveCount(0);
  await expect(moreActions(row)).toBeFocused();
  expect(downloadedCopies(ashLullaby)).toEqual(withKept);

  await pickRowAction(row, 'Discard downloaded files…');
  const confirm = review.getByRole('button', { name: 'Delete 1 file' });
  await expect(confirm).toBeVisible();
  // A press this soon after the one on the entry counts as its second half.
  await page.waitForTimeout(600);
  await confirm.click();
  await expect(review).toHaveCount(0);
  await expect(row).toHaveCount(0);
  // The copies kept for other accounts stay.
  expect(downloadedCopies(ashLullaby)).toEqual(others);
});

test('a skipped row whose file is gone says so when it is imported', async ({ context, page }) => {
  const others = downloadedCopies(ashLullaby);
  const { row } = await skippedRow(context, page, ashLullaby, 'imports-gone');
  const kept = downloadedCopies(ashLullaby).filter((path) => !others.includes(path));
  expect(kept).toHaveLength(1);
  await removeStubDownloads(dirname(relative(downloadsDirOnHost, kept[0]!)));
  expect(downloadedCopies(ashLullaby)).toEqual(others);

  await pickRowAction(row, 'Import with current tags');
  // The row starts over among the failed ones, so it has no place for the reason.
  await expect(page.locator('#soulbeet-notice')).toHaveText(
    'The downloaded files are gone or have changed. Download the music again.',
  );
  const [share] = sharesOf(ashLullaby);
  await expect(transferRow(page, share!.remotePath, 'failed')).toBeVisible();
  await expect(row.getByRole('button', { name: 'Choose match' })).toHaveCount(0);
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
    const pickSource = row.getByRole('button', { name: 'Pick source' });
    const chooseMatch = row.getByRole('button', { name: 'Choose match' });
    await expect(pickSource.or(chooseMatch)).toBeVisible({ timeout: 120_000 });
    if (await pickSource.isVisible()) {
      await pickSource.click();
      await row.getByRole('button', { name: 'collector_01 FLAC', exact: true }).click();
    }
  }
  const undecided = imports.getByTestId('transfers-needs-match').getByTestId('transfer-row');
  await expect(undecided).toHaveCount(2, { timeout: 120_000 });
  await expect(imports.getByRole('button', { name: 'Choose match' })).toHaveCount(2);
  expect(choices).toEqual([]);
  const jobs: { title: string; job_id: string }[] =
    await (await context.request.get('/api/playlists/import/jobs')).json();
  expect(jobs).toHaveLength(2);
  const [left, picked] = jobs;
  const pick = importRow(picked!.title);
  const release = picked!.title === cinderPsalm.title ? cinderPsalm : ashLullaby;
  const title = weakTitle(release.tracks[0]!.title);
  await pick.getByRole('button', { name: 'Choose match' }).click();
  await suggestions(pick).getByText(title, { exact: true }).click();
  await expect(suggestions(pick).getByRole('radio', { name: title })).toBeChecked();
  await hideMatches(pick);
  await expect(suggestions(pick)).toHaveCount(0);
  // The files of a kept download are discarded from Transfers.
  await moreActions(pick).click();
  await expect(pick.getByRole('menuitem')).toHaveText([
    /^Try matching again/,
    /^Import with current tags/,
    'Details',
  ]);
  await page.keyboard.press('Escape');
  await pick.getByRole('button', { name: 'Choose match' }).click();
  await expect(suggestions(pick).getByRole('radio', { name: title })).toBeChecked();
  // The matches just opened. A press right after does not count.
  await page.waitForTimeout(600);
  await importSelected(pick).click();
  await expect(pick.getByText('In library', { exact: true })).toBeVisible({ timeout: 90_000 });
  await expect(importRow(left!.title).getByRole('button', { name: 'Choose match' })).toBeVisible();
  expect(decisions).toEqual([picked!.job_id]);
  expect(new Set(choices)).toEqual(new Set([picked!.job_id]));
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
  const row = transferRow(page, share!.remotePath, 'failed');
  await expect(row).toBeVisible({ timeout: 150_000 });
  await expect(row.getByText('Could not be added to your library')).toBeVisible();
  const details = await openRowDetails(row);
  await expect(detail(details, /Lookup failed in MusicBrainz/)).toBeVisible();
});
