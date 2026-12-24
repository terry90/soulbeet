// The queue of a playing album: removing, taking back, moving and saving.

import { expect, type Locator, type Page, test } from '@playwright/test';
import { main, notice, openLibrary, refusal, undo } from '../helpers/library.js';

const queue = (page: Page) => page.locator('#drawer-queue-panel');
const titles = (page: Page) => queue(page).locator('[data-queue-play]').allTextContents();
const minus = (page: Page, title: string) => queue(page).getByRole('button', { name: `Remove ${title} from queue` });
/** A mouse reaches the handle and the minus once it is over their row. */
const uncover = (page: Page, title: string) => queue(page).getByRole('button', { name: `Play ${title}`, exact: true }).hover();
const songs = (...numbers: number[]) => numbers.map((n) => `Song ${n}`);
const whole = songs(1, 2, 3, 4, 5, 6, 7, 8);

/** Plays the album from its first song and opens the queue. Endless stays off, it would add songs. */
async function playAlbum(page: Page): Promise<void> {
  await page.goto('/album/night');
  await main(page).getByRole('button', { name: 'Play', exact: true }).first().click();
  await page.getByRole('button', { name: 'Toggle Queue' }).click();
  await expect.poll(() => titles(page)).toEqual(whole);
  const endless = queue(page).getByRole('switch', { name: 'Keep playing when the queue ends' });
  if (await endless.isChecked()) await endless.click();
}

/** Letters of another size in the notice, as with large text in the browser. */
const letters = (page: Page, size: number) =>
  page.addStyleTag({ content: `[role="status"] p, [role="status"] button { font-size: ${size}px !important; line-height: ${size * 1.4}px !important; }` });

/** How far the words of the notice, the word Undo and its press area end from the border. */
const margins = (page: Page) => undo(page).evaluate((button) => {
  const box = button.parentElement!;
  const [outer, words] = [box.getBoundingClientRect(), box.querySelector('p')!.getBoundingClientRect()];
  const word = document.createRange();
  word.selectNodeContents(button);
  const press = button.getBoundingClientRect();
  const end = Math.round(outer.right - 1 - word.getBoundingClientRect().right);
  return {
    words: [Math.round(words.left - outer.left - 1), Math.max(0, Math.round(14 - (outer.right - 1 - words.right)))],
    undo: [end, Math.round(outer.right - 1 - press.right)],
  };
});
/** The words start after 14 px and end at least as far from the border, and so does Undo, which can be pressed up to it. */
const sameOnBothSides = { words: [14, 0], undo: [14, 0] };

/** Where a button is, to see that it has not moved. */
const place = async (button: Locator) => {
  const { x, y, width, height } = (await button.boundingBox())!;
  return [x, y, width, height].map(Math.round);
};

test('removed songs come back to their places, and only the keyboard moves the focus', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  await minus(page, 'Song 3').focus();
  await page.keyboard.press('Enter');
  await expect(notice(page)).toHaveText('Removed Song 3');
  await expect(minus(page, 'Song 4')).toBeFocused();

  await uncover(page, 'Song 6');
  await minus(page, 'Song 6').click();
  await expect(notice(page)).toHaveText('Removed Song 6');
  await expect(minus(page, 'Song 7'), 'Space would remove it').not.toBeFocused();
  expect(await titles(page)).toEqual(songs(1, 2, 4, 5, 7, 8));

  await undo(page).click();
  await expect(notice(page)).toHaveText('Removed Song 3');
  await page.keyboard.press('Control+z');
  await expect.poll(() => titles(page)).toEqual(whole);
});

test('neither a click nor a key leaves the focus on the minus of the next playing song', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  await uncover(page, 'Song 1');
  await minus(page, 'Song 1').click();
  await expect.poll(() => titles(page)).toEqual(songs(2, 3, 4, 5, 6, 7, 8));
  await expect(minus(page, 'Song 2')).not.toBeFocused();
  await page.keyboard.press('Space');
  await expect(queue(page).locator('.beet-eq-bar')).toHaveCount(0);
  expect(await titles(page), 'Space pauses').toEqual(songs(2, 3, 4, 5, 6, 7, 8));

  await minus(page, 'Song 2').focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => titles(page)).toEqual(songs(3, 4, 5, 6, 7, 8));
  await expect(page.locator('#queue-songs')).toBeFocused();
  await page.keyboard.press('Enter');
  await page.waitForTimeout(300);
  expect(await titles(page)).toEqual(songs(3, 4, 5, 6, 7, 8));
});

