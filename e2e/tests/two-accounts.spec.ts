// Two tabs of one browser, and two people of the household.

import { type BrowserContext, expect, type Page, test } from '@playwright/test';
import { loginViaApi, registerUser, type TestUser, uniqueUser } from '../helpers/app.js';
import { deleteSong, openLibrary, row } from '../helpers/library.js';
import { answerUpdates } from '../helpers/updates.js';

const idOf = async (context: BrowserContext) => (await (await context.request.get('/api/auth/me')).json()).user_id as string;
const acceptsShares = async (context: BrowserContext) => (await (await context.request.get('/api/settings')).json()).accept_shares as boolean;
const comesToFront = (page: Page) => page.evaluate(() => { window.dispatchEvent(new Event('focus')); });
const notes = (page: Page) => page.evaluate(() => JSON.parse(localStorage.getItem('soulbeet.waiting_drops.v1') ?? '[]') as { user_id: string; item: { song_id: string } }[]);

/** Somebody else signs in, in a second tab. */
async function signInBeside(context: BrowserContext, user: TestUser): Promise<Page> {
  await registerUser(context.request, user);
  await loginViaApi(context, user);
  const tab = await context.newPage();
  await tab.goto('/');
  await expect(tab.getByText(user.username).first()).toBeVisible();
  return tab;
}

test('a press in the tab of somebody else changes nothing, and the tab becomes theirs', async ({ context, page }) => {
  const [alice, bob] = [uniqueUser('alice'), uniqueUser('bob')];
  await registerUser(context.request, alice);
  await loginViaApi(context, alice);
  await page.goto('/settings?tab=library');
  const shares = page.getByRole('switch', { name: 'Accept shared music' });
  await expect(shares).toBeChecked();

  await signInBeside(context, bob);
  expect(await acceptsShares(context)).toBe(true);
  const answer = page.waitForResponse((response) => response.request().method() === 'POST' && response.url().endsWith('/api/settings'));
  await shares.click();
  expect((await answer).status()).toBe(403);
  expect(await acceptsShares(context)).toBe(true);
  await expect(page).toHaveURL(/\/$/);
  await expect(page.getByText(bob.username).first()).toBeVisible();
  await expect(page.getByText(alice.username)).toHaveCount(0);
});

test('a deletion that waits stays with whoever pressed it', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  const alice = await idOf(context);
  await page.goto('/album/night');
  await deleteSong(page, 'Song 2');
  await expect(row(page, 'Song 2')).toHaveCount(0);
  const bob = uniqueUser('bob');
  await signInBeside(context, bob);

  await comesToFront(page);
  await expect(page).toHaveURL(/\/$/);
  await expect(page.getByText(bob.username).first()).toBeVisible();
  await page.waitForTimeout(6_000);
  expect(library.calls, 'nothing is sent in the name of the other one').toEqual([]);
  expect((await notes(page)).map(({ user_id, item }) => [user_id, item.song_id])).toEqual([[alice, 's2']]);
  await expect(page.getByText(/Song 2/)).toHaveCount(0);
});

test('a song that was being hidden gets no star from whoever signs in meanwhile', async ({ context, page }) => {
  const library = await openLibrary(context, page);
  library.shared = true;
  const alice = await idOf(context);
  let answer = () => {};
  const answered = new Promise<void>((resolve) => { answer = resolve; });
  await page.route(/\/api\/curation\/star/, async (route) => {
    await answered;
    return route.fallback();
  });
  await page.goto('/album/night');
  const asked = page.waitForRequest(/\/api\/curation\/star/);
  await deleteSong(page, 'Song 2', 'Hide from my mixes');
  await asked;
  const bob = uniqueUser('bob');
  await signInBeside(context, bob);
  await comesToFront(page);
  await expect(page.getByText(bob.username).first()).toBeVisible();

  answer();
  await expect.poll(() => library.calls.map(({ what }) => what)).toEqual(['star']);
  await page.waitForTimeout(1_000);
  expect(library.calls.map(({ what }) => what), 'the one star would be from the other one').toEqual(['star']);
  expect((await notes(page)).map(({ user_id, item }) => [user_id, item.song_id])).toEqual([[alice, 's2']]);
});

test('a page whose connection comes back asks whose browser it is', async ({ context, page }) => {
  const updates = await answerUpdates(page);
  updates.list([]);
  await openLibrary(context, page);
  await page.goto('/album/night');
  await expect(row(page, 'Song 2')).toHaveCount(1);
  const bob = uniqueUser('bob');
  await signInBeside(context, bob);
  await expect(row(page, 'Song 2')).toHaveCount(1);

  // The server refuses the connection of the first account, so it says nothing.
  updates.list(null);
  await updates.drop();
  await expect(page.getByText(bob.username).first()).toBeVisible({ timeout: 60_000 });
  await expect(page).toHaveURL(/\/$/);
});

test('signing out in the tab of somebody else does not sign them out', async ({ context, page }) => {
  const alice = uniqueUser('alice');
  await registerUser(context.request, alice);
  await loginViaApi(context, alice);
  await page.goto('/settings?tab=account');
  const signOut = page.getByRole('main').getByRole('button', { name: /^(Log|Sign) out$/i });
  await expect(signOut).toBeVisible();
  const bob = uniqueUser('bob');
  await signInBeside(context, bob);
  const id = await idOf(context);
  await signOut.click();
  await expect(page.getByText(bob.username).first()).toBeVisible();
  expect(await idOf(context)).toBe(id);
});
