// Navidrome integration, only when the stack runs one (compose does, the
// native dev stack does not). With NAVIDROME_URL set, logins authenticate
// against Navidrome first and fall back to local accounts.

import { expect, test } from '@playwright/test';
import {
  admin,
  catalogRow,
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
import { signInAdmin } from '../helpers/backends.js';

test.skip(!navidromeEnabled, 'stack has no Navidrome (set E2E_NAVIDROME=1)');

test('links the admin, streams the first import and signs back in through Navidrome', async ({
  context,
  page,
}) => {
  test.setTimeout(300_000);
  // Linking changes which account handles the next sign-in, including a retry of this test.
  await signInAdmin(context);
  // Navidrome refuses even the right password for 20 s after the wrong ones that admin-password tried.
  await expect.poll(async () => {
    const connected = await context.request.post('/api/auth/navidrome/connect', {
      data: { password: navidromeAdminPassword },
    });
    return connected.ok();
  }, { timeout: 60_000, intervals: [5_000] }).toBeTruthy();

  try {
    await test.step('play the first import without a restart or another sign-in', async () => {
      const title = 'Undertow';
      await page.goto('/');
      await performSearch(page, title, 'TRACK');
      await downloadTrackRow(catalogRow(page, title));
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
        expect(stream.bytes).toBeGreaterThan(0);
      }).toPass({ timeout: 90_000, intervals: [2_000, 5_000] });
    });

    await test.step('sign back in through Navidrome and confirm the connection', async () => {
      await context.clearCookies();
      await loginViaUi(page, { username: navidromeAdminUser, password: navidromeAdminPassword });
      await openSettings(page);
      await page.getByRole('tab', { name: 'System', exact: true }).click();
      await expect(page.getByText('Connected', { exact: true })).toBeVisible({ timeout: 30_000 });
    });
  } finally {
    // Restore the local password using the linked account's current sign-in.
    await context.clearCookies();
    await loginViaApi(context, { username: navidromeAdminUser, password: navidromeAdminPassword });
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
