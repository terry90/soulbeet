// Five seconds to take a removal back, and what the server hears of it.

import { expect, type Page, test } from '@playwright/test';
import { deleteSong, main, notice, openLibrary, refusal, row, undo, visit } from '../helpers/library.js';

test('a deletion keeps its five seconds when another deletion or a Drop follows', async ({ context, page }) => {
  const { calls } = await openLibrary(context, page);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  const first = Date.now();
  await expect(row(page, 'Song 2')).toHaveCount(0);
  await expect(notice(page)).toContainText('Song 2');
  await deleteSong(page, 'Song 5');
  await visit(page, /Discover/);
  await main(page).getByRole('button', { name: 'Drop', exact: true }).first().click();
  await expect(notice(page)).toContainText('Moth Lantern');
  expect(calls, 'nothing is sent early').toEqual([]);

  await expect.poll(() => calls.length, { timeout: 9_000 }).toBe(3);
  await page.waitForTimeout(1_000);
  expect(calls.map(({ id, sure }) => [id, sure])).toEqual([['s2', true], ['s5', true], ['find1', false]]);
  expect(calls[0]!.at - first).toBeGreaterThan(4_800);
});

test('Undo brings deleted songs back one after the other and sends nothing', async ({ context, page }) => {
  const { calls } = await openLibrary(context, page);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await deleteSong(page, 'Song 5');
  await undo(page).click();
  await expect(row(page, 'Song 5')).toHaveCount(1);
  await expect(notice(page)).toContainText('Song 2');
  await undo(page).click();
  await expect(row(page, 'Song 2')).toHaveCount(1);
  await expect(undo(page)).toHaveCount(0);
  await page.waitForTimeout(6_000);
  expect(calls).toEqual([]);
});

test('a deletion the server refuses brings the song back, with words for listeners', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  library.refuse = refusal('IO error: /music is read-only');
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(row(page, 'Song 2')).toHaveCount(0);
  await expect(page.getByText('Not deleted. Something went wrong. Try again. (Song 2)')).toBeVisible({ timeout: 9_000 });
  await expect(row(page, 'Song 2')).toHaveCount(1);
  await expect(page.getByText('read-only')).toHaveCount(0);
  expect(library.calls.map(({ what }) => what)).toEqual(['drop']);
});

test('a song other listeners keep is hidden and never deleted', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  library.shared = true;
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2', 'Hide from my mixes');
  await expect(notice(page)).toContainText('Song 2');
  await expect.poll(() => library.calls.length, { timeout: 9_000 }).toBe(2);
  await page.waitForTimeout(1_000);
  expect(library.calls.map(({ what }) => what).sort()).toEqual(['rate', 'star']);
});

/** Keeps what the page sends while it closes from the server. A request at that moment cannot be answered here. */
const holdBeacons = (page: Page) => page.addInitScript(() => {
  navigator.sendBeacon = (url) => {
    localStorage.setItem('beacons', `${localStorage.getItem('beacons') ?? ''}${String(url).split('?')[0]} `);
    return true;
  };
});
const beacons = (page: Page) => page.evaluate(() => localStorage.getItem('beacons'));

test('closing the page sends a deletion once, and one that did not arrive is only told', async ({ context, page }) => {
  await holdBeacons(page);
  const { calls } = await openLibrary(context, page);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(undo(page)).toBeVisible();
  await page.goto('about:blank');

  const next = await context.newPage();
  await next.goto('/album/night');
  expect(await beacons(next)).toBe('/api/curation/drop ');
  // The server still has the song.
  await expect(next.getByText('“Song 2” wasn’t deleted')).toBeVisible({ timeout: 15_000 });
  await expect(row(next, 'Song 2')).toHaveCount(1);
  expect(calls, 'a deletion is never sent later').toEqual([]);
});

