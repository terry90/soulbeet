// The full player of a phone: one margin for everything, the lyrics in the box of the cover, where
// Undo stands, and which sheet closes and who gets the focus then.

import { expect, type Locator, type Page, test } from '@playwright/test';
import { boxes, cover, openDiscover, openPlayer, places, says, standingBelow, words } from '../helpers/discover.js';

const box = async (at: Locator) => (await at.boundingBox())!;
const lyricsButton = (sheet: Locator, locale = 'en') =>
  sheet.getByRole('button', { name: words(locale)['player.lyrics']!, exact: true });

/** Where the visible word of each button begins and ends inside it. */
const room = (all: Locator) => all.evaluateAll((buttons) => buttons.map((button) => {
  const texts = document.createTreeWalker(button, NodeFilter.SHOW_TEXT, (text) =>
    text.nodeValue!.trim() && getComputedStyle(text.parentElement!).visibility === 'visible'
      ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT);
  const range = document.createRange();
  range.selectNodeContents(texts.nextNode()!);
  const [text, own] = [range.getBoundingClientRect(), button.getBoundingClientRect()];
  return Math.min(text.left - own.left, own.right - text.right);
}));

for (const [width, height, locale] of [
  [393, 852, 'de'], [412, 915, 'es'], [430, 932, 'ru'], [440, 956, 'de'], [600, 600, 'ru'],
] as const) {
  test.describe(`a phone of ${width} px in ${locale}`, () => {
    test.use({ locale, viewport: { width, height } });

    test('everything begins and ends 20 px from the edge and no word leaves its button', async ({ context, page }) => {
      await openDiscover(context, page);
      const sheet = await openPlayer(page, locale);
      const all = places(sheet);
      const title = await box(sheet.getByRole('heading', { name: 'Paper Lanterns' }));
      expect(title.x).toBeCloseTo(20, 0);
      const [first, , last] = await boxes(all);
      expect(Math.abs(first!.x - 20)).toBeLessThan(1.1);
      expect(Math.abs(width - 20 - last!.x - last!.width)).toBeLessThan(1.1);
      const beside = first!.height < 40;
      for (const free of await room(all)) expect(free).toBeGreaterThanOrEqual(beside ? 7.5 : 0);
    });
  });
}

/** The box that scrolls the words. */
const lines = (sheet: Locator) => sheet.locator('.overflow-y-auto').filter({ hasText: 'Line 2 of the song' });

