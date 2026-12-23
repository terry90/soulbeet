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
    await page.getByRole('button', { name: 'Warteschlange umschalten' }).click();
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

    // The last song can be scrolled clear of the notice.
    await page.locator('#queue-songs').evaluate((list) => { list.scrollTop = list.scrollHeight; });
    const last = (await queue(page).locator('[data-slot]').last().boundingBox())!;
    const over = (await undo(page).locator('xpath=..').boundingBox())!;
    expect(last.y + last.height).toBeLessThanOrEqual(over.y);
  });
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

  test('the reason why saving failed takes no more than its two lines', async ({ context, page }) => {
    await openLibrary(context, page);
    await page.route('**/api/playlists/create', (route) =>
      route.fulfill(refusal('Navidrome circuit breaker is open', 'navidrome_circuit_open')));
    await page.goto('/album/night');
    await main(page).getByRole('button', { name: 'Слушать', exact: true }).first().click();
    await page.getByRole('button', { name: 'Показать или скрыть очередь' }).click();
    await queue(page).getByRole('button', { name: 'Сохранить плейлист' }).click();
    await page.setViewportSize({ width: 320, height: 640 });
    const dialog = page.getByRole('dialog');
    const cancel = dialog.getByRole('button', { name: 'Отмена' });
    const before = await place(cancel);
    await dialog.getByRole('button', { name: 'Сохранить', exact: true }).click();
    await expect(dialog.getByRole('alert')).toContainText('Navidrome');
    expect(await place(cancel)).toEqual(before);
  });
});
