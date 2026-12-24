import { expect, test } from '@playwright/test';
import { openSeededStudio, save } from './save.js';

// The README uses native Android captures. Keep the browser views in Playwright's output.
test('mobile web Home and Now Playing show the same song', async ({ page }, testInfo) => {
  const outside = await openSeededStudio(page);
  await page.getByRole('button', { name: 'Play Glass Atlas', exact: true }).tap();
  const mini = page.getByRole('button', { name: 'Expand Now Playing' });
  await expect(mini).toContainText('Paper Lanterns');
  await expect(page.getByRole('button', { name: 'Pause', exact: true })).toBeVisible();
  await save(page, 'mobile-web-home', testInfo.outputDir);

  await mini.tap();
  const player = page.getByRole('dialog', { name: 'Now Playing' });
  await expect(player.getByRole('heading', { name: 'Paper Lanterns' })).toBeVisible();
  await expect(player.getByRole('button', { name: 'Glass Atlas' })).toBeVisible();
  const progress = player.getByRole('slider', { name: 'Seek playback position' });
  await expect.poll(async () => Number(await progress.inputValue())).toBeGreaterThanOrEqual(6);
  await save(page, 'mobile-web-player', testInfo.outputDir);

  expect(outside).toEqual([]);
});