for (const [width, height] of [[390, 844], [320, 640], [600, 600], [568, 320]] as const) {
  test(`lyrics take exactly the box of the cover at ${width} by ${height}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await openDiscover(context, page);
    const sheet = await openPlayer(page);
    const left = sheet.getByRole('img', { name: /left/ });
    const [art, line, below] = [await box(cover(sheet)), await box(left), await standingBelow(sheet)];
    expect(line.y - art.y - art.height, 'the line stands 12 under the cover').toBeCloseTo(12, 0);

    await lyricsButton(sheet).click();
    await expect(sheet.getByText('Line 2 of the song')).toBeVisible();
    expect(await box(left)).toEqual(line);
    expect(await standingBelow(sheet)).toEqual(below);

    const head = sheet.getByText(words('en')['player.lyrics_synced_header']!);
    const [top, text] = [await box(head), await box(lines(sheet))];
    expect(top.y).toBeGreaterThanOrEqual(art.y - 1);
    expect(text.y + text.height).toBeCloseTo(art.y + art.height, 0);
    expect(top.x).toBeCloseTo(20, 0);
    const start = await sheet.getByText('Line 2 of the song').evaluate((node) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      return range.getBoundingClientRect().x;
    });
    expect(start, 'the text begins on the line of the page').toBeCloseTo(20, 0);
    // The head stays while the text scrolls, and the ends of the text are soft.
    await lines(sheet).evaluate((node) => { node.scrollTop = 200; });
    expect(await box(head)).toEqual(top);
    expect(await lines(sheet).evaluate((node) => getComputedStyle(node).maskImage)).toContain('gradient');
  });
}

test('under a low cover a line of two rows is whole while it is sung', async ({ context, page }) => {
  await page.setViewportSize({ width: 360, height: 560 });
  await openDiscover(context, page);
  await page.route('**/api/client/lyrics?*', (route) => route.fulfill({ json: [{
    lang: 'eng', synced: true, lines: Array.from({ length: 30 }, (_, i) => ({ start_ms: i * 20_000, text: `Line ${i + 1} of the song is long enough for two rows` })),
  }] }));
  const sheet = await openPlayer(page);
  await lyricsButton(sheet).click();
  const line = sheet.getByRole('button', { name: /^Line 1 of/ });
  await expect(line).toBeVisible();
  const text = line.locator('..');
  // How far both rows stand inside the part that is not faded. The letters begin 5 px inside a row.
  await expect.poll(() => text.evaluate((node) => {
    const range = document.createRange();
    range.selectNodeContents(node.querySelector('button')!);
    const [words, own] = [range.getBoundingClientRect(), node.getBoundingClientRect()];
    const clear = getComputedStyle(node).maskImage.match(/(?<=rgb\(0, 0, 0\) )(\w+\([^)]*\)|[\d.]+px)/g)!.map((stop) => {
      const probe = document.createElement('div');
      probe.style.cssText = `position:fixed;height:${own.height}px`;
      probe.innerHTML = `<div style="height:${stop}"></div>`;
      document.body.append(probe);
      const px = probe.firstElementChild!.getBoundingClientRect().height;
      probe.remove();
      return px;
    });
    return Math.min(words.top - own.top - clear[0]!, own.top + clear[1]! - words.bottom);
  })).toBeGreaterThanOrEqual(-5);
  expect((await box(line)).height).toBeGreaterThan(40);
});

test('in a window without room for a cover the lyrics take the place of the details', async ({ context, page }) => {
  await page.setViewportSize({ width: 360, height: 420 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await expect(cover(sheet)).toBeHidden();
  await expect(sheet.getByRole('img', { name: /left/ })).toBeInViewport({ ratio: 1 });
  const play = await box(sheet.getByRole('button', { name: /^(Play|Pause)$/ }));
  await lyricsButton(sheet).click();
  await expect(sheet.getByText('Line 2 of the song')).toBeInViewport({ ratio: 1 });
  await expect(sheet.getByRole('img', { name: /left/ })).toBeInViewport({ ratio: 1 });
  expect(await box(sheet.getByRole('button', { name: /^(Play|Pause)$/ }))).toEqual(play);
  await lyricsButton(sheet).click();
  await expect(places(sheet).first()).toBeVisible();
});

test('lyrics are only loaded while the player shows them', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await lyricsButton(sheet).click();
  await expect(sheet.getByText('Line 2 of the song')).toBeVisible();
  const asked = server.lyrics;
  await page.keyboard.press('Escape');
  await expect(sheet).toHaveCount(0);
  await page.getByRole('main').getByRole('button', { name: /^Skip/ }).click();
  await expect(page.getByRole('button', { name: 'Expand Now Playing' })).toContainText('Moth Lantern');
  await page.waitForTimeout(500);
  expect(server.lyrics).toBe(asked);
});

test('with a text twice as large the days left stay 12 under the cover', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await page.addStyleTag({ content: 'html { font-size: 200% !important; }' });
  const [art, line] = [await box(cover(sheet)), await box(sheet.getByRole('img', { name: /left/ }))];
  expect(line.y - art.y - art.height).toBeCloseTo(12, 0);
});

const undo = (page: Page) => page.locator('[data-undo]').locator('..');
const apart = (a: { x: number; y: number; width: number; height: number }, b: typeof a) =>
  a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;

test('Undo in the full player is at most 448 wide, and on its side it leaves the song readable', async ({ context, page }) => {
  await page.setViewportSize({ width: 600, height: 600 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await places(sheet).first().click();
  let notice = await box(undo(page));
  expect(notice.width).toBeLessThanOrEqual(448);
  expect(notice.x + notice.width / 2).toBeCloseTo(300, 0);

  await page.setViewportSize({ width: 568, height: 320 });
  notice = await box(undo(page));
  const [title, art] = [await box(sheet.getByRole('heading')), await box(cover(sheet).locator('..'))];
  expect(notice.x).toBeCloseTo(20, 0);
  expect(notice.x + notice.width).toBeLessThanOrEqual(title.x);
  expect(notice.width).toBeCloseTo(art.width, 0);
  for (const place of await boxes(places(sheet))) expect(apart(notice, place)).toBe(true);
});

for (const [width, height, high] of [[320, 640, true], [360, 560, true], [600, 600, true], [390, 844, false], [1440, 900, false]] as const) {
  test(`Undo on Discover never covers the buttons of the next song at ${width} by ${height}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await openDiscover(context, page);
    const main = page.getByRole('main');
    const before = await boxes(places(main));
    await places(main).first().evaluate((button: HTMLElement) => button.click());
    await expect(main.getByText('Moth Lantern')).toBeVisible();
    await expect(undo(page)).toBeVisible();
    if (high) await expect(undo(page)).toHaveAttribute('data-high', 'true');
    // The notice comes up over 8 px.
    await page.waitForTimeout(300);
    const notice = await box(undo(page));
    expect(await boxes(places(main)), 'nothing moves for it').toEqual(before);
    for (const place of before) expect(apart(notice, place)).toBe(true);
    const bar = await box(page.getByRole('contentinfo'));
    if (high) expect(notice.y).toBeCloseTo(64, 0);
    else expect(notice.y + notice.height).toBeCloseTo(bar.y - 16, 0);
  });
}

