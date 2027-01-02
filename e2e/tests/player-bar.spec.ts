import { expect, type Locator, type Page, test } from '@playwright/test';
import { main, openLibrary } from '../helpers/library.js';

const song = (at: number, title: string) => ({
  id: `s${at}`, title, artist: 'Static Harbor', album: 'Glass Atlas', albumId: 'night', artistId: 'h',
  track: at, duration: 247, suffix: 'flac', bitRate: 1011, samplingRate: 44100, bitDepth: 16, contentType: 'audio/flac',
});

async function play(page: Page) {
  await openLibrary(page.context(), page);
  await page.context().route(/\/rest\/getAlbum(\.view)?(\?|$)/, (route) => route.fulfill({
    json: { 'subsonic-response': { status: 'ok', version: '1.16.1', album: {
      id: 'night', name: 'Glass Atlas', artist: 'Static Harbor', artistId: 'h', year: 2016, songCount: 2,
      song: [song(1, 'Paper Lanterns'), song(2, 'Low Tide')],
    } } },
  }));
  await page.goto('/album/night');
  await main(page).getByRole('button', { name: /^Play/ }).filter({ visible: true }).first().click();
  const bar = page.locator('[data-player-row]');
  await expect(bar).toContainText('Paper Lanterns');
  return bar;
}

const seen = (at: Locator) => at.filter({ visible: true }).first();
const button = (bar: Locator, name: string | RegExp) => seen(bar.getByRole('button', { name }));

/** Where the picture inside a button stands, or the whole element. */
async function box(at: Locator) {
  const { x, y, width, height } = (await at.boundingBox())!;
  return { left: x, right: x + width, top: y, bottom: y + height, middle: x + width / 2 };
}
const icon = (bar: Locator, name: string | RegExp) => box(button(bar, name).locator('svg').first());

test('Play, the progress and the buttons beside it stand in the middle of a wide bar', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const bar = await play(page);
  const row = await box(bar);
  const pause = await box(button(bar, /^Pause/));
  const progress = await box(seen(bar.getByRole('slider', { name: /seek|position/i })));
  const time = await box(seen(bar.getByText(/^\d\d:\d\d$/)));
  expect(pause.middle).toBeCloseTo(720, 0);
  expect(progress.middle).toBeCloseTo(720, 0);
  expect(progress.right - progress.left).toBeGreaterThan(360);
  // The digits are 8 px high in the middle of their line.
  const under = row.bottom - (time.top + time.bottom) / 2 - 4;
  expect(Math.abs(pause.top - row.top - under)).toBeLessThanOrEqual(1);

  const [shuffle, previous, next, repeat] = await Promise.all(
    [icon(bar, /Shuffle/i), icon(bar, /^Previous/), icon(bar, /^Next/), icon(bar, /Repeat/i)]);
  const gaps = [
    previous.left - shuffle.right, pause.left - previous.right,
    next.left - pause.right, repeat.left - next.right,
  ];
  expect(Math.max(...gaps) - Math.min(...gaps), `${gaps}`).toBeLessThanOrEqual(1);

  const format = bar.getByText(/^FLAC/);
  await expect(format).toBeVisible();
  expect((await box(format)).left).toBeGreaterThan(repeat.right + 8);
  await page.setViewportSize({ width: 1200, height: 900 });
  await expect(format).toBeHidden();
  expect((await box(button(bar, /^Pause/))).middle).toBeCloseTo(600, 0);
  await page.setViewportSize({ width: 1024, height: 900 });
  await expect.poll(async () => (await box(button(bar, /^Pause/))).middle).toBeCloseTo(512, 0);
  await button(bar, /^Pause/).click();
  const resume = button(bar, /^Play$/);
  await expect(resume).toBeVisible();
  expect((await box(resume)).middle).toBeCloseTo(512, 0);
  expect((await box(resume.locator('svg'))).middle).toBeCloseTo(512, 0);
});

test('both rows of the bar on a small tablet end on one margin', async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 900 });
  const bar = await play(page);
  const cover = await box(button(bar, 'Open Track Inspector'));
  const [shuffle, repeat, devices] = await Promise.all([icon(bar, /Shuffle/i), icon(bar, /Repeat/i), icon(bar, 'Devices')]);
  expect(cover.left).toBeCloseTo(20, 0);
  expect(cover.right - cover.left).toBe(40);
  expect(shuffle.left).toBeCloseTo(20, 0);
  expect(700 - repeat.right).toBeCloseTo(20, 0);
  expect(700 - devices.right).toBeCloseTo(20, 0);
});

test('Next stands between Devices and the heart on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const bar = await play(page);
  const place = (name: string | RegExp) => box(button(bar, name));
  const places = () => Promise.all([place('Devices'), place('Next track'), place('Favorite'), place(/^Pause/)]);
  const before = await places();
  const [devices, next, heart, pause] = before;
  expect([next.left - devices.right, heart.left - next.right, pause.left - heart.right]).toEqual([8, 8, 8]);
  await button(bar, 'Next track').click();
  await expect(bar).toContainText('Low Tide');
  expect(await places()).toEqual(before);
});
