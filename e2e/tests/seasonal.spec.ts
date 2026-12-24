// The songs of a seasonal mix that are not in the library yet: nobody has to decide about them,
// they can be added to the library or taken out of the mix. The library is answered here.

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';
import { boxes, ok, openDiscover, places, pressUntil, says, type Server, words } from '../helpers/discover.js';
import { shot } from '../helpers/shots.js';

const titles = ['Winter Cranes', 'Northern Bells', 'Copper Rooms'];

/** Two songs that came with the mix, and one of the library. */
async function openMix(context: BrowserContext, page: Page): Promise<Server> {
  const server = await openDiscover(context, page);
  const isOwned = (i: number) => i === 2 || !server.refuses && server.asked.some((asked) => asked === `keep c${i}` || asked === `star c${i}`);
  const isThere = (i: number) => !server.asked.includes(`drop c${i}`);
  await page.route('**/api/discovery/pending', (route) => route.fulfill({
    json: titles.map((title, i) => ({
      id: `carol-${i}`, song_id: `c${i}`, title, artist: 'Static Harbor', album: 'Glass Atlas',
      path: `Discovery/${title}.flac`, folder_id: 'f', profile: 'Balanced', pack_slug: 'winter_holiday', rating: null,
      status: 'Pending', created_at: new Date().toISOString(),
    })).filter((_, i) => !isOwned(i) && isThere(i)),
  }));
  await page.route('**/api/discovery/contextual-mixes/playlist?*', (route) => {
    const tracks = titles.map((title, i) => ({
      song_id: `c${i}`, discovery_track_id: isOwned(i) ? null : `carol-${i}`, seasonal: !isOwned(i), owned: isOwned(i),
      title, artist: 'Static Harbor', album: 'Glass Atlas', duration_s: 60, starred: server.asked.includes(`star c${i}`),
    })).filter((_, i) => isThere(i));
    return route.fulfill({ json: {
      summary: {
        slug: 'winter_holiday', kind: 'seasonal', i18n_key: 'mix.seasonal.winter_holiday', built_in: true,
        owned_pct: 33, exclude_from_core_taste: true, track_count: tracks.length, target_tracks: 3,
      },
      tracks,
    } });
  });
  await page.goto('/mix/winter_holiday');
  await expect(row(page, 'Winter Cranes')).toBeVisible({ timeout: 30_000 });
  return server;
}

const row = (page: Page, title: string) => page.getByRole('main').getByText(title, { exact: true }).filter({ visible: true }).first();
const playButton = (page: Page, locale: string) => page.getByRole('main').getByRole('button', {
  name: words(locale)['track_row.play_by_artist_aria']!.replace('{title}', titles[0]!).replace('{artist}', 'Static Harbor'),
}).first();

async function openPhonePlayer(page: Page, locale: string): Promise<Locator> {
  await playButton(page, locale).click();
  await page.getByRole('button', { name: words(locale)['player.expand_now_playing']! }).click();
  const sheet = page.getByRole('dialog');
  await expect(sheet.getByRole('heading', { name: 'Winter Cranes' })).toBeVisible();
  return sheet;
}

/** The shown words that leave their button or the screen. Letters may be 1 px higher than their line. */
const cutWords = (all: Locator) => all.evaluateAll((buttons) => buttons.flatMap((button) => {
  const own = button.getBoundingClientRect();
  const letters = document.createTreeWalker(button, NodeFilter.SHOW_TEXT);
  const cut: string[] = [];
  while (letters.nextNode()) {
    const text = letters.currentNode;
    if (!text.textContent!.trim() || getComputedStyle(text.parentElement!).visibility === 'hidden') continue;
    const range = document.createRange();
    range.selectNodeContents(text);
    for (const line of Array.from(range.getClientRects())) {
      const inside = line.left >= own.left - 0.5 && line.right <= own.right + 0.5 && line.right <= innerWidth
        && line.top >= own.top - 1 && line.bottom <= own.bottom + 1;
      if (!inside) cut.push(text.textContent!);
    }
  }
  return cut;
}));