test('closing a sheet closes the one on top and gives the focus back', async ({ context, page }) => {
  // A browser that tells the page about Back. The newest one that is left is asked first.
  await page.addInitScript(() => {
    const open: object[] = [];
    Object.assign(window, {
      goBack: () => (open.pop() as { onclose?: () => void } | undefined)?.onclose?.(),
      CloseWatcher: class {
        constructor() { open.push(this); }
        destroy() { if (open.includes(this)) open.splice(open.indexOf(this), 1); }
      },
    });
  });
  const goBack = () => page.evaluate(() => (window as unknown as { goBack: () => void }).goBack());
  await page.setViewportSize({ width: 390, height: 844 });
  await openDiscover(context, page);
  await openPlayer(page);
  await page.keyboard.press('Escape');
  const player = page.getByRole('dialog', { name: 'Now Playing' });
  await expect(player).toHaveCount(0);
  const song = page.getByRole('button', { name: 'Expand Now Playing' });
  await expect(song).toBeFocused();

  const devices = page.getByRole('dialog', { name: words('en')['player.connect_devices_aria']! });
  for (const close of [() => page.keyboard.press('Escape'), goBack]) {
    await song.focus();
    await page.keyboard.press('Enter');
    await expect(player).toBeFocused();
    const button = player.getByRole('button', { name: words('en')['player.connect_devices_aria']! });
    await button.focus();
    await page.keyboard.press('Enter');
    await expect(devices).toBeFocused();
    await close();
    await expect(devices).toHaveCount(0);
    await expect(player).toBeVisible();
    await expect(button).toBeFocused();

    const dots = player.getByRole('button', { name: 'More actions for Paper Lanterns' });
    await dots.focus();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('menu')).toBeVisible();
    await close();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(player).toBeVisible();
    await expect(dots).toBeFocused();

    await close();
    await expect(player).toHaveCount(0);
    await expect(song).toBeFocused();
  }
});

test('More names the song, says where it is and offers the library entries only for a song of the library', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const dots = sheet.getByRole('button', { name: 'More actions for Paper Lanterns' });
  const text = words('en');
  await dots.click();
  const menu = page.getByRole('menu');
  const head = page.locator('[data-menu-surface]').filter({ visible: true });
  await expect(head.getByText('Paper Lanterns').filter({ visible: true })).toHaveCount(1);
  await expect(head.getByText(`Static Harbor · ${text['player.not_on_this_device']}`).filter({ visible: true })).toHaveCount(1);
  const rest = [text['player.track_inspector'], text['track_row.go_to_album'], text['track_row.go_to_artist']];
  await expect(menu.getByRole('menuitem')).toHaveText(rest as string[]);
  await page.keyboard.press('Escape');

  await places(sheet).nth(2).click();
  await says(places(sheet), /^Remove$/, /^Favorite$/, /^Radio$/);
  await dots.click();
  await expect(menu.getByRole('menuitem')).toHaveText(
    [text['track_row.add_to_playlist'], text['player.share_track'], ...rest] as string[]);
});

