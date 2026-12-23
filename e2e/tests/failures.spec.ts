// Failure-path coverage. These tests script the slskd stub's peer behavior
// and availability, so the project runs serially after everything else and
// restores stub state between tests.

import { expect, test } from '@playwright/test';
import {
  detail,
  downloadOptions,
  downloadSource,
  downloadsPanel,
  downloadTrackRow,
  freshSession,
  letDoubleTapPass,
  openDownloadsPanel,
  openRowDetails,
  openServiceStatus,
  performSearch,
  setLossyFallback,
  sourceCards,
  transferRow,
} from '../helpers/app.js';
import { resetStubs, setOutage, setPeerBehavior } from '../helpers/control.js';
import { expectFileAppears, importedTrackPath } from '../helpers/files.js';
import { driftwoodCodes, glassAtlas } from '../fixtures/dataset.js';

test.describe.configure({ timeout: 180_000 });

test.afterEach(async () => {
  await resetStubs();
});

test('falls back to manual source picking when no source scores high enough', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'fail-fallback');

  await performSearch(page, driftwoodCodes.title, 'ALBUM');

  const card = page.locator('li').filter({ hasText: driftwoodCodes.title }).first();
  await card.getByRole('button', { name: 'Download', exact: true }).click();

  await expect(page.getByText(`No confident match for ${driftwoodCodes.title}.`)).toBeVisible({
    timeout: 60_000,
  });
  await page.getByText('Pick a source manually').click();

  await expect(downloadOptions(page)).toBeVisible();
  await expect(page.getByTestId('source').first()).toContainText('WMA');
});

test('a song its source does not take is fetched from another one', async ({ context, page }) => {
  await setPeerBehavior('collector_01', 'partialenqueue');
  const { folder } = await freshSession(context, page, 'fail-partial');

  await performSearch(page, glassAtlas.title, 'ALBUM');
  const row = page.locator('li').filter({ hasText: glassAtlas.title }).first();
  await row.getByRole('button', { name: 'Download options' }).click();
  const best = sourceCards(page, 'Soulseek').first();
  await expect(best.getByText('FLAC 16/44.1')).toBeVisible({ timeout: 60_000 });
  await downloadSource(page, best);

  const bar = page.getByTestId('download-bar');
  const [refused, ...others] = glassAtlas.tracks;
  await expect(bar).toContainText(`${others.length} queued, 1 needs a source`, { timeout: 30_000 });
  await letDoubleTapPass(page);
  await bar.getByRole('button', { name: 'Choose another source' }).click();
  await expect(page.getByRole('checkbox', { name: refused!.title })).toBeChecked();
  await expect(page.getByRole('checkbox', { name: others[0]!.title })).toHaveCount(0);
  await letDoubleTapPass(page);
  await bar.getByRole('button', { name: 'Download (1)' }).click();
  await expect(page.getByText(`(${glassAtlas.tracks.length} tracks) for download`)).toBeVisible({
    timeout: 30_000,
  });

  await expectFileAppears(
    importedTrackPath(folder.name, glassAtlas.artist, glassAtlas.title, refused!.title, 'mp3'),
    150_000,
  );
  // The rest of the album waits for a match. Until then its songs are reserved for this listener.
  await openDownloadsPanel(page);
  await expect(downloadsPanel(page).getByTestId('transfers-needs-match')).toBeVisible({
    timeout: 60_000,
  });
  await expect(downloadsPanel(page).getByTestId('transfers-in-progress')).toHaveCount(0);
});