const never = (locale: string) => ['drop', 'keep', 'favorite_and_keep'].map((key) => words(locale)[`player.${key}`]!);

for (const locale of ['en', 'de', 'es', 'fr', 'ru']) {
  test.describe(`a phone of 360 px in ${locale}`, () => {
    test.use({ locale, viewport: { width: 360, height: 740 } });

    test('the player offers to add the song or to take it out, and nothing moves for the next one', async ({ context, page }) => {
      const text = words(locale);
      await openMix(context, page);
      const sheet = await openPhonePlayer(page, locale);
      const all = places(sheet);
      const names = ['remove_from_mix', 'add_to_library', 'radio'].map((key) => text[`player.${key}`]!);
      await expect(all).toHaveCount(3);
      for (const [at, name] of names.entries()) {
        await expect(all.nth(at)).toHaveAccessibleName(name);
        await expect(all.nth(at).getByText(name, { exact: true }).filter({ visible: true })).toHaveCount(1);
      }
      for (const word of never(locale)) {
        await expect(sheet.getByRole('button', { name: word, exact: true })).toHaveCount(0);
      }
      expect(await cutWords(all)).toEqual([]);
      await shot(page.locator('body'), `web-phone-360-${locale}`);

      const standing = async () => ({
        places: await boxes(all),
        play: await sheet.locator('button.bg-beet-leaf-solid').boundingBox(),
        slider: await sheet.getByRole('slider').first().boundingBox(),
      });
      const before = await standing();
      const next = sheet.getByRole('button', { name: text['player.next_track']!, exact: true });
      await next.click();
      await expect(sheet.getByRole('heading', { name: 'Northern Bells' })).toBeVisible();
      await next.click();
      await expect(sheet.getByRole('heading', { name: 'Copper Rooms' })).toBeVisible();
      await expect(all.first()).toHaveAccessibleName(text['player.remove']!);
      expect(await standing()).toEqual(before);
    });

    test('the question before a song leaves the mix is whole', async ({ context, page }) => {
      const text = words(locale);
      await openMix(context, page);
      const sheet = await openPhonePlayer(page, locale);
      const question = page.getByRole('dialog', { name: text['player.remove_from_mix_title']! });
      await pressUntil(places(sheet).first(), question);
      await expect(question.getByText(text['player.remove_from_mix_body']!)).toBeVisible();
      const confirm = question.getByRole('button', { name: text['player.remove_from_mix']!, exact: true });
      expect(await cutWords(confirm)).toEqual([]);
      await shot(page.locator('body'), `web-question-360-${locale}`);
    });
  });
}

test.describe('a phone', () => {
  test.use({ viewport: { width: 390, height: 844 } });

  test('an added song is in the library and stays in the mix', async ({ context, page }) => {
    const server = await openMix(context, page);
    const sheet = await openPhonePlayer(page, 'en');
    await pressUntil(places(sheet).nth(1), page.getByText('Added to your library', { exact: true }).filter({ visible: true }));
    expect(server.asked).toEqual(['keep c0']);
    await says(places(sheet), /^Remove$/, /^Favorite$/, /^Radio$/);
    await page.keyboard.press('Escape');
    await expect(sheet).toHaveCount(0);
    for (const title of titles) await expect(row(page, title)).toBeVisible();
    await page.reload();
    await expect(row(page, 'Winter Cranes')).toBeVisible({ timeout: 30_000 });
  });

  test('a removed song leaves the mix and the queue, and Undo brings it back before', async ({ context, page }) => {
    const server = await openMix(context, page);
    const sheet = await openPhonePlayer(page, 'en');
    const question = page.getByRole('dialog', { name: 'Remove from this mix?' });
    const remove = async () => {
      await pressUntil(places(sheet).first(), question);
      await question.getByRole('button', { name: 'Remove from mix', exact: true }).click();
      await expect(sheet.getByRole('heading', { name: 'Northern Bells' })).toBeVisible();
      await expect(page.getByText('Removed “Winter Cranes” from the mix').filter({ visible: true }).first()).toBeVisible();
    };
    await remove();
    await expect(sheet.getByText('Queue (2)', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: /^Undo/ }).click();
    await expect(sheet.getByText('Queue (3)', { exact: true })).toBeVisible();
    expect(server.asked).toEqual([]);
    await page.keyboard.press('Escape');
    await expect(sheet).toHaveCount(0);

    await openPhonePlayer(page, 'en');
    await remove();
    await expect.poll(() => server.asked, { timeout: 8000 }).toEqual(['drop c0']);
    await page.keyboard.press('Escape');
    await expect(sheet).toHaveCount(0);
    await expect(row(page, 'Northern Bells')).toBeVisible();
    await expect(page.getByRole('main').getByText('Winter Cranes', { exact: true }).filter({ visible: true })).toHaveCount(0);
  });
});