test('a Drop goes out at the next start when it did not arrive', async ({ context, page }) => {
  await holdBeacons(page);
  const { calls } = await openLibrary(context, page);
  await page.goto('/discover');
  await main(page).getByRole('button', { name: 'Drop', exact: true }).first().click();
  await expect(notice(page)).toContainText('Moth Lantern');
  await page.goto('about:blank');

  const next = await context.newPage();
  await next.goto('/discover');
  await expect.poll(() => calls.length, { timeout: 15_000 }).toBe(1);
  expect([calls[0]!.id, calls[0]!.sure]).toEqual(['find1', false]);
  await next.reload();
  await next.waitForTimeout(3_000);
  expect(calls, 'once').toHaveLength(1);
});

test('signing out sends what waits while the session lasts', async ({ context, page }) => {
  const { calls } = await openLibrary(context, page);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await deleteSong(page, 'Song 5');
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/);
  const asked = calls.map(({ what, id, sure }) => [what, id, sure]);
  expect(asked.slice(0, 2).sort()).toEqual([['drop', 's2', true], ['drop', 's5', true]]);
  expect(asked.slice(2)).toEqual([['logout', '', undefined]]);
});

test('a deletion that meets an ended session is told after the next sign-in', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  library.refuse = refusal('Unauthorized', undefined, 401);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(page).toHaveURL(/\/login/, { timeout: 9_000 });
  library.refuse = undefined;
  await page.goto('/album/night');
  await expect(page.getByText('“Song 2” wasn’t deleted')).toBeVisible({ timeout: 15_000 });
  expect(library.calls.map(({ what }) => what), 'a deletion is never sent later').toEqual(['drop']);
});

test('a session that ended sends nothing more, and its Drops go out after the next sign-in', async ({ context, page }) => {
  await holdBeacons(page);
  const library = await openLibrary(context, page);
  await page.goto('/discover');
  const drop = main(page).getByRole('button', { name: 'Drop', exact: true }).first();
  await drop.click();
  await expect(notice(page)).toContainText('Moth Lantern');
  library.refuse = refusal('Unauthorized', undefined, 401);
  // The second Drop sends the first. Right after a decision a press counts for nothing.
  const left = main(page).getByText('Cold Frame', { exact: true });
  await expect(async () => {
    if (await left.count()) await drop.click({ timeout: 1_000 });
    await expect(left).toHaveCount(0, { timeout: 500 });
  }).toPass();
  await expect(page).toHaveURL(/\/login/, { timeout: 9_000 });
  expect(await beacons(page), 'whoever is signed in now did not press it').toBeNull();
  library.refuse = undefined;
  await page.goto('/discover');
  await expect.poll(() => library.calls.length, { timeout: 15_000 }).toBe(3);
  expect(library.calls.map(({ id }) => id)).toEqual(['find1', 'find1', 'find2']);
});

for (const [gone, what] of [[true, 'stays silent about a deletion that arrived without an answer'], [false, 'names a deletion that did not happen']] as const) {
  test(`signing out ${what}`, async ({ context, page }) => {
    await openLibrary(context, page);
    await page.route('**/api/curation/drop', () => {});
    await page.goto('/album/night');
    await deleteSong(page, 'Song 2');
    if (gone) {
      await page.route('**/api/curation/guard-preview/**', (route) => route.fulfill(refusal('Song not found', 'unknown_handle')));
    }
    await page.getByRole('button', { name: 'Sign out' }).click();
    await expect(page).toHaveURL(/\/login$/, { timeout: 9_000 });
    await expect(page.getByText('“Song 2” wasn’t deleted')).toHaveCount(gone ? 0 : 1);
  });
}

