import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';

const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');

// Needs no server. A test in ui/src/components/studio/player_bar.rs keeps the file as the component is.
test('the bars of a device that is paused stand still', async ({ page }) => {
  const styles = read('../../web/assets/tailwind.css');
  await page.setContent(`<style>${styles}</style>${read('../fixtures/still-bars.html')}`);
  const states = await page
    .locator('.beet-eq-bar')
    .evaluateAll((bars) => bars.flatMap((bar) => bar.getAnimations().map((move) => move.playState)));
  expect(states).toEqual(['paused', 'paused', 'paused']);
});