test.describe('a wide window', () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test('the Track Inspector and the menu of a row have the same two actions', async ({ context, page }) => {
    const server = await openMix(context, page);
    await playButton(page, 'en').click();
    await page.getByRole('button', { name: 'Open Track Inspector' }).click();
    const panel = page.getByRole('complementary').filter({ hasText: 'Audio Quality' });
    await expect(panel.getByText('Seasonal mix', { exact: true })).toBeVisible();
    await says(places(panel), /^Remove from mix$/, /^Add to library$/, /^Radio$/);
    expect(await cutWords(places(panel))).toEqual([]);
    const before = await boxes(places(panel));
    for (const word of [...never('en'), 'Delete from Library']) {
      await expect(page.getByRole('button', { name: word, exact: true })).toHaveCount(0);
    }
    await shot(page.locator('body'), 'web-wide');

    let imported = () => {};
    const importRuns = new Promise<void>((done) => { imported = done; });
    await page.route('**/api/curation/keep', async (route) => {
      await importRuns;
      await route.fallback();
    });
    const line = page.getByRole('main').getByRole('listitem').filter({ hasText: 'Northern Bells' });
    const more = line.getByRole('button', { name: 'More actions for Northern Bells' });
    await more.click();
    const menu = page.getByRole('menu');
    await expect(menu.getByRole('menuitem', { name: 'Add to library' })).toBeVisible();
    await expect(menu.getByRole('menuitem').last()).toHaveText('Remove from mix');
    await expect(menu.getByRole('menuitem', { name: /Delete|Drop|Keep|Share|Playlist/ })).toHaveCount(0);
    await shot(page.locator('body'), 'web-row-menu');
    await menu.getByRole('menuitem', { name: 'Add to library' }).click();
    await more.click();
    await expect(menu.getByRole('menuitem', { name: 'Add to library' })).toBeDisabled();
    await page.keyboard.press('Escape');
    imported();
    await expect.poll(() => server.asked).toEqual(['keep c1']);
    await expect(page.getByText('Added to your library', { exact: true }).filter({ visible: true })).toBeVisible();
    await expect(line).toBeVisible();
    await more.click();
    await expect(menu.getByRole('menuitem').last()).toHaveText('Delete from Library');
    await expect(menu.getByRole('menuitem', { name: /mix|Add to library/ })).toHaveCount(0);
    await expect(menu.getByRole('menuitem', { name: 'Add to Playlist' })).toBeVisible();
    await page.keyboard.press('Escape');

    // The heart puts the song that plays into the library as well, and X asks first.
    const question = page.getByRole('dialog', { name: 'Remove from this mix?' });
    await expect(async () => {
      await page.keyboard.press('x');
      await expect(question).toBeVisible({ timeout: 300 });
    }).toPass({ timeout: 10_000 });
    await page.keyboard.press('Escape');
    await page.keyboard.press('s');
    await expect(page.getByText('Added to favorites and your library', { exact: true }).filter({ visible: true })).toBeVisible();
    expect(server.asked).toEqual(['keep c1', 'star c0']);
    await says(places(panel), /^Remove$/, /^Favorited$/, /^Radio$/);
    expect(await boxes(places(panel)), 'nothing moves under the pointer').toEqual(before);
    await expect(row(page, 'Winter Cranes')).toBeVisible();
  });

  test('only the songs in the library go into a playlist', async ({ context, page }) => {
    const server = await openMix(context, page);
    const saved: string[][] = [];
    await page.route('**/api/playlists/create', (route) => {
      saved.push(route.request().postDataJSON().song_ids);
      return route.fulfill({ json: { id: 'p1', name: 'Winter', comment: '', public: false, song_count: 1, duration: 60 } });
    });
    const save = page.getByRole('menuitem', { name: 'Save as Playlist' });
    await page.getByRole('button', { name: 'Mix actions' }).click();
    await expect(save).toContainText('Only songs in your library');
    await shot(page.locator('body'), 'web-mix-menu');
    await save.click();
    await page.getByRole('dialog').getByRole('button', { name: 'Create Playlist' }).click();
    await expect.poll(() => saved).toEqual([['c2']]);

    server.asked.push('drop c2');
    await page.reload();
    await expect(row(page, 'Winter Cranes')).toBeVisible({ timeout: 30_000 });
    await page.getByRole('button', { name: 'Mix actions' }).click();
    await expect(save).toBeDisabled();
    await expect(save).toContainText('None of these songs are in your library yet');
  });

  test('a heart in the Tracks of the Library goes out when the server does not take the song', async ({ context, page }) => {
    const server = await openMix(context, page);
    await page.route('**/api/navidrome/library-songs', (route) => route.fulfill({ json: {
      songs: [{ id: 'c0', title: 'Winter Cranes', artist: 'Static Harbor', album: 'Glass Atlas', starred: false, duration: 60 }],
      total: 1, offset: 0, limit: 200,
    } }));
    await page.goto('/library?tab=tracks');
    const line = page.getByRole('main').getByRole('listitem').filter({ hasText: 'Winter Cranes' });
    const heart = line.getByRole('button', { name: 'Add Winter Cranes to favorites' });
    await expect(heart).toBeVisible({ timeout: 30_000 });
    server.refuses = true;
    await pressUntil(heart, page.getByText(/^Couldn’t add “.*Winter Cranes/).filter({ visible: true }));
    expect(server.asked).toEqual(['star c0']);
    await expect(heart).toHaveAttribute('aria-pressed', 'false');

    server.refuses = false;
    await pressUntil(heart, page.getByText('Added to favorites and your library', { exact: true }).filter({ visible: true }));
    await expect(line.getByRole('button', { name: 'Remove Winter Cranes from favorites' })).toHaveAttribute('aria-pressed', 'true');
  });

  test('Favorites offers the same two actions for a song starred elsewhere', async ({ context, page }) => {
    await openMix(context, page);
    await page.route('**/rest/getStarred2*', (route) => route.fulfill(ok({ starred2: { song: [{
      id: 'c0', title: 'Winter Cranes', artist: 'Static Harbor', album: 'Glass Atlas', duration: 60, suffix: 'flac',
      starred: '2026-12-20T10:00:00Z', path: 'Discovery/Seasonal/winter_holiday/Winter Cranes.flac',
    }] } })));
    await page.goto('/library?tab=starred');
    const line = page.getByRole('main').getByRole('listitem').filter({ hasText: 'Winter Cranes' });
    await line.getByRole('button', { name: 'More actions for Winter Cranes' }).click({ timeout: 30_000 });
    const menu = page.getByRole('menu');
    await expect(menu.getByRole('menuitem', { name: 'Add to library' })).toBeVisible();
    await expect(menu.getByRole('menuitem').last()).toHaveText('Remove from mix');
    await expect(menu.getByRole('menuitem', { name: /Delete|Drop|Keep|Share|Playlist/ })).toHaveCount(0);
  });
});
