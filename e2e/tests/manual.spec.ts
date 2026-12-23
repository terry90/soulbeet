// Manual source selection: "Download options" lists the sources, where the user picks tracks to
// download into their personal library folder.

import { expect, test } from '@playwright/test';
import {
  downloadOptions,
  downloadSource,
  freshSession,
  performSearch,
  searchTrackSources,
  sourceCards,
} from '../helpers/app.js';
import { expectFileAppears, importedTrackPath } from '../helpers/files.js';
import { glassAtlas, maritime } from '../fixtures/dataset.js';

test.describe.configure({ timeout: 180_000 });

test('lists scored sources and downloads a hand-picked track', async ({ context, page }) => {
  const { folder } = await freshSession(context, page, 'manual-track');

  await performSearch(page, maritime.tracks[0]!.title, 'TRACK');

  const row = page.locator('li').filter({ hasText: maritime.tracks[0]!.title }).first();
  await searchTrackSources(row);

  // The best source is the first one and says its bit depth and sample rate.
  await expect(downloadOptions(page)).toBeVisible();
  const source = sourceCards(page, 'Soulseek').first();
  await expect(source.getByText('FLAC 16/44.1')).toBeVisible({ timeout: 60_000 });
  await downloadSource(page, source);

  const imported = importedTrackPath(
    folder.name,
    maritime.artist,
    maritime.title,
    maritime.tracks[0]!.title,
    'flac',
  );
  await expectFileAppears(imported, 120_000);
});

test('returns to search results from the options view', async ({ context, page }) => {
  await freshSession(context, page, 'manual-back');

  await performSearch(page, glassAtlas.title, 'ALBUM');

  const card = page.locator('li').filter({ hasText: glassAtlas.title }).first();
  await card.getByRole('button', { name: 'Download options' }).click();
  await expect(downloadOptions(page)).toBeVisible();

  await page.getByRole('button', { name: 'Back' }).click();
  await expect(page.getByRole('heading', { name: 'Catalog', exact: true })).toBeVisible();
});