test('the keyboard goes to Close when the queue is empty, and to the song that Undo brings back', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  await queue(page).getByRole('button', { name: 'Edit', exact: true }).click();
  await queue(page).getByRole('button', { name: 'Clear up next' }).click();
  await minus(page, 'Song 1').focus();
  await page.keyboard.press('Enter');
  await expect(queue(page)).toContainText('Queue is empty');
  await expect(page.getByRole('button', { name: 'Close drawer' })).toBeFocused();
  await undo(page).focus();
  await page.keyboard.press('Enter');
  await expect(queue(page).getByRole('button', { name: 'Play Song 1', exact: true })).toBeFocused();
});

test('immediate Undo puts focus on the restored song instead of the queue', async ({ context, page }) => {
  await page.clock.install();
  await openLibrary(context, page);
  await playAlbum(page);
  await queue(page).getByRole('button', { name: 'Edit', exact: true }).click();
  await queue(page).getByRole('button', { name: 'Clear up next' }).click();
  // Both presses happen before the queue can move focus for the first one.
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1_000);
  await minus(page, 'Song 1').press('Enter');
  await expect(queue(page)).toContainText('Queue is empty');
  await undo(page).press('Enter');
  const restored = queue(page).getByRole('button', { name: 'Play Song 1', exact: true });
  await expect(restored).toBeVisible();
  await page.clock.runFor(250);
  await expect(restored).toBeFocused();
});

test('a song that leaves Endless by keyboard keeps the focus on its handle', async ({ context, page }) => {
  await openLibrary(context, page);
  await page.route('**/api/endless/next', (route) => route.fulfill({ json: {
    tracks: ['Drift', 'Ember', 'Fern', 'Gale'].map((title) => ({ song_id: title.toLowerCase(), title, artist: 'Vela Norte', duration: 60 })),
    feel: 'balanced', used_sonic: false,
  } }));
  await playAlbum(page);
  await queue(page).getByRole('button', { name: 'Play Song 7', exact: true }).click();
  await queue(page).getByRole('switch', { name: 'Keep playing when the queue ends' }).click();
  const upNext = queue(page).getByRole('list', { name: 'Up next', exact: true });
  const handle = (title: string) => queue(page).getByRole('button', { name: `Move ${title}`, exact: true });
  await expect(handle('Fern')).toHaveCount(1);

  await handle('Fern').focus();
  await page.keyboard.press('Enter');
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: 'Add to up next' }).focus();
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(upNext.getByRole('button', { name: 'Play Fern' })).toHaveCount(1);
  await expect(handle('Fern')).toBeFocused();

  await handle('Drift').focus();
  await page.keyboard.press('Enter');
  await dialog.getByRole('button', { name: 'Move up' }).focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(upNext.getByRole('button', { name: 'Play Drift' })).toHaveCount(1);
  await expect(handle('Drift')).toBeFocused();
});

test.describe('in German with large letters', () => {
  test.use({ locale: 'de' });

  test('the notice shortens the name, and the queue keeps room for it', async ({ context, page }) => {
    await openLibrary(context, page, 'Unter den Dächern der leeren Stadt im Regen');
    await page.goto('/album/night');
    await main(page).getByRole('button', { name: 'Abspielen', exact: true }).first().click();
    await page.getByRole('button', { name: 'Liste umschalten' }).click();
    await page.addStyleTag({ content: '[role="status"] p, [role="status"] button { font-size: 28px !important; line-height: 40px !important; }' });
    await queue(page).getByRole('button', { name: 'Bearbeiten', exact: true }).click();
    await queue(page).getByRole('button', { name: 'Song 3 aus Warteschlange entfernen' }).click();
    await expect(notice(page)).toHaveText('Song 3 entfernt');
    await queue(page).locator('[data-queue-remove]').nth(1).click();
    await expect(notice(page)).toHaveText('Unter den Dächern der leeren Stadt im Regen entfernt');
    const words = await notice(page).evaluate((p) => {
      const range = document.createRange();
      const last = p.lastChild as Text;
      range.setStart(last, last.data.indexOf('entfernt'));
      range.setEnd(last, last.data.length);
      const [box, own, name] = [p.getBoundingClientRect(), range.getBoundingClientRect(), p.querySelector('.truncate')!];
      return { inside: own.bottom <= box.bottom && own.right <= box.right + 1, cut: name.scrollWidth > name.clientWidth };
    });
    expect(words).toEqual({ inside: true, cut: true });
    expect(await margins(page)).toEqual(sameOnBothSides);

    // The last song can be scrolled clear of the notice.
    await page.locator('#queue-songs').evaluate((list) => { list.scrollTop = list.scrollHeight; });
    const last = (await queue(page).locator('[data-slot]').last().boundingBox())!;
    const over = (await undo(page).locator('xpath=..').boundingBox())!;
    expect(last.y + last.height).toBeLessThanOrEqual(over.y);
  });
});

