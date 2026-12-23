// A deletion that got no answer.

import { expect, type Page, test } from '@playwright/test';
import { deleteSong, openLibrary, row } from '../helpers/library.js';

const said = (page: Page) => page.locator('#soulbeet-notice');

test('a deletion whose answer was lost says once that the song is deleted', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  library.unheard = 'done';
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(row(page, 'Song 2')).toHaveCount(0);
  await expect.poll(() => library.calls.length, { timeout: 9_000 }).toBe(1);
  await expect(said(page)).toHaveText('Deleted: Song 2', { timeout: 4_000 });
  await page.waitForTimeout(9_000);
  await expect(page.getByText(/not deleted|wasn’t deleted/i)).toHaveCount(0);
  await expect(row(page, 'Song 2')).toHaveCount(0);
  expect(library.calls).toHaveLength(1);
  expect(await page.evaluate(() => localStorage.getItem('soulbeet.waiting_drops.v1'))).toBeNull();
});

test('a song that is still there after a lost answer stays hidden until the server says so', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  library.unheard = 'not done';
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect.poll(() => library.calls.length, { timeout: 9_000 }).toBe(1);
  // The server can still be at work, so nothing is claimed yet.
  await page.waitForTimeout(3_000);
  await expect(page.getByText(/not deleted|wasn’t deleted/i)).toHaveCount(0);
  await expect(row(page, 'Song 2')).toHaveCount(0);
  await expect(page.getByText('“Song 2” wasn’t deleted')).toBeVisible({ timeout: 12_000 });
  await expect(row(page, 'Song 2')).toHaveCount(1);
  expect(library.calls, 'it is never sent again').toHaveLength(1);
});
