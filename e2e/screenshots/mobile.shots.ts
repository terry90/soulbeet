// Mobile showcase screenshot (390x844 @ 2x -> 780x1688): Studio Home with
// crisp cover art, active mini player bar, and 5-tab bottom navigation.

import { expect, test } from '@playwright/test';
import { openSeededStudio, save, startSeededPlayback } from './save.js';

test('mobile Studio Home with 5-tab nav and mini player', async ({ page }) => {
  const outside = await openSeededStudio(page);
  await startSeededPlayback(page);

  await page.getByRole('link', { name: 'Home', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Jump Back In' })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole('button', { name: 'Pause' }).first()).toBeVisible({ timeout: 15_000 });
  await save(page, 'mobile');

  expect(outside).toEqual([]);
});