test('the words of the notice and Undo keep the same margin at every size of letters', async ({ context, page }) => {
  await openLibrary(context, page, 'The Rain Over The Old Greenhouse At Night');
  await page.goto('/album/night');
  await main(page).getByRole('button', { name: 'Play', exact: true }).first().click();
  await page.getByRole('button', { name: 'Toggle Queue' }).click();
  await queue(page).getByRole('button', { name: 'Edit', exact: true }).click();
  await queue(page).locator('[data-queue-remove]').nth(1).click();
  for (const size of [14, 21, 28]) {
    await letters(page, size);
    expect(await margins(page), `${size} px`).toEqual(sameOnBothSides);
  }
});

test.describe('in French with large letters', () => {
  test.use({ locale: 'fr' });

  test('a message without the name of a song is never cut', async ({ context, page }) => {
    await openLibrary(context, page);
    const song = Array.from({ length: 129 }, (_, i) => ({
      id: `n${i}`, title: `Nuit ${i}`, artist: 'Hollow Pines', album: 'Night Garden', albumId: 'night', track: i + 1, duration: 60, suffix: 'wav',
    }));
    const album = { id: 'night', name: 'Night Garden', artist: 'Hollow Pines', artistId: 'h', year: 2016, songCount: song.length, song };
    await context.route(/\/rest\/getAlbum(\.view)?\?/, (route) =>
      route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1', album } } }));
    await page.goto('/album/night');
    await main(page).getByRole('button', { name: 'Lire', exact: true }).first().click();
    await page.getByRole('button', { name: "Afficher/masquer la file d'attente" }).click();
    await letters(page, 21);
    await queue(page).locator('#queue-done').click();
    await queue(page).getByRole('button', { name: 'Vider la suite' }).click();
    await expect(notice(page)).toHaveText('128 titres retirés de la suite');
    const cut = await notice(page).evaluate((p) => [p, ...Array.from(p.querySelectorAll('*'))].some((part) => part.scrollHeight > part.clientHeight + 1 && part.clientHeight > 0));
    expect(cut).toBe(false);
  });
});

test('what the Move dialog lay over takes no press right after it has closed', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  // The dialog lies over the rows of the queue here.
  await page.setViewportSize({ width: 390, height: 844 });
  await queue(page).getByRole('button', { name: 'Edit', exact: true }).click();
  await queue(page).getByRole('button', { name: 'Move Song 7', exact: true }).click();
  const remove = page.getByRole('dialog').getByRole('button', { name: 'Remove from queue' });
  const [x, y, width, height] = await place(remove);
  await remove.dblclick();
  await expect(remove).toHaveCount(0);
  const rests = () => page.evaluate(
    ([left, top]) => !!document.elementFromPoint(left!, top!)?.closest('[data-queue-rest]'),
    [x! + width! / 2, y! + height! / 2],
  );
  const resting = await rests();
  await page.waitForTimeout(600);
  expect(await titles(page)).toEqual(songs(1, 2, 3, 4, 5, 6, 8));
  await expect(queue(page).getByRole('list', { name: 'Now playing' })).toContainText('Song 1');
  expect([resting, await rests()]).toEqual([true, false]);
});

test('the place of Undo takes no press for a moment', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  await uncover(page, 'Song 3');
  await minus(page, 'Song 3').click();
  const [x, y, width, height] = await place(undo(page));
  const under = () => page.evaluate(
    ([left, top]) => !!document.elementFromPoint(left!, top!)?.closest('[data-undo-rest]'),
    [x! + width! / 2, y! + height! / 2],
  );
  await undo(page).click();
  expect(await under()).toBe(true);
  await expect.poll(under).toBe(false);
});

test('Clear up next keeps the playing song and hands the focus to Done', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  await queue(page).getByRole('button', { name: 'Edit', exact: true }).click();
  const clear = queue(page).getByRole('button', { name: 'Clear up next' });
  await clear.focus();
  await page.keyboard.press('Enter');
  await expect(notice(page)).toHaveText('Cleared 7 songs');
  expect(await titles(page)).toEqual(songs(1));
  await expect(queue(page).getByRole('button', { name: 'Done', exact: true })).toBeFocused();
  await undo(page).click();
  await expect.poll(() => titles(page)).toEqual(whole);
});

