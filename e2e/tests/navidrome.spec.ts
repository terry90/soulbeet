// Navidrome integration, only when the stack runs one (compose does, the
// native dev stack does not). With NAVIDROME_URL set, logins authenticate
// against Navidrome first and fall back to local accounts.

import { expect, test } from '@playwright/test';
import {
  admin,
  changePassword,
  downloadTrackRow,
  loginViaApi,
  loginViaUi,
  openSettings,
  performSearch,
  registerUser,
  uniqueUser,
} from '../helpers/app.js';
import { navidromeAdminPassword, navidromeAdminUser, navidromeEnabled } from '../helpers/env.js';
import { expectFileAppears, importedTrackPath } from '../helpers/files.js';
import { streamAs, subsonicAs } from '../helpers/navidrome.js';
import { glassAtlas } from '../fixtures/dataset.js';

test.skip(!navidromeEnabled, 'stack has no Navidrome (set E2E_NAVIDROME=1)');
// Exercise the initial connection before the test that changes the admin password.
test.describe.configure({ mode: 'default' });

test('connecting the first admin makes their first import playable without restarting', async ({
  context,
  page,
}) => {
  test.setTimeout(300_000);
  await loginViaApi(context, admin);
  const connected = await context.request.post('/api/auth/navidrome/connect', {
    data: { password: navidromeAdminPassword },
  });
  expect(connected.ok()).toBeTruthy();

  const title = 'Undertow';
  await page.goto('/');
  await performSearch(page, title, 'TRACK');
  await downloadTrackRow(page.locator('li').filter({ hasText: title }).first());
  await expectFileAppears(
    importedTrackPath(admin.username, glassAtlas.artist, glassAtlas.title, title, 'flac'),
    120_000,
  );

  // Restrict the lookup to the new personal library. An admin also sees imports
  // from every other spec, including any earlier copies of this recording.
  const user = { username: navidromeAdminUser, password: navidromeAdminPassword };
  await expect(async () => {
    const folders = (await subsonicAs(user, 'getMusicFolders', {})).musicFolders as {
      musicFolder?: { id: number; name: string }[];
    };
    const library = folders.musicFolder?.find((folder) => folder.name === admin.username);
    expect(library?.id).toBeGreaterThan(1);
    const results = await subsonicAs(user, 'search3', { query: title, musicFolderId: String(library!.id) });
    const tracks = results.searchResult3 as { song?: { id: string; artist: string; title: string }[] };
    const track = tracks.song?.find((song) => song.artist === glassAtlas.artist && song.title === title);
    expect(track).toBeDefined();
    const stream = await streamAs(user, track!.id);
    expect(stream.status).toBe(200);
    expect(stream.contentType).toMatch(/^audio\//);
  }).toPass({ timeout: 90_000, intervals: [2_000, 5_000] });
});

test('authenticates through Navidrome and reports the connection', async ({ context, page }) => {
  // The seeded admin takes the Navidrome admin's password for this test.
  await loginViaApi(context, admin);
  await changePassword(context, admin.password, navidromeAdminPassword);
  await context.clearCookies();

  try {
    await loginViaUi(page, { username: navidromeAdminUser, password: navidromeAdminPassword });

    await openSettings(page);
    await page.getByRole('tab', { name: 'System & Health', exact: true }).click();

    await expect(page.getByText('Connected', { exact: true })).toBeVisible({ timeout: 30_000 });
  } finally {
    // Restore the suite's admin password so setup.app.ts keeps working on reruns.
    await context.clearCookies();
    await loginViaApi(context, { username: 'admin', password: navidromeAdminPassword });
    await changePassword(context, navidromeAdminPassword, admin.password);
  }
});

test('still accepts local accounts when Navidrome rejects them', async ({ page }) => {
  // A locally registered user is unknown to Navidrome, so its auth fails
  // and the local Argon2 fallback must let them in.
  const user = uniqueUser('local-only');
  await registerUser(page.context().request, user);

  await loginViaUi(page, user);
  await expect(page.getByRole('button', { name: 'Open Command Palette' })).toBeVisible();
});
