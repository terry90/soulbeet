// Library Care on answers made up here: what only a browser can show of its lists and windows.

import type { BrowserContext, Page, Route } from '@playwright/test';
import { expect, test } from '@playwright/test';
import { freshSession } from '../helpers/app.js';

const FILES = 60;
const GROUPS = 30;

const audit = {
  audited_at: '2026-12-12T04:00:00Z', sample_limit: 50, truncated: false, folders_audited: [],
  summary: {
    total_songs_in_navidrome: 240, total_audio_files_on_disk: 240, untracked_on_disk: 0, missing_in_navidrome: 0,
    split_albums: 0, missing_mbids: 0, missing_cover_art: 3, missing_lyrics: 14,
  },
  untracked_on_disk: [], missing_in_navidrome: [], split_albums: [], missing_mbids: [], missing_cover_art: [], missing_lyrics: [],
};

const review = {
  review_id: 'review-1', expires_in_secs: 600, total: FILES,
  files: Array.from({ length: FILES }, (_, i) => ({
    file_id: `file-${i}`, asset: i % 2 ? 'lyrics' : 'artwork', song_id: `song-${i}`,
    title: `Night Garden ${i}`, artist: 'Hollow Pines', album: `Night Garden ${i}`, file_name: 'cover.jpg',
  })),
};

const copy = (song_id: string, title: string, album: string) => ({
  song_id, title, album, artist: 'Hollow Pines', format: 'FLAC', bitrate_kbps: 1411, duration_secs: 240,
  file_size_bytes: 34_820_000, starred: false, rating: 0, play_count: 0, is_lossless: true, is_own_folder: true,
  folder_label: 'Library',
});
const duplicates = {
  total_groups: GROUPS, total_extra_copies: GROUPS,
  groups: Array.from({ length: GROUPS }, (_, i) => ({
    group_key: `group-${i}`, artist: 'Hollow Pines', title: `Moth Lantern ${i}`, same_recording: false,
    recommended_keep_song_id: null,
    copies: [copy(`a-${i}`, `Moth Lantern ${i}`, `Night Garden ${i}`), copy(`b-${i}`, `Moth Lantern ${i}`, `Promo ${i}`)],
  })),
};

type Reply = Parameters<Route['fulfill']>[0];

/** Opens the page. `replies` are changed by a test, and a request without one waits for `release`. */
async function openCare(context: BrowserContext, page: Page) {
  const replies: Record<string, Reply | undefined> = {
    audit: { json: audit }, duplicates: { json: duplicates }, 'backfill/status': { json: null },
    'replace/review': { json: review },
  };
  const waiting: [string, Route][] = [];
  await page.route('**/api/library-care/**', async (route) => {
    const at = new URL(route.request().url()).pathname.replace('/api/library-care/', '');
    const reply = replies[at];
    if (reply) await route.fulfill(reply);
    else waiting.push([at, route]);
  });
  await page.route('**/api/cover-art/**', (route) => route.fulfill({ status: 404 }));
  await freshSession(context, page, 'care');
  await page.goto('/library?tab=care');
  await expect(page.getByText('Missing artwork & lyrics')).toBeVisible();
  return { replies, waiting };
}

const box = async (page: Page, name: string) =>
  (await page.getByRole('dialog').getByRole('button', { name, exact: true }).boundingBox())!;

for (const [width, height] of [[390, 844], [1440, 900]] as const) {
  test.describe(`${width} px wide`, () => {
    test.use({ viewport: { width, height } });

    test('a file far down the replace list is ticked without moving the window', async ({ context, page }) => {
      await openCare(context, page);
      const main = page.getByRole('main');
      await main.getByRole('button', { name: /^More options/ }).click();
      await page.getByRole('menuitem', { name: /^Replace existing files/ }).click();
      await main.getByRole('button', { name: 'Review files', exact: true }).click();
      const dialog = page.getByRole('dialog');
      const last = dialog.getByRole('checkbox').last();
      await expect(last).toBeAttached();
      const cancel = await box(page, 'Cancel');

      await dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true }).click();
      await expect(last).toBeChecked();
      expect(await box(page, 'Cancel')).toEqual(cancel);

      await dialog.getByRole('checkbox').first().focus();
      await dialog.getByRole('button', { name: 'Cancel', exact: true }).focus();
      await page.keyboard.press('Shift+Tab');
      await expect(last).toBeFocused();
      await expect(dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true })).toBeInViewport();
      expect(await box(page, 'Cancel')).toEqual(cancel);
      expect(await dialog.evaluate((dialog) => dialog.scrollTop)).toBe(0);
    });

    test('the page follows the keyboard through the duplicates', async ({ context, page }) => {
      await openCare(context, page);
      await page.getByRole('main').getByRole('button', { name: /^Duplicate songs/ }).click();
      const last = page.getByRole('main').getByRole('checkbox').last();
      await expect(last).toBeAttached();
      await last.focus();
      await expect(page.getByText(`Promo ${GROUPS - 1}`, { exact: true })).toBeInViewport();
    });
  });
}
