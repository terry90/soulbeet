// The second instance starts with the beets config from issue #90, which
// loads no metadata source. The user must see why imports cannot work, every
// download must be refused with that reason, and fixing the file on disk must
// clear it without a restart.

import { expect, test } from '@playwright/test';
import { copyFileSync, renameSync } from 'node:fs';
import { join } from 'node:path';
import {
  downloadSource,
  downloadTrackRow,
  freshSession,
  openServiceStatus,
  performSearch,
  searchTrackSources,
  sourceCards,
} from '../helpers/app.js';
import { e2eRoot, user90BrokenConfig, user90ConfigDirOnHost } from '../helpers/env.js';
import { maritime } from '../fixtures/dataset.js';

const BROKEN = 'No metadata source plugin loaded';

// The page polls health every 10 s, and the poll that notices the changed
// file starts a new check that the next poll reports.
const HEALTH_CHANGE_MS = 30_000;

// Both tests rewrite the one config file, so they run in order. A retry runs
// both again, and the first one puts the broken config back.
test.describe.configure({ mode: 'serial', timeout: 120_000 });

/** Replaces the instance's config with one rename, so it never reads half a file. */
function installConfig(source: string): void {
  const target = join(user90ConfigDirOnHost, 'config.yaml');
  const staged = `${target}.staged`;
  copyFileSync(source, staged);
  renameSync(staged, target);
}

test('a broken config is visible and refuses downloads', async ({ context, page }) => {
  installConfig(user90BrokenConfig);
  await freshSession(context, page, 'user90-broken');

  await openServiceStatus(page);
  await expect(page.getByText('IMPORTER BROKEN', { exact: true })).toBeVisible({
    timeout: HEALTH_CHANGE_MS,
  });
  const banner = page.getByRole('link', { name: 'Check service status' }).locator('..');
  await expect(banner.getByText(BROKEN, { exact: true })).toBeVisible();

  // One tap: the button says the reason, also as its tooltip.
  await performSearch(page, maritime.title, 'TRACK');
  const row = page.locator('li').filter({ hasText: maritime.title }).first();
  await downloadTrackRow(row);
  await expect(row.getByRole('button', { name: `${BROKEN}. Download`, exact: true })).toHaveAttribute('title', BROKEN);

  // A hand-picked source: the queue request is refused and the reason shown.
  await searchTrackSources(row);
  const source = sourceCards(page, 'Soulseek').first();
  await expect(source).toBeVisible({ timeout: 60_000 });
  await downloadSource(page, source);
  const bar = page.getByTestId('download-bar');
  await expect(bar.getByRole('heading', { name: 'Nothing was queued' })).toBeVisible();
  await expect(bar).toContainText('The library importer (Beets) is not working properly.');

  await banner.getByRole('link', { name: 'Check service status' }).click();
  await expect(page.getByRole('tab', { name: 'Account', exact: true })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByRole('heading', { name: 'Service status', exact: true })).toBeVisible();
  await expect(page.getByText('Library Tagging & Import', { exact: true })).toBeVisible();
  await expect(page.getByText('Action needed', { exact: true }).first()).toBeVisible();
});

test('fixing the config at runtime turns health ready', async ({ context, page }) => {
  installConfig(join(e2eRoot, '.fixtures', 'beets-e2e.yaml'));
  await freshSession(context, page, 'user90-fixed');

  await openServiceStatus(page);
  await expect(page.getByText('IMPORTER READY', { exact: true })).toBeVisible({
    timeout: HEALTH_CHANGE_MS,
  });
  await expect(page.getByRole('link', { name: 'Check service status' })).toHaveCount(0);
});
