// Shared helpers for repository screenshots: staging the browser, starting
// seeded playback so the Studio player bar is alive, and saving crisp PNGs
// for the desktop gallery or Playwright's mobile web test output.

import { dirname, join } from 'node:path';
import type { Page } from '@playwright/test';
import { expect } from '@playwright/test';
import { nightGarden } from '../fixtures/dataset.js';
import { loginViaApi, openSoulseekSearch, performSearch, registerUser, uniqueUser } from '../helpers/app.js';
import { e2eRoot } from '../helpers/env.js';
import { drawCovers } from './covers.js';
import { stageApp, stageOutside } from './stage.js';

/** Default search query: Night Garden (returns rich local + catalog results). */
export const DEFAULT_SEARCH_QUERY = nightGarden.title;

/**
 * Stages external blocking, local showcase endpoints, and procedural covers,
 * ensures an authenticated session (reusing seeded dev autologin when active),
 * and opens Studio Home (`/`).
 */
export async function openSeededStudio(page: Page): Promise<string[]> {
  const outside = await stageOutside(page);
  await stageApp(page);
  await drawCovers(page);

  const me = await page.request.get('/api/auth/me');
  if (!me.ok()) {
    const user = uniqueUser('shots');
    await registerUser(page.request, user);
    await loginViaApi(page.context(), user);
  }

  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Jump Back In' })).toBeVisible({ timeout: 30_000 });
  return outside;
}

/**
 * Opens the seeded Night Garden album via SPA navigation and starts playing
 * "Moth Lantern" as a single track so the Studio player bar shows real cover
 * art, FLAC 24/96 metadata, and live playback progress, while leaving Endless
 * ready to append continuation tracks right under Now Playing.
 */
export async function startSeededPlayback(page: Page): Promise<void> {
  await page.getByText('Night Garden').first().click();
  await expect(page).toHaveURL(/\/album\/al-night-garden/, { timeout: 15_000 });
  await expect(page.getByRole('heading', { name: 'Night Garden' })).toBeVisible({ timeout: 20_000 });
  const trackBtn = page.getByRole('button', { name: /Moth Lantern/ }).first();
  await expect(trackBtn).toBeVisible({ timeout: 15_000 });
  await trackBtn.click();
  // Wait for the bottom player bar (desktop or mobile) to enter Playing state.
  await expect(page.getByRole('button', { name: 'Pause' }).first()).toBeVisible({ timeout: 15_000 });
  await page.waitForTimeout(1_200);
}

/**
 * Legacy helper retained for standalone search capture.
 */
export async function showSearch(page: Page): Promise<string[]> {
  const outside = await openSeededStudio(page);
  await openSoulseekSearch(page);
  await expect(page.getByText('All services online')).toBeVisible({ timeout: 60_000 });
  await performSearch(page, DEFAULT_SEARCH_QUERY, 'ALL');
  return outside;
}

/**
 * Waits for fonts, network idle, and visible cover art images to finish
 * decoding, then saves the PNG in the requested directory.
 */
export async function save(
  page: Page,
  name: string,
  directory = join(dirname(e2eRoot), 'screenshots'),
): Promise<void> {
  // Move cursor away from interactive controls so no hover outline lingers.
  await page.mouse.move(1, 1);
  await page.waitForLoadState('networkidle').catch(() => {});
  await page.evaluate(async () => {
    await document.fonts.ready;
    const imgs = Array.from(document.querySelectorAll('img'));
    await Promise.all(
      imgs.map(
        (img) =>
          img.complete
            ? Promise.resolve()
            : new Promise<void>((resolve) => {
                img.addEventListener('load', () => resolve(), { once: true });
                img.addEventListener('error', () => resolve(), { once: true });
                setTimeout(resolve, 4_000);
              }),
      ),
    );
  });
  await page.waitForTimeout(250);
  await page.screenshot({
    path: join(directory, `${name}.png`),
    animations: 'disabled',
  });
}