test('a song is moved by dragging, and Escape gives the drag up', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  const handle = queue(page).getByRole('button', { name: 'Move Song 3', exact: true });
  const drag = async () => {
    await uncover(page, 'Song 3');
    const box = (await handle.boundingBox())!;
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x, y + 10);
    await page.mouse.move(x, y + 58, { steps: 6 });
  };
  await drag();
  await page.keyboard.press('Escape');
  await page.mouse.up();
  expect(await titles(page)).toEqual(whole);
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await drag();
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual(songs(1, 2, 4, 3, 5, 6, 7, 8));
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('the dialog tells the place, and Remove stays where it is', async ({ context, page }) => {
  await openLibrary(context, page);
  await playAlbum(page);
  await queue(page).getByRole('button', { name: 'Edit', exact: true }).click();
  await queue(page).getByRole('button', { name: 'Move Song 7', exact: true }).click();
  const dialog = page.getByRole('dialog');
  const remove = dialog.getByRole('button', { name: 'Remove from queue' });
  await expect(dialog.getByRole('status')).toHaveText('7 of 8');
  const before = await place(remove);
  await dialog.getByRole('button', { name: 'Move down' }).click();
  await expect(dialog.getByRole('status')).toHaveText('8 of 8');
  await expect(dialog.getByRole('button', { name: 'Move down' })).toBeDisabled();
  expect(await place(remove)).toEqual(before);
  expect(await titles(page)).toEqual(songs(1, 2, 3, 4, 5, 6, 8, 7));
});

test('a playlist that could not be saved keeps its name, its buttons and plain words', async ({ context, page }) => {
  await openLibrary(context, page);
  let fail = true;
  await page.route('**/api/playlists/create', (route) => route.fulfill(fail
    ? refusal('error sending request for url (http://10.1.2.3:4533)', 'navidrome_unreachable')
    : { json: { id: 'p1', name: 'Evening', comment: '', public: false, song_count: 8, duration: 480 } }));
  await playAlbum(page);
  await queue(page).getByRole('button', { name: 'Save playlist' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('textbox').fill('Evening');
  const cancel = dialog.getByRole('button', { name: 'Cancel' });
  const before = await place(cancel);
  await dialog.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(dialog.getByRole('alert')).toHaveText('Could not reach Navidrome.');
  expect(await place(cancel)).toEqual(before);
  await expect(dialog.getByRole('textbox')).toHaveValue('Evening');
  fail = false;
  await dialog.getByRole('button', { name: 'Retry' }).click();
  await expect(dialog).toHaveCount(0);
});

test.describe('in Russian on a narrow phone', () => {
  test.use({ locale: 'ru' });

  for (const size of ['normal', 'large']) {
    test(`the dialog recenters on resize and its buttons stay put when saving fails with ${size} text`, async ({ context, page }) => {
      await openLibrary(context, page);
      await page.route('**/api/playlists/create', (route) =>
        route.fulfill(refusal('Navidrome circuit breaker is open', 'navidrome_circuit_open')));
      await page.goto('/album/night');
      await main(page).getByRole('button', { name: 'Слушать', exact: true }).first().click();
      await page.getByRole('button', { name: 'Показать или скрыть очередь' }).click();
      if (size === 'large') {
        await page.addStyleTag({ content: '#save-queue [role="alert"] { font-size: 19.5px; line-height: 27px; }' });
      }
      await queue(page).getByRole('button', { name: 'Сохранить плейлист' }).click();
      const dialog = page.getByRole('dialog', { name: /Сохранить плейлист/ });
      const cancel = dialog.getByRole('button', { name: 'Отмена' });
      await expect(cancel).toBeVisible();
      await page.setViewportSize({ width: 320, height: 640 });
      // The browser can deliver the resize event after setViewportSize returns.
      const panel = dialog.locator('[id$="-panel"]');
      await expect.poll(() => panel.evaluate((element) => {
        const { top, bottom } = element.getBoundingClientRect();
        return Math.abs(top - (window.innerHeight - bottom));
      })).toBeLessThan(1);
      const before = await place(cancel);
      await dialog.getByRole('button', { name: 'Сохранить', exact: true }).click();
      await expect(dialog.getByRole('alert')).toContainText('Navidrome');
      expect(await place(cancel)).toEqual(before);
    });
  }
});
