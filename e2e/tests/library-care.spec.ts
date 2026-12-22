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

const song = (id: string, over = {}) => ({
  song_id: id, title: `Title ${id}`, artist: 'Vela Norte', album: 'Senders', format: 'MP3', bitrate_kbps: 192,
  duration_secs: 211, recording_mbid: 'a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d', has_musicbrainz_match: true,
  is_own_folder: true, archival_eligible: true, active_upgrade_status: null, ...over,
});
const quality = {
  total: 3, offset: 0, limit: 50,
  items: [
    song('one'), song('two', { active_upgrade_status: 'queued' }),
    song('three', { archival_eligible: false, has_musicbrainz_match: false }),
  ],
};

type Reply = Parameters<Route['fulfill']>[0];

/** Opens the page. `replies` are changed by a test, and a request without one waits for `release`. */
async function openCare(context: BrowserContext, page: Page) {
  const replies: Record<string, Reply | undefined> = {
    audit: { json: audit }, duplicates: { json: duplicates }, 'backfill/status': { json: null },
    'low-bitrate': { json: quality }, 'replace/review': { json: review },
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
  await expect(page.getByText('Missing artwork & lyrics')).toBeVisible({ timeout: 30_000 });
  return { replies, waiting };
}

const box = async (page: Page, name: string) =>
  (await page.getByRole('dialog').getByRole('button', { name, exact: true }).boundingBox())!;

const outdated = {
  message: 'These files changed after the review.', code: 409,
  data: { ServerError: {
    message: 'These files changed after the review.', code: 409,
    details: {
      code: 'delete_changed_since_preview', stage: 'delete', message: 'These files changed after the review.',
      cause: null, retry: 'needs_decision', retry_after_seconds: null, user_action: null,
    },
  } },
};

/** Opens the window that lists the existing files. */
async function reviewFiles(page: Page) {
  const main = page.getByRole('main');
  await main.getByRole('button', { name: /^More options/ }).click();
  await page.getByRole('menuitem', { name: /^Replace existing files/ }).click();
  await main.getByRole('button', { name: 'Review files', exact: true }).click();
  return page.getByRole('dialog');
}

for (const [width, height] of [[390, 844], [1440, 900]] as const) {
  test.describe(`${width} px wide`, () => {
    test.use({ viewport: { width, height } });

    test('a file far down the replace list is ticked without moving the window', async ({ context, page }) => {
      await openCare(context, page);
      const dialog = await reviewFiles(page);
      const last = dialog.getByRole('checkbox').last();
      await expect(last).toBeEnabled();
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

    test('the buttons of the replace window stay where they are', async ({ context, page }) => {
      const { replies, waiting } = await openCare(context, page);
      const release = async (at: string, reply: Reply) => {
        await expect.poll(() => waiting.some(([asked]) => asked === at)).toBe(true);
        const [found] = waiting.splice(waiting.findIndex(([asked]) => asked === at), 1);
        await found![1].fulfill(reply);
      };
      replies['replace/review'] = undefined;
      const dialog = await reviewFiles(page);
      await expect(dialog.getByText('Looking for your covers and lyrics...')).toBeVisible();
      const cancel = await box(page, 'Cancel');
      await release('replace/review', { json: review });
      await expect(dialog.getByRole('checkbox').first()).toBeEnabled();
      expect(await box(page, 'Cancel')).toEqual(cancel);

      await dialog.getByText('Night Garden 0', { exact: true }).click();
      expect(await box(page, 'Cancel')).toEqual(cancel);
      await dialog.getByRole('button', { name: 'Replace 1 cover', exact: true }).click();
      expect(await box(page, 'Cancel')).toEqual(cancel);
      await release('replace/start', { status: 409, json: outdated });
      await expect(dialog.getByText(/^Your files changed/)).toBeVisible();
      expect(await box(page, 'Cancel')).toEqual(cancel);
      await release('replace/review', { json: review });
      await expect(dialog.getByRole('checkbox').first()).toBeEnabled();
      expect(await box(page, 'Cancel')).toEqual(cancel);
      await expect(dialog.getByRole('checkbox', { checked: true })).toHaveCount(0);

      // A new list starts at its top, however fast it arrives.
      replies['replace/review'] = { json: review };
      replies['replace/start'] = { status: 409, json: outdated };
      await dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true }).click();
      await dialog.getByRole('button', { name: 'Replace lyrics for 1 song', exact: true }).click();
      await expect(dialog.getByRole('checkbox', { checked: true })).toHaveCount(0);
      await expect(dialog.getByText('Select All', { exact: true })).toBeInViewport();

      await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole('main').getByRole('button', { name: 'Review files', exact: true })).toBeFocused();
    });

    test('closing a review without files gives the focus to the menu', async ({ context, page }) => {
      const { replies } = await openCare(context, page);
      replies['replace/review'] = { json: { ...review, total: 0, files: [] } };
      const dialog = await reviewFiles(page);
      await dialog.getByText('Close', { exact: true }).last().click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole('main').getByRole('button', { name: /^More options/ })).toBeFocused();
    });

    test('a song keeps its row while its upgrade is asked for', async ({ context, page }) => {
      const asked: Route[] = [];
      await page.route('**/api/archival-upgrades/trigger', (route) => { asked.push(route); });
      await openCare(context, page);
      await page.getByRole('main').getByRole('button', { name: /^Low audio quality/ }).click();
      const rows = page.getByRole('main').getByRole('listitem').filter({ hasText: 'Title' });
      await expect(rows).toHaveCount(3);
      const places = () => rows.evaluateAll((rows) => rows.map((row) => {
        const { top, bottom } = row.getBoundingClientRect();
        return { top, bottom };
      }));
      const before = await places();
      const heights = before.map(({ top, bottom }) => bottom - top);
      expect(Math.max(...heights) - Math.min(...heights)).toBeLessThan(0.5);

      // The first press after the list opened is not meant for a song.
      await page.waitForTimeout(600);
      await rows.first().getByRole('button', { name: 'Upgrade to FLAC' }).click();
      await expect(rows.first().getByRole('button', { name: 'Queueing...' })).toBeVisible();
      expect(await places()).toEqual(before);
      await asked[0]!.fulfill({ json: { outcome: 'already_scheduled', upgrade_id: 'up-1' } });
      await expect(rows.first().getByText('Queued', { exact: true })).toBeVisible();
      expect(await places()).toEqual(before);
    });

    test('back from a tool leads to where it was opened', async ({ context, page }) => {
      await page.setViewportSize({ width, height: 420 });
      await openCare(context, page);
      const row = page.getByRole('main').getByRole('button', { name: /^Duplicate songs/ });
      await row.scrollIntoViewIfNeeded();
      const before = await row.boundingBox();
      await row.click();
      const last = page.getByRole('main').getByRole('checkbox').last();
      await expect(last).toBeEnabled();
      await last.focus();
      await page.getByRole('main').getByRole('button', { name: 'Back', exact: true }).click();
      await expect(row).toBeFocused();
      expect(await row.boundingBox()).toEqual(before);
    });

    test('the page follows the keyboard through the duplicates', async ({ context, page }) => {
      await openCare(context, page);
      await page.getByRole('main').getByRole('button', { name: /^Duplicate songs/ }).click();
      const last = page.getByRole('main').getByRole('checkbox').last();
      await expect(last).toBeEnabled();
      await last.focus();
      await expect(page.getByText(`Promo ${GROUPS - 1}`, { exact: true })).toBeInViewport();
    });
  });
}
