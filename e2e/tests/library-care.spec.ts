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

/** Where Cancel and Replace of the open window are. Replace has its place before it is seen. */
const buttons = (page: Page) =>
  page.getByRole('dialog').locator('#care-replace-cancel').evaluate((cancel) =>
    Array.from(cancel.parentElement!.children, (button) => {
      const { left, top, right, bottom } = button.getBoundingClientRect();
      return { left, top, right, bottom };
    }));

/** What can be scrolled in the open window. */
const scrollers = (page: Page) =>
  page.getByRole('dialog').evaluate((dialog) =>
    [dialog, ...Array.from(dialog.querySelectorAll('*'))].filter((part) =>
      part.scrollHeight > part.clientHeight && /auto|scroll/.test(getComputedStyle(part).overflowY)).length);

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

/** A run that added everything that was missing. */
const complete = {
  job_id: 'run-1', state: 'completed', total: 17, processed: 17, artwork_written: 3, lyrics_written: 14,
  skipped: 0, not_found: 0, errors: 0, current_label: null, scan_status: null, error_message: null, recent_entries: [],
  artwork: true, lyrics: true, replacing: false, stopping: false, artwork_not_found: 0, lyrics_not_found: 0,
  waiting: 0, kept_changed: 0, kept_better: 0, missed: [],
};

/** Opens the window that lists the existing files. */
async function reviewFiles(page: Page) {
  const main = page.getByRole('main');
  await main.getByRole('button', { name: /^More options/ }).click();
  await page.getByRole('menuitem', { name: /^Replace existing files/ }).click();
  await main.getByRole('button', { name: 'Review files', exact: true }).click();
  return page.getByRole('dialog');
}

for (const [width, height] of [[390, 844], [390, 640], [844, 390], [1024, 600], [1440, 900]] as const) {
  test.describe(`replace window at ${width} x ${height}`, () => {
    test.use({ viewport: { width, height } });

    test('a file far down the replace list is ticked without moving the window', async ({ context, page }) => {
      await openCare(context, page);
      const dialog = await reviewFiles(page);
      const last = dialog.getByRole('checkbox').last();
      await expect(last).toBeEnabled();
      const places = await buttons(page);

      await dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true }).click();
      await expect(last).toBeChecked();
      expect(await buttons(page)).toEqual(places);

      await dialog.getByRole('checkbox').first().focus();
      await dialog.getByRole('button', { name: 'Cancel', exact: true }).focus();
      await page.keyboard.press('Shift+Tab');
      await expect(last).toBeFocused();
      await expect(dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true })).toBeInViewport();
      expect(await buttons(page)).toEqual(places);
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
      const places = await buttons(page);
      await release('replace/review', { json: review });
      await expect(dialog.getByRole('checkbox').first()).toBeEnabled();
      expect(await buttons(page)).toEqual(places);

      await dialog.getByText('Night Garden 0', { exact: true }).click();
      expect(await buttons(page)).toEqual(places);
      await dialog.getByRole('button', { name: 'Replace 1 cover', exact: true }).click();
      expect(await buttons(page)).toEqual(places);
      await release('replace/start', { status: 409, json: outdated });
      await expect(dialog.getByText(/^Your files changed/)).toBeVisible();
      expect(await buttons(page)).toEqual(places);
      await release('replace/review', { json: review });
      await expect(dialog.getByRole('checkbox').first()).toBeEnabled();
      expect(await buttons(page)).toEqual(places);
      await expect(dialog.getByRole('checkbox', { checked: true })).toHaveCount(0);

      // A new list starts at its top, however fast it arrives.
      replies['replace/review'] = { json: review };
      replies['replace/start'] = { status: 409, json: outdated };
      await dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true }).click();
      await dialog.getByRole('button', { name: 'Replace lyrics for 1 song', exact: true }).click();
      await expect(dialog.getByRole('checkbox', { checked: true })).toHaveCount(0);
      await expect(dialog.getByText('Select all', { exact: true })).toBeInViewport();

      await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole('main').getByRole('button', { name: 'Review files', exact: true })).toBeFocused();
    });

    test('one thing scrolls, and Check again is in sight when the list could not be read', async ({ context, page }) => {
      const { replies } = await openCare(context, page);
      const dialog = await reviewFiles(page);
      await expect(dialog.getByRole('checkbox').last()).toBeEnabled();
      const places = await buttons(page);
      expect(await scrollers(page)).toBe(1);
      await dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true }).scrollIntoViewIfNeeded();
      await expect(dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true })).toBeInViewport({ ratio: 1 });

      replies['replace/start'] = { status: 409, json: outdated };
      replies['replace/review'] = { status: 500, json: { message: 'no', code: 500 } };
      await dialog.getByText(`Night Garden ${FILES - 1}`, { exact: true }).click();
      await dialog.getByRole('button', { name: 'Replace lyrics for 1 song', exact: true }).click();
      const again = dialog.getByRole('button', { name: 'Check again', exact: true });
      await expect(again).toBeInViewport({ ratio: 1 });
      expect(await scrollers(page)).toBeLessThanOrEqual(1);
      expect(await buttons(page)).toEqual(places);
      replies['replace/review'] = { json: { ...review, total: 0, files: [] } };
      await again.click();
      await expect(dialog.getByText(/^There are no files to replace here yet/)).toBeVisible();
      expect(await buttons(page)).toEqual(places);
    });
  });
}

for (const [width, height] of [[390, 844], [1440, 900]] as const) {
  test.describe(`${width} px wide`, () => {
    test.use({ viewport: { width, height } });

    test('Cancel gives the focus back to the menu it came from', async ({ context, page }) => {
      await openCare(context, page);
      const main = page.getByRole('main');
      await main.getByRole('button', { name: /^More options/ }).click();
      await page.getByRole('menuitem', { name: /^Replace existing files/ }).click();
      await main.getByRole('button', { name: 'Cancel', exact: true }).click();
      await expect(main.getByRole('button', { name: /^More options/ })).toBeFocused();
    });

    test('the focus stays in the box when its button is no longer needed', async ({ context, page }) => {
      const { replies } = await openCare(context, page);
      const add = page.getByRole('main').getByRole('button', { name: 'Find & add', exact: true });
      await expect(add).toBeEnabled();
      const nothing = { ...audit.summary, missing_cover_art: 0, missing_lyrics: 0 };
      replies.audit = { json: { ...audit, summary: nothing } };
      replies['backfill/start'] = { json: complete };
      replies['backfill/status'] = { json: complete };
      await add.click();
      const done = page.getByRole('main').getByRole('heading', { name: 'Added 3 covers and lyrics for 14 songs' });
      await expect(done).toBeFocused();
      await expect(add).toHaveCount(0);
    });

    test('closing a review without files gives the focus to the menu', async ({ context, page }) => {
      const { replies } = await openCare(context, page);
      replies['replace/review'] = { json: { ...review, total: 0, files: [] } };
      const dialog = await reviewFiles(page);
      // Until then only the room kept for the word is there, and a click would wait for that one.
      await expect(dialog.getByText(/^There are no files to replace here yet/)).toBeVisible();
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