test('signing out asks about all deletions without an answer at once', async ({ context, page }) => {
  await openLibrary(context, page);
  await page.goto('/album/night');
  for (const title of ['Song 2', 'Song 5', 'Song 7']) await deleteSong(page, title);
  const asked: number[] = [];
  await page.route('**/api/curation/drop', () => {});
  await page.route('**/api/curation/guard-preview/**', () => { asked.push(Date.now()); });
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page).toHaveURL(/\/login$/, { timeout: 15_000 });
  expect(asked).toHaveLength(3);
  expect(asked[2]! - asked[0]!).toBeLessThan(900);
  await expect(page.getByText(/wasn’t deleted|weren’t removed/), 'nobody knows yet').toHaveCount(0);
});

test('of two tabs only one says that a deletion did not happen', async ({ context, page }) => {
  await holdBeacons(page);
  await openLibrary(context, page);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(undo(page)).toBeVisible();
  await page.goto('about:blank');

  const answers: (() => Promise<void>)[] = [];
  await context.route('**/api/curation/guard-preview/**', (route) => { answers.push(() => route.fallback()); });
  const tabs = [await context.newPage(), await context.newPage()];
  await Promise.all(tabs.map((tab) => tab.goto('/album/night')));
  await expect.poll(() => answers.length, { timeout: 20_000 }).toBe(2);
  const said = async () => {
    const counts = await Promise.all(tabs.map((tab) => tab.getByText('“Song 2” wasn’t deleted').count()));
    return counts.reduce((sum, count) => sum + count, 0);
  };
  await answers[0]!();
  await expect.poll(said).toBe(1);
  await answers[1]!();
  await page.waitForTimeout(1_000);
  expect(await said()).toBe(1);
});

test('a deletion that is open when the session ends is not sent, and told after the next sign-in', async ({ context, page }) => {
  await holdBeacons(page);
  const library = await openLibrary(context, page);
  const sent = () => library.calls.map(({ what }) => what);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(undo(page)).toBeVisible();
  library.refuse = refusal('Unauthorized', undefined, 401);
  await main(page).getByRole('button', { name: 'Add Song 3 to favorites', exact: true }).click();
  await expect(page).toHaveURL(/\/login/, { timeout: 4_000 });
  await page.waitForTimeout(5_500);
  expect(sent(), 'whoever signs in now did not press it').toEqual(['star']);
  expect(await beacons(page)).toBeNull();

  library.refuse = undefined;
  await page.goto('/album/night');
  await expect(page.getByText('“Song 2” wasn’t deleted')).toBeVisible({ timeout: 15_000 });
  await expect(row(page, 'Song 2')).toHaveCount(1);
  await expect.poll(sent, 'the heart waited for the sign-in, the deletion did not').toEqual(['star', 'star']);
});

test('room at the end of the page is kept free only while something can be undone', async ({ context, page }) => {
  await openLibrary(context, page);
  await page.goto('/album/night');
  const room = () => page.evaluate(() =>
    Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--beet-notices-h')));
  await expect(row(page, 'Song 2')).toHaveCount(1);
  await expect.poll(room).toBe(0);
  await deleteSong(page, 'Song 2');
  const card = undo(page).locator('xpath=..');
  await expect(card).toBeVisible();
  // 8 px to a message above it, and 8 px to what stands above both.
  await expect.poll(async () => Math.round(await room() - (await card.boundingBox())!.height)).toBe(16);
  await undo(page).click();
  await expect.poll(room).toBe(0);
});

test('Ctrl+Z takes back what the notice names, but not while typing', async ({ context, page }) => {
  const { calls } = await openLibrary(context, page);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await page.keyboard.press('Control+z');
  await expect(row(page, 'Song 2')).toHaveCount(1);
  // The rows moved. Right after that a press counts for nothing.
  await page.waitForTimeout(700);
  await deleteSong(page, 'Song 3');
  await visit(page, /Search/);
  const field = main(page).getByRole('searchbox').or(main(page).getByRole('textbox')).first();
  await field.fill('moth');
  await field.press('Control+z');
  await expect(undo(page)).toBeVisible();
  await undo(page).click();
  await page.waitForTimeout(5_500);
  expect(calls).toEqual([]);
});
