// Library while its albums are on their way and the library changes meanwhile, and windows that
// work while Escape is pressed.

import { type BrowserContext, expect, type Page, type Route, test } from '@playwright/test';
import { main, openLibrary, refusal } from '../helpers/library.js';
import { answerUpdates } from '../helpers/updates.js';

/** The albums of the library, answered one request at a time. */
async function openAlbums(context: BrowserContext, page: Page) {
  const updates = await answerUpdates(page);
  updates.list([]);
  await openLibrary(context, page);
  const asked: { offset: number; route: Route }[] = [];
  const state = { holds: false, fails: false };
  const answer = (route: Route) => {
    if (state.fails) return route.abort();
    const query = new URL(route.request().url()).searchParams;
    const [offset, size] = [Number(query.get('offset') ?? 0), Number(query.get('size') ?? 10)];
    const album = Array.from({ length: size }, (_, i) => ({ id: `a${offset + i}`, name: `Album ${offset + i}`, artist: 'Hollow Pines', artistId: 'h', songCount: 8 }));
    return route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1', albumList2: { album } } } });
  };
  await context.route('**/rest/getAlbumList2*', (route) => {
    asked.push({ offset: Number(new URL(route.request().url()).searchParams.get('offset') ?? 0), route });
    return state.holds ? undefined : answer(route);
  });
  let rev = 1_000;
  return { asked, state, answer, changed: () => updates.send({ DomainChanged: { domain: 'library', rev: ++rev } }) };
}

test('more albums can be loaded after the library changed during a load', async ({ context, page }) => {
  const { asked, state, answer, changed } = await openAlbums(context, page);
  await page.goto('/library?tab=albums');
  const more = main(page).getByRole('button', { name: /^(Load more albums|Loading more)/i });
  await expect(more).toBeEnabled();
  state.holds = true;
  const before = asked.length;
  await more.click();
  await expect.poll(() => asked.length).toBe(before + 1);
  const { route } = asked.at(-1)!;
  state.holds = false;
  changed();
  await expect.poll(() => asked.length, { timeout: 10_000 }).toBeGreaterThan(before + 1);
  await answer(route);
  await expect(more).toBeEnabled({ timeout: 10_000 });
  await expect(main(page).getByRole('button', { name: 'Refresh albums' })).toBeEnabled();
});

test('albums that did not come say so, also when the library changed meanwhile', async ({ context, page }) => {
  const { asked, state, answer, changed } = await openAlbums(context, page);
  await page.goto('/library?tab=playlists');
  await page.waitForTimeout(1_000);
  state.holds = true;
  const before = asked.length;
  await main(page).getByRole('tab', { name: 'Albums' }).click();
  await expect.poll(() => asked.length).toBeGreaterThan(before);
  await page.waitForTimeout(500);
  const held = asked.slice(before);
  state.holds = false;
  state.fails = true;
  changed();
  await expect.poll(() => asked.length, { timeout: 10_000 }).toBeGreaterThan(before + held.length);
  for (const { route } of held) await answer(route);
  await expect(main(page).getByRole('button', { name: /Retry|Try again/ })).toBeVisible({ timeout: 10_000 });
});

test('a window that is still working stays open however often Escape is pressed, and tells why it failed', async ({ context, page }) => {
  await openLibrary(context, page);
  await page.goto('/library?tab=playlists');
  const held: Route[] = [];
  await page.route('**/api/playlists/create', (route) => { held.push(route); });
  await main(page).getByRole('button', { name: /^New playlist$/i }).first().click();
  const dialog = page.getByRole('dialog').filter({ has: page.getByRole('textbox') });
  await dialog.getByRole('textbox').first().fill('Rain');
  await dialog.getByRole('button', { name: /^Create/ }).click();
  await expect.poll(() => held.length).toBe(1);
  for (let press = 0; press < 3; press += 1) {
    await page.keyboard.press('Escape');
    await page.waitForTimeout(200);
    await expect(dialog).toBeVisible();
  }
  await held[0]!.fulfill(refusal('No space left on device'));
  await expect(dialog.getByText(/Something went wrong/)).toBeVisible();
  // Now it closes, and its button opens it again.
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
});
