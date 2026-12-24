// The buttons that decide about a new song: where they stand, that nothing moves around them, and
// that one press decides about one song, the one that was shown. The library is answered here.

import { expect, test } from '@playwright/test';
import {
  boxes, cover, openDiscover, openPlayer, places, pressUntil, says, standing, standingBelow, words,
} from '../helpers/discover.js';

for (const [width, height] of [[320, 640], [390, 844], [900, 700], [1440, 900]] as const) {
  test(`the three choices on the card stand 8 px apart and stay for the next song at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    const server = await openDiscover(context, page);
    const main = page.getByRole('main');
    await says(places(main), /^Drop$/, /^Favorite &\s*keep$/, /^Keep$/);
    // On a short screen the card has to come up from under the player first.
    await places(main).nth(2).click({ trial: true });
    const before = await boxes(places(main));
    expect(before[1]!.x - before[0]!.x - before[0]!.width).toBeCloseTo(8, 0);
    expect(before[2]!.x - before[1]!.x - before[1]!.width).toBeCloseTo(8, 0);
    expect(before[0]!.x).toBeGreaterThanOrEqual(0);
    expect(before[2]!.x + before[2]!.width).toBeLessThanOrEqual(width);

    await places(main).nth(2).click();
    await expect(main.getByText('Moth Lantern')).toBeVisible();
    expect(server.asked).toEqual(['keep s0']);
    expect(await boxes(places(main))).toEqual(before);
  });
}

test('a double press on Drop drops one song, and Undo brings it back before anything is deleted', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const main = page.getByRole('main');
  await places(main).first().dblclick();
  await expect(main.getByText('Moth Lantern')).toBeVisible();
  expect(server.asked).toEqual([]);
  await page.getByRole('button', { name: /^Undo/ }).click();
  await expect(main.getByText('Paper Lanterns')).toBeVisible();

  // The next song is dropped later, so when it is sent the first one would have been long before.
  await main.getByRole('button', { name: /^Skip/ }).click();
  await pressUntil(places(main).first(), main.getByText('Copper Rooms'));
  await expect.poll(() => server.asked.length, { timeout: 8000 }).toBeGreaterThan(0);
  expect(server.asked).toEqual(['drop s1']);
});

test('a key right after a decision does not decide about the next song', async ({ context, page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await openDiscover(context, page);
  const play = words('en')['mix.card.play_aria']!.replace('{title}', 'Paper Lanterns');
  const before = await page.locator('[data-decision]').count();
  await page.getByRole('main').getByRole('button', { name: play }).click();
  // The player shows the song as well.
  await expect.poll(() => page.locator('[data-decision]').count()).toBeGreaterThan(before);
  await page.keyboard.press('x');
  await page.keyboard.press('x');
  await page.waitForTimeout(700);
  await page.keyboard.press('x');
  await expect(page.getByRole('main').getByText('Copper Rooms')).toBeVisible();
  await expect(page.getByRole('button', { name: /^Undo/ })).toHaveCount(0, { timeout: 8000 });
  expect(server.asked).toEqual(['drop s0', 'drop s1']);
});

test('a refusal gives back the choices, the days left and the focus', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const line = sheet.getByRole('img', { name: /left/ });
  await expect(line).toBeVisible();
  const before = await standing(sheet);
  server.refuses = true;
  let answer = () => {};
  server.answer = new Promise((resolve) => { answer = resolve; });

  const keep = places(sheet).nth(2);
  await keep.focus();
  await page.keyboard.press('Enter');
  await expect(keep).toHaveAttribute('aria-busy', 'true');
  await says(places(sheet), /^Drop$/, /^Favorite &\s*keep$/, /^Keep$/);
  expect(await standing(sheet)).toEqual(before);
  // Whatever is pressed now, one answer is on its way.
  await page.keyboard.press('Enter');
  await places(sheet).first().click({ force: true });
  await keep.focus();
  await page.keyboard.press('Enter');
  answer();
  await expect(keep).not.toHaveAttribute('aria-busy', 'true');
  await says(places(sheet), /^Drop$/, /^Favorite &\s*keep$/, /^Keep$/);
  await expect(line).toBeVisible();
  await expect(keep).toBeFocused();
  expect(server.asked).toEqual(['keep s0']);
  expect(await standing(sheet)).toEqual(before);
});

test('nothing moves in the full player from the choice to the buttons of an own song', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const before = await standing(sheet);
  await places(sheet).nth(1).click();
  await says(places(sheet), /^Remove$/, /^Favorited$/, /^Kept$/);
  expect(await standing(sheet)).toEqual(before);
  await says(places(sheet), /^Remove$/, /^Favorited$/, /^Radio$/);
  expect(await standing(sheet)).toEqual(before);
  expect(server.asked).toEqual(['star s0']);
});

test('lyrics stand in the place of the cover and everything below stays', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const before = await standing(sheet);
  await sheet.getByRole('button', { name: 'Lyrics', exact: true }).click();
  await expect(sheet.getByText('Line 2 of the song')).toBeVisible();
  await expect(cover(sheet)).toHaveCount(0);
  expect({ cover: before.cover, ...(await standingBelow(sheet)) }).toEqual(before);
  // The words end above the line of the Discovery song and scroll.
  const words = await sheet.locator('.overflow-y-auto').filter({ hasText: 'Line 2 of the song' }).boundingBox();
  const line = await sheet.getByRole('img', { name: /left/ }).boundingBox();
  expect(words!.y + words!.height).toBeLessThanOrEqual(line!.y);
  await sheet.getByRole('button', { name: 'Lyrics', exact: true }).click();
  expect(await standing(sheet)).toEqual(before);
});

test('the three dots close when the song changes', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  // The players of the page are never in the document.
  await page.addInitScript(() => {
    const make = document.createElement.bind(document);
    const players: HTMLElement[] = [];
    document.createElement = ((name: string, options?: ElementCreationOptions) => {
      const made = make(name, options);
      if (name === 'audio') players.push(made);
      return made;
    }) as typeof document.createElement;
    Object.assign(window, { players });
  });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await sheet.getByRole('button', { name: 'More actions for Paper Lanterns' }).click();
  const menu = page.getByRole('menu');
  await expect(menu).toBeVisible();
  await expect.poll(() => page.evaluate(() => {
    const players = (window as unknown as { players: HTMLAudioElement[] }).players;
    const playing = players.find((audio) => audio.duration > 1 && !audio.paused);
    if (playing) playing.currentTime = playing.duration - 0.2;
    return document.querySelector('[role="dialog"] h2')?.textContent;
  })).toBe('Moth Lantern');
  await expect(menu).toHaveCount(0);
});

for (const [width, height, locale, name] of [
  [360, 560, 'en', 'a short phone'],
  [568, 320, 'en', 'a phone on its side'],
  [568, 320, 'ru', 'a phone on its side'],
  [600, 600, 'en', 'a square screen'],
] as const) {
  test.describe(`${name} in ${locale}`, () => {
    test.use({ locale, viewport: { width, height } });

    test('Play and the three choices are in view', async ({ context, page }) => {
      const text = words(locale);
      await openDiscover(context, page);
      const sheet = await openPlayer(page, locale);
      const play = sheet.getByRole('button', { name: new RegExp(`^(${text['player.play']}|${text['player.pause']})$`) });
      await expect(play).toBeInViewport({ ratio: 1 });
      for (const place of await places(sheet).all()) await expect(place).toBeInViewport({ ratio: 0.99 });
    });
  });
}

for (const height of [568, 640]) {
  test(`Undo leaves the choices for the next song free on a phone of 320 by ${height}`, async ({ context, page }) => {
    await page.setViewportSize({ width: 320, height });
    await openDiscover(context, page);
    const all = places(page.getByRole('main'));
    await all.nth(2).click({ trial: true });
    await all.first().click();
    await expect(page.getByRole('button', { name: /^Undo/ })).toBeVisible();
    // A finger reaches each of them, and what it reaches is the button.
    const covered = await all.evaluateAll((buttons) => buttons.filter((button) => {
      const { left, right, top, bottom } = button.getBoundingClientRect();
      const reached = [top + 4, (top + bottom) / 2, bottom - 4].map((y) => document.elementFromPoint((left + right) / 2, y));
      return !reached.every((hit) => hit && button.contains(hit));
    }).map((button) => button.textContent));
    expect(covered).toEqual([]);
  });
}

for (const locale of ['de', 'fr', 'es', 'ru']) {
  test.describe(`a narrow phone in ${locale}`, () => {
    test.use({ locale, viewport: { width: 320, height: 640 } });

    test('no word of the three choices is cut', async ({ context, page }) => {
      await openDiscover(context, page);
      const all = places(page.getByRole('main'));
      await expect(all.first()).toHaveAccessibleName(words(locale)['player.drop']!);
      // Three equal places hold the widest word, or there are signs alone.
      const every = ['drop', 'remove', 'favorite_and_keep', 'favorite_short', 'favorited', 'keep', 'kept', 'radio']
        .map((key) => words(locale)[`player.${key}`]!);
      const fits = await all.first().locator('..').evaluate((group, every) => {
        const lines = group.parentElement!.appendChild(document.createElement('div'));
        lines.style.cssText = 'position: absolute; width: min-content; font-size: 12px; font-weight: 600';
        lines.append(...every.map((word) => Object.assign(document.createElement('div'), { textContent: word })));
        const widest = lines.getBoundingClientRect().width;
        lines.remove();
        return 3 * widest + 2 * 8 <= group.getBoundingClientRect().width + 0.5;
      }, every);
      // The page brings its own letters for the others. The Russian ones are those of the computer.
      if (locale !== 'ru') expect(fits).toBe(true);
      for (const [at, key] of ['drop', 'favorite_and_keep', 'keep'].entries()) {
        const word = all.nth(at).getByText(words(locale)[`player.${key}`]!, { exact: true }).filter({ visible: true });
        await expect(word).toHaveCount(fits ? 1 : 0);
      }
      const cut = await all.evaluateAll((buttons, fits) => buttons.filter((button) =>
        (fits && button.scrollWidth > button.clientWidth + 1) || button.getBoundingClientRect().right > innerWidth - 14), fits);
      expect(cut).toHaveLength(0);
      const widths = (await boxes(all)).map((box) => Math.round(box.width));
      expect(new Set(widths).size, 'three equal places').toBe(1);
    });
  });
}