test('fails tracks whose transfer never shows up in slskd', async ({ context, page }) => {
  // mp3_hoarder shares this album and would otherwise be the failover
  // target once the never-appeared fuse trips at 30s; ghost it too so
  // there is no alternate source and the write-off path actually runs.
  await setPeerBehavior('collector_01', 'ghost');
  await setPeerBehavior('mp3_hoarder', 'ghost');
  await freshSession(context, page, 'fail-ghost');
  // Opt into automatic lossy failover so the dead FLAC peer is allowed to fail
  // over to mp3_hoarder's MP3 copy under the quality-tier parity guard.
  await setLossyFallback(context, 'auto');

  await performSearch(page, 'Paper Lanterns', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Paper Lanterns' }).first();
  await downloadTrackRow(row);

  await openDownloadsPanel(page);

  // A row is keyed by remote path, and failover rebinds it to the peer it
  // retries from (DownloadEvent::Replaced) instead of adding a new one, so
  // the user sees a single row follow the track across peers. With both
  // peers dead the row still rebinds once, from collector_01's FLAC path to
  // mp3_hoarder's mp3 path, before giving up with nowhere left to fail over
  // to, so mp3_hoarder's path is the row's final binding, not an arbitrary
  // choice.
  const fallback = 'Music\\mp3\\Static Harbor\\Glass Atlas\\02 - Paper Lanterns.mp3';

  // The monitor gives up after its empty-poll grace period and fails the row
  // instead of leaving it queued forever.
  const item = transferRow(page, fallback, 'failed');
  await expect(item).toBeVisible({ timeout: 90_000 });

  // Exactly one row for the track: failover replaces the row in place
  // rather than leaving a dead row behind per attempted peer.
  await expect(downloadsPanel(page).getByTestId('transfer-row')).toHaveCount(1);
  const details = await openRowDetails(item);
  await expect(detail(details, 'Download never appeared in slskd')).toBeVisible();
  await expect(detail(details, fallback)).toBeVisible();
});

test('surfaces a mid-transfer error and recovers on retry', async ({ context, page }) => {
  await setPeerBehavior('collector_01', 'flaky');
  await setPeerBehavior('mp3_hoarder', 'offline');
  const { folder } = await freshSession(context, page, 'fail-flaky');

  await performSearch(page, 'Northern Line', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Northern Line' }).first();
  await downloadTrackRow(row);

  await openDownloadsPanel(page);
  const item = transferRow(
    page,
    'Music\\FLAC\\Static Harbor\\Glass Atlas\\01 - Northern Line.flac',
    'failed',
  );
  await expect(item).toBeVisible({ timeout: 90_000 });

  // Source recovers; a second attempt goes through end to end. The drawer
  // overlays the results, so close it before reaching for the row again.
  await page.getByRole('button', { name: 'Close downloads' }).click();
  await setPeerBehavior('collector_01', 'happy');
  await downloadTrackRow(row);

  const imported = importedTrackPath(
    folder.name,
    glassAtlas.artist,
    glassAtlas.title,
    'Northern Line',
    'flac',
  );
  await expectFileAppears(imported, 120_000);
});

test('rides out slskd auto-retry of a failed transfer', async ({ context, page }) => {
  // slskd retries a failed download that soulbeet reads as final (its retry
  // limit was raised after soulbeet read it): the transfer briefly shows
  // "Completed, Errored", then re-queues and succeeds. The monitor must not
  // act on a failure shorter than its confirm window; the proof is that the
  // file still imports.
  await setPeerBehavior('collector_01', 'retryflap');
  await setPeerBehavior('mp3_hoarder', 'offline');
  const { folder } = await freshSession(context, page, 'fail-retryflap');

  await performSearch(page, 'Paper Lanterns', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Paper Lanterns' }).first();
  await downloadTrackRow(row);

  const imported = importedTrackPath(
    folder.name,
    glassAtlas.artist,
    glassAtlas.title,
    'Paper Lanterns',
    'flac',
  );
  await expectFileAppears(imported, 120_000);
});

test('falls over to the next peer when the best source errors', async ({ context, page }) => {
  // collector_01 ranks first (FLAC) and dies mid-transfer: 'flaky' ends at
  // "Completed, Errored" with no slskd retry. mp3_hoarder serves the same
  // album from a completely different remote path and in a different format,
  // so failover has to match the track by title rather than by filename.
  await setPeerBehavior('collector_01', 'flaky');
  const { folder } = await freshSession(context, page, 'fail-failover');
  // Opt into automatic lossy failover so the failing FLAC peer can fail over to
  // mp3_hoarder's MP3 copy (default `ask` blocks silent lossless-to-lossy downgrades).
  await setLossyFallback(context, 'auto');

  await performSearch(page, 'Paper Lanterns', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Paper Lanterns' }).first();
  await downloadTrackRow(row);

  // The mp3 extension is the assertion that matters: the file can only exist
  // if the fallback peer served it.
  const imported = importedTrackPath(
    folder.name,
    glassAtlas.artist,
    glassAtlas.title,
    'Paper Lanterns',
    'mp3',
  );
  await expectFileAppears(imported, 120_000);

  // Failover rebinds one download rather than starting a second, so the dead
  // peer's row is replaced by the retry's instead of sitting beside it.
  await openDownloadsPanel(page);
  await expect(downloadsPanel(page).getByTestId('transfer-row')).toHaveCount(1);
});

test('fails fast when the peer goes offline before enqueue', async ({ context, page }) => {
  // slskd reports an offline peer with "appears to be offline" in the enqueue
  // response body (404 on the batches endpoint). That is non-retryable: the
  // row must fail with the offline reason well before the ~14s the generic
  // 3-retry backoff would take.
  await setPeerBehavior('mp3_hoarder', 'offline');
  // enqueueoffline: still answers searches, but is gone by download time.
  await setPeerBehavior('collector_01', 'enqueueoffline');
  await freshSession(context, page, 'fail-offline');

  await performSearch(page, 'Paper Lanterns', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Paper Lanterns' }).first();
  await downloadTrackRow(row);

  await openDownloadsPanel(page);
  const item = transferRow(
    page,
    'Music\\FLAC\\Static Harbor\\Glass Atlas\\02 - Paper Lanterns.flac',
    'failed',
  );
  await expect(item).toBeVisible({ timeout: 10_000 });
  await expect(detail(await openRowDetails(item), /is offline/)).toBeVisible();
});

test('surfaces a per-file enqueue rejection with its real reason', async ({ context, page }) => {
  // The batches endpoint reports enqueue failures per file as
  // {filename, message}; the row must carry that message instead of a
  // generic whole-batch error.
  await setPeerBehavior('collector_01', 'partialenqueue');
  await setPeerBehavior('mp3_hoarder', 'offline');
  await freshSession(context, page, 'fail-reject');

  await performSearch(page, 'Paper Lanterns', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Paper Lanterns' }).first();
  await downloadTrackRow(row);

  await openDownloadsPanel(page);
  const item = transferRow(
    page,
    'Music\\FLAC\\Static Harbor\\Glass Atlas\\02 - Paper Lanterns.flac',
    'failed',
  );
  await expect(item).toBeVisible({ timeout: 30_000 });
  const details = await openRowDetails(item);
  await expect(detail(details, 'Error: Enqueue rejected by peer')).toBeVisible();
});

test('reports a failed search when slskd is unreachable', async ({ context, page }) => {
  await freshSession(context, page, 'fail-outage');
  // The status line names the download backend, online before the outage.
  await openServiceStatus(page);
  await expect(page.getByText('SOULSEEK ONLINE', { exact: true })).toBeVisible({
    timeout: 30_000,
  });
  await setOutage(true);
  await expect(page.getByText('SOULSEEK OFFLINE', { exact: true })).toBeVisible({
    timeout: 30_000,
  });

  await performSearch(page, 'Undertow', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Undertow' }).first();
  await downloadTrackRow(row);

  // The row's download icon flips to the failed state, with the reason as
  // its tooltip.
  await expect(row.getByTitle('No results found')).toBeVisible({ timeout: 90_000 });
});

test('cancels a transfer stuck in the remote queue', async ({ context, page }) => {
  await setPeerBehavior('collector_01', 'stall');
  await freshSession(context, page, 'fail-cancel');

  await performSearch(page, 'Undertow', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Undertow' }).first();
  await downloadTrackRow(row);

  await openDownloadsPanel(page);
  const item = transferRow(page, 'Music\\FLAC\\Static Harbor\\Glass Atlas\\03 - Undertow.flac');
  await expect(item).toBeVisible({ timeout: 60_000 });

  await item.getByRole('button', { name: 'Cancel download' }).click();

  await expect(item.getByText('Cancelled', { exact: true })).toBeVisible({ timeout: 30_000 });
});