test('on a phone on its side a soft edge says that there is more below the choices', async ({ context, page }) => {
  await page.setViewportSize({ width: 568, height: 320 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  const details = sheet.locator('.overflow-y-auto').filter({ has: page.locator('[data-decision]') });
  const mask = () => details.evaluate((node) => getComputedStyle(node).maskImage);
  await expect.poll(mask).toContain('gradient');
  await details.evaluate((node) => { node.scrollTop = node.scrollHeight; });
  await expect.poll(mask).toBe('none');
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(mask).toBe('none');
});

for (const [width, locale] of [[320, 'en'], [320, 'de'], [320, 'ru'], [360, 'de'], [360, 'ru']] as const) {
  test.describe(`the bar of a phone of ${width} px in ${locale}`, () => {
    test.use({ locale, viewport: { width, height: 640 } });

    test('the name of the song has room, and nothing moves from a new song to an own one or to none', async ({ context, page }) => {
      await openDiscover(context, page);
      const text = words(locale);
      const bar = page.getByRole('contentinfo').locator('.sm\\:hidden').filter({ has: page.locator('.bg-beet-leaf-solid') });
      const button = (name: string) => bar.getByRole('button', { name: text[`player.${name}`]! });
      const play = bar.locator('button.bg-beet-leaf-solid');
      // On the narrowest phones the button for devices is only in the full player.
      const fixed = async () => ({
        devices: await button('connect_devices_aria').count() ? await button('connect_devices_aria').boundingBox() : null,
        play: await play.boundingBox(),
      });
      const empty = await fixed();
      expect(empty.play!.x + empty.play!.width).toBeCloseTo(width - 14, 0);
      expect(empty.devices === null).toBe(width === 320);
      for (const says of ['player.ready_to_listen', 'player.mobile_idle_hint']) {
        const cut = await bar.getByText(text[says]!).evaluate((el) => el.scrollWidth - el.clientWidth);
        expect(cut, `${text[says]} is whole`).toBeLessThanOrEqual(0);
      }

      await page.getByRole('main').getByRole('button', { name: text['mix.card.play_aria']!.replace('{title}', 'Paper Lanterns') }).click();
      const [drop, keep] = [button('drop'), button('keep')];
      await expect(keep).toBeVisible();
      const name = bar.getByText('Paper Lanterns', { exact: true });
      const waiting = { ...(await fixed()), name: await name.boundingBox() };
      expect(waiting).toMatchObject(empty);
      expect(waiting.name!.width).toBeGreaterThanOrEqual(79.9);
      expect(waiting.name!.x + waiting.name!.width).toBeLessThanOrEqual((await box(drop)).x - 8);
      const heart = await box(keep);

      await keep.click();
      await expect(drop).toHaveCount(0);
      await expect(button('favorite_short')).toBeVisible();
      expect(await box(button('favorite_short'))).toEqual(heart);
      expect({ ...(await fixed()), name: await name.boundingBox() }).toEqual(waiting);
    });
  });
}

for (const [width, height] of [[768, 1000], [1440, 900]] as const) {
  test(`the wide card has the same room above and below at ${width} px`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await openDiscover(context, page, { reason: 'A long and winding reason that needs more than one line of the card on Discover, said once more' });
    const main = page.getByRole('main');
    const reason = main.getByText('A long and winding reason');
    await expect(reason).toHaveAttribute('title', /said once more/);
    expect((await box(reason)).height).toBeCloseTo(18, 0);
    const picture = await box(main.getByRole('button', { name: /^Play Paper Lanterns/ }));
    const card = await main.getByRole('button', { name: /^Play Paper Lanterns/ })
      .evaluate((node) => node.parentElement!.parentElement!.getBoundingClientRect().toJSON() as { y: number; height: number });
    const decision = await box(main.locator('[data-decision]').first());
    if (decision.y < picture.y + picture.height) {
      expect(Math.abs((decision.y - card.y) - (card.y + card.height - decision.y - decision.height))).toBeLessThanOrEqual(1);
      expect(card.height).toBeLessThanOrEqual(124);
    }
  });
}

for (const [width, locale] of [[320, 'en'], [390, 'en'], [390, 'ru'], [1440, 'ru']] as const) {
  test.describe(`${locale} at ${width} px`, () => {
    test.use({ locale, viewport: { width, height: 844 } });

    test('the page stays still when the first new song comes', async ({ context, page }) => {
      let come = () => {};
      await openDiscover(context, page, { reason: 'Late hours', picks: new Promise((resolve) => { come = resolve; }) });
      const loading = page.getByRole('status', { name: words(locale)['discover.loading_triage_aria']! });
      await expect(loading).toBeVisible();
      const before = await box(loading);
      come();
      await expect(places(page.getByRole('main'))).toHaveCount(3);
      const card = await places(page.getByRole('main')).first().evaluate((node) =>
        node.closest('.rounded-\\[14px\\]')!.getBoundingClientRect().toJSON() as { y: number; height: number });
      expect(card.y).toBeCloseTo(before.y, 0);
      expect(card.height).toBeCloseTo(before.height, 0);
    });
  });
}

test.describe('in German', () => {
  test.use({ locale: 'de', viewport: { width: 390, height: 844 } });

  test('a refusal speaks the language of the listener and is shown to its end', async ({ context, page }) => {
    const text = words('de');
    const said = (key: string) => page.getByText(
      text[key]!.replace('{title}', 'Paper Lanterns').replace('{error}', text['errors.try_again']!));
    const server = await openDiscover(context, page);
    const sheet = await openPlayer(page, 'de');
    server.refuses = true;
    await places(sheet).nth(2).click();
    await expect(said('player.keep_failed')).toBeVisible();
    expect(await said('player.keep_failed').evaluate((node) => node.scrollHeight - node.clientHeight)).toBeLessThanOrEqual(1);
    server.refuses = false;
    await page.waitForTimeout(700);
    await places(sheet).nth(2).click();
    await expect(places(sheet).nth(2)).toHaveAccessibleName(text['player.radio']!);
    server.refuses = true;
    await places(sheet).nth(1).click();
    await expect(said('player.favorite_failed')).toBeVisible();
  });
});
