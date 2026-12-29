// The full player of a phone: one margin for everything, the lyrics in the box of the cover, where
// Undo stands, and which sheet closes and who gets the focus then.

import { expect, type Locator, type Page, test } from '@playwright/test';
import { boxes, cover, openDiscover, openPlayer, places, pressUntil, says, standingBelow, words } from '../helpers/discover.js';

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
  [639, 800, 'ru'],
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

/** How far all rows of the first line stand inside the part that is not faded. The letters begin 5 px inside a row. */
const clearOfTheEdges = (line: Locator) => line.locator('..').evaluate((node) => {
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
  return Math.min(words.top - own.top - clear[0]!, own.top + clear[1]! - words.bottom) + 5;
});

// Low upright windows: an old phone with the bars of the browser, a small one, half a screen.
for (const [width, height, locale] of [
  [360, 560, 'en'], [375, 553, 'en'], [375, 553, 'es'], [360, 512, 'en'], [360, 420, 'en'], [320, 400, 'ru'],
] as const) {
  test.describe(`a window of ${width} by ${height} in ${locale}`, () => {
    test.use({ locale, viewport: { width, height } });

    test('a sung line of two rows is whole and everything below the song can be reached', async ({ context, page }) => {
      await openDiscover(context, page);
      await page.route('**/api/client/lyrics?*', (route) => route.fulfill({ json: [{
        lang: 'eng', synced: true, lines: Array.from({ length: 30 }, (_, i) => ({ start_ms: i * 20_000, text: `Line ${i + 1} of the song is long enough for two rows` })),
      }] }));
      const sheet = await openPlayer(page, locale);
      const play = sheet.locator('button.bg-beet-leaf-solid');
      const stands = await box(play);
      await lyricsButton(sheet, locale).click();
      const line = sheet.getByRole('button', { name: /^Line 1 of/ });
      await expect(line).toBeVisible();
      expect((await box(line)).height, 'two rows').toBeGreaterThan(40);
      await expect.poll(() => clearOfTheEdges(line)).toBeGreaterThanOrEqual(0);
      expect(await box(play), 'Play stays').toEqual(stands);

      const parts = [
        sheet.getByRole('heading', { name: 'Paper Lanterns' }), sheet.getByRole('slider').first(),
        ...[0, 1, 2].map((at) => places(sheet).nth(at)), sheet.getByRole('radio').nth(2),
      ];
      let before = 0;
      for (const part of parts) {
        const at = await part.evaluate((node) => {
          let up = node.parentElement!;
          while (!/auto|scroll/.test(getComputedStyle(up).overflowY)) up = up.parentElement!;
          return node.getBoundingClientRect().y + up.scrollTop;
        });
        expect(at, 'in the same order').toBeGreaterThanOrEqual(before - 1);
        before = at;
        await part.scrollIntoViewIfNeeded();
        await expect(part).toBeInViewport({ ratio: 0.99 });
        expect((await box(part)).y).toBeLessThan(stands.y);
      }
      await lyricsButton(sheet, locale).click();
      await expect(line).toHaveCount(0);
      expect(await box(play)).toEqual(stands);
    });
  });
}

test('lyrics are only loaded while the player shows them', async ({ context, page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const server = await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await lyricsButton(sheet).click();
  await expect(sheet.getByText('Line 2 of the song')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(sheet).toHaveCount(0);
  const [skip, bar] = [page.getByRole('main').getByRole('button', { name: /^Skip/ }), page.getByRole('button', { name: 'Expand Now Playing' })];
  for (const title of ['Moth Lantern', 'Copper Rooms']) {
    await skip.click();
    await expect(bar).toContainText(title);
  }
  // When the third song is asked for, a request for the second one would have been long before.
  await bar.click();
  await lyricsButton(sheet).click();
  await expect.poll(() => server.lyrics.at(-1)).toBe('s2');
  expect(server.lyrics).toEqual(['s0', 's2']);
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

/** A notice comes up over 8 px. */
async function atRest(notice: Locator) {
  await notice.evaluate((node) => Promise.all(node.getAnimations().map((animation) => animation.finished)));
  return box(notice);
}

test('Undo in the full player is at most 448 wide, and on its side it leaves the song readable', async ({ context, page }) => {
  await page.setViewportSize({ width: 600, height: 600 });
  await openDiscover(context, page);
  const sheet = await openPlayer(page);
  await places(sheet).first().click();
  let notice = await atRest(undo(page));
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

for (const [width, height, high] of [[320, 640, true], [360, 560, false], [600, 600, true], [390, 844, false], [1440, 900, false]] as const) {
  test(`Undo on Discover never covers the buttons of the next song at ${width} by ${height}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await openDiscover(context, page);
    const main = page.getByRole('main');
    const before = await boxes(places(main));
    await places(main).first().evaluate((button: HTMLElement) => button.click());
    await expect(main.getByText('Moth Lantern')).toBeVisible();
    await expect(undo(page)).toBeVisible();
    if (high) await expect(undo(page).locator('..')).toHaveAttribute('data-high', 'true');
    const notice = await atRest(undo(page));
    expect(await boxes(places(main)), 'nothing moves for it').toEqual(before);
    for (const place of before) expect(apart(notice, place)).toBe(true);
    const bar = await box(page.getByRole('contentinfo'));
    if (high) expect(notice.y).toBeCloseTo(64, 0);
    else expect(notice.y + notice.height).toBeCloseTo(bar.y - 16, 0);
  });
}

for (const [width, height] of [[320, 640], [600, 600], [390, 844]] as const) {
  test(`a refusal on Discover never covers Undo at ${width} by ${height}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    const server = await openDiscover(context, page);
    const main = page.getByRole('main');
    await places(main).first().evaluate((button: HTMLElement) => button.click());
    await expect(main.getByText('Moth Lantern')).toBeVisible();
    const stands = await atRest(undo(page));
    server.refuses = true;
    const said = page.locator('#soulbeet-notice');
    await pressUntil(places(main).nth(2), said);
    const refusal = await atRest(said);
    expect(await box(undo(page)), 'Undo does not move').toEqual(stands);
    expect(apart(refusal, stands), JSON.stringify({ refusal, stands })).toBe(true);
    if (stands.y < height / 2) {
      expect(refusal.y, 'the refusal stands 8 below').toBeCloseTo(stands.y + stands.height + 8, 0);
      expect(refusal.width, 'it is as wide as Undo').toBeCloseTo(stands.width, 0);
    }
  });
}

// Phones on their side with the bar of the browser. There is not always a place that is free.
for (const [width, height] of [[844, 330], [915, 350], [568, 320]] as const) {
  test(`however far Discover is scrolled, Undo hides as little of the buttons as it can at ${width} by ${height}`, async ({ context, page }) => {
    await page.setViewportSize({ width, height });
    await openDiscover(context, page);
    const main = page.getByRole('main');
    const row = main.locator('[data-decision]').first();
    const scroll = (to: number) => row.evaluate((node, to) => {
      let up = node.parentElement!;
      while (up.parentElement && !(/auto|scroll/.test(getComputedStyle(up).overflowY) && up.scrollHeight > up.clientHeight)) up = up.parentElement;
      up.scrollTop = to;
      return up.scrollTop;
    }, to);
    const bar = await box(page.getByRole('contentinfo'));
    let free = 0;
    for (let to = 0; await scroll(to) >= to - 1 && (await box(row)).y > 60; to += 24) {
      // Not a real press, that would scroll the page.
      await expect(async () => {
        await places(main).first().evaluate((button: HTMLElement) => button.click());
        await expect(undo(page)).toBeVisible({ timeout: 300 });
      }).toPass();
      const [notice, buttons] = [await atRest(undo(page)), await box(row)];
      const hidden = (y: number) => (apart(notice, { ...buttons, y: notice.y }) ? 0
        : Math.max(0, Math.min(y + notice.height + 8, buttons.y + buttons.height) - Math.max(y - 8, buttons.y)));
      const least = Math.min(hidden(64), hidden(bar.y - 16 - notice.height));
      expect(hidden(notice.y), `scrolled ${to}: ${JSON.stringify({ notice, buttons })}`).toBeLessThanOrEqual(least + 1);
      if (least === 0) free += 1;
      await undo(page).getByRole('button').click();
      await expect(undo(page)).toHaveCount(0);
      await expect(main.getByText('Paper Lanterns')).toBeVisible();
    }
    expect(free).toBeGreaterThan(0);
  });
}

for (const [width, height, locale, title] of [
  [568, 320, 'en', 'Winter Nocturne'], [568, 320, 'de', 'Winter Nocturne'], [568, 320, 'fr', 'Winter Nocturne'],
  [568, 320, 'es', 'Winter Nocturne'], [568, 320, 'ru', 'Winter Nocturne'], [480, 320, 'ru', 'Winter Nocturne'],
  [568, 320, 'de', 'The Lights Across the Water All Night Long and Then Some More of Them'],
] as const) {
  test.describe(`a phone on its side with ${width} px in ${locale}`, () => {
    test.use({ locale, viewport: { width, height } });

    test(`Undo names "${title.slice(0, 15)}" in whole rows`, async ({ context, page }) => {
      await openDiscover(context, page, { title });
      const sheet = await openPlayer(page, locale, title);
      await places(sheet).first().click();
      await atRest(undo(page));
      const says = undo(page).locator('p');
      await expect(says).toHaveText(words(locale)['undo.dropped']!.replace('{title}', title));
      const rows = await says.evaluate((node) => {
        const { paddingTop, paddingBottom } = getComputedStyle(node);
        return { shown: node.clientHeight / 20, all: node.scrollHeight / 20, padding: paddingTop + paddingBottom };
      });
      expect(rows.padding, 'no further row shows in the padding').toBe('0px0px');
      expect(rows.shown).toBe(Math.min(rows.all, 3));
      if (title === 'Winter Nocturne') expect(rows.all, 'the name is whole').toBeLessThanOrEqual(3);
      const [text, button, notice, art] = [
        await box(says), await box(undo(page).getByRole('button')), await box(undo(page)), await box(cover(sheet).locator('..')),
      ];
      expect(button.y, 'the button stands under the words').toBeGreaterThanOrEqual(text.y + text.height);
      expect(button.height).toBeGreaterThanOrEqual(44);
      expect(notice.x + notice.width).toBeLessThanOrEqual(art.x + art.width + 1);
      for (const place of await boxes(places(sheet))) expect(apart(notice, place)).toBe(true);
    });
  });
}

for (const [width, height, locale] of [
  [390, 844, 'de'], [320, 568, 'ru'], [390, 844, 'en'], [568, 320, 'en'], [568, 320, 'de'],
] as const) {
  test.describe(`the full player of ${width} px in ${locale}`, () => {
    test.use({ locale, viewport: { width, height } });

    test('a refusal stands below Undo, which stays where it is', async ({ context, page }) => {
      const server = await openDiscover(context, page);
      const sheet = await openPlayer(page, locale);
      await places(sheet).first().click();
      await expect(sheet.getByRole('heading', { name: 'Moth Lantern' })).toBeVisible();
      const stands = await atRest(undo(page));
      server.refuses = true;
      const said = page.locator('#soulbeet-notice');
      await pressUntil(places(sheet).nth(2), said);
      await expect(said).toContainText('Moth Lantern');
      const refusal = await atRest(said);
      expect(await box(undo(page)), 'Undo does not move').toEqual(stands);
      expect(refusal.y, 'the refusal stands 8 below').toBeCloseTo(stands.y + stands.height + 8, 0);
      expect(refusal.x, 'it begins with Undo').toBeCloseTo(stands.x, 0);
      expect(refusal.width, 'it is as wide as Undo').toBeCloseTo(stands.width, 0);
      expect(refusal.y + refusal.height, 'it is whole').toBeLessThanOrEqual(height);
      for (const place of await boxes(places(sheet))) expect(apart(refusal, place), 'it covers no choice').toBe(true);
    });
  });
}

test('the player closes when the window is wide enough for the bar, and Back is free again', async ({ context, page }) => {
  await page.addInitScript(() => {
    const open: object[] = [];
    Object.assign(window, {
      waiting: () => open.length,
      CloseWatcher: class {
        constructor() { open.push(this); }
        destroy() { if (open.includes(this)) open.splice(open.indexOf(this), 1); }
      },
    });
  });
  const waiting = () => page.evaluate(() => (window as unknown as { waiting: () => number }).waiting());
  await page.setViewportSize({ width: 390, height: 844 });
  await openDiscover(context, page);
  await openPlayer(page);
  expect(await waiting()).toBe(1);
  await page.setViewportSize({ width: 639, height: 400 });
  await expect(page.getByRole('dialog', { name: 'Now Playing' })).toBeVisible();
  await page.setViewportSize({ width: 844, height: 390 });
  await expect(page.getByRole('dialog', { name: 'Now Playing', includeHidden: true })).toHaveCount(0);
  await expect.poll(waiting).toBe(0);
});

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

  const devices = page.getByRole('dialog', { name: words('en')['player.devices_title']! });
  for (const close of [() => page.keyboard.press('Escape'), goBack]) {
    await song.focus();
    await page.keyboard.press('Enter');
    await expect(player).toBeFocused();
    const button = player.getByRole('button', { name: words('en')['player.devices_title']! });
    await button.focus();
    await page.keyboard.press('Enter');
    await expect(devices.locator('[data-devices-close]')).toBeFocused();
    // The browser itself closes this one, for Back as for Escape.
    await page.keyboard.press('Escape');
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

for (const [width, locale] of [
  [320, 'en'], [320, 'de'], [320, 'ru'], [360, 'de'], [360, 'ru'], [411, 'es'], [412, 'es'], [415, 'es'], [416, 'es'],
] as const) {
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
        devices: await button('devices_title').count() ? await button('devices_title').boundingBox() : null,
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

for (const [width, reason] of [[900, true], [1280, true], [1440, true], [900, false], [1440, false]] as const) {
  test(`the wide card has the cover, the words and the buttons on one middle at ${width} px ${reason ? 'with' : 'without'} a reason`, async ({ context, page }) => {
    await page.setViewportSize({ width, height: 900 });
    const why = 'A long and winding reason that needs more than one line of the card on Discover, said once more';
    await openDiscover(context, page, reason ? { reason: why } : {});
    const main = page.getByRole('main');
    const art = main.getByRole('button', { name: /^Play Paper Lanterns/ });
    const picture = await box(art);
    const card = await art.evaluate((node) => node.parentElement!.parentElement!.getBoundingClientRect().toJSON() as { y: number; height: number });
    const wordsAt = await art.evaluate((node) => {
      const lines = Array.from(node.nextElementSibling!.children).filter((line) => line.getBoundingClientRect().height > 0);
      const [first, last] = [lines[0]!.getBoundingClientRect(), lines.at(-1)!.getBoundingClientRect()];
      return { y: first.y, height: last.bottom - first.y };
    });
    const buttons = await box(main.locator('[data-decision]').first());
    expect(card.height).toBeCloseTo(110, 0);
    expect(picture.y - card.y, 'above the cover').toBeCloseTo(17, 0);
    expect(card.y + card.height - picture.y - picture.height, 'below the cover').toBeCloseTo(17, 0);
    expect(wordsAt.height).toBeCloseTo(reason ? 76 : 58, 0);
    const middle = picture.y + picture.height / 2;
    expect(wordsAt.y + wordsAt.height / 2).toBeCloseTo(middle, 0);
    expect(buttons.y + buttons.height / 2).toBeCloseTo(middle, 0);
    if (reason) {
      const line = main.getByText('A long and winding reason');
      await expect(line).toHaveAttribute('title', /said once more/);
      expect((await box(line)).height).toBeCloseTo(18, 0);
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
      text[key]!.replace('{title}', 'Paper Lanterns').replace('{error}', text['errors.try_again']!)
        .replace('{reason}', text['player.heart_reason_refused']!));
    const server = await openDiscover(context, page);
    const sheet = await openPlayer(page, 'de');
    const button = (key: string) => sheet.getByRole('button', { name: text[key]!, exact: true });
    const keep = button('player.keep');
    const favorite = button('player.favorite_short');
    const radio: string[] = [];
    page.on('request', (request) => {
      if (new URL(request.url()).pathname === '/api/radio/start') radio.push(request.method());
    });
    server.refuses = true;
    await keep.click();
    await expect(said('player.keep_failed')).toBeVisible();
    expect(await said('player.keep_failed').evaluate((node) => node.scrollHeight - node.clientHeight)).toBeLessThanOrEqual(1);
    server.refuses = false;
    // Radio takes Keep's place after the save. A retry must never press it.
    await pressUntil(keep, favorite);
    await expect(button('player.radio')).toBeVisible();
    // After a 500 a heart waits and is sent again.
    server.refuses = 409;
    await favorite.click();
    await expect(said('player.heart_add_failed')).toBeVisible();
    expect(server.asked).toEqual(['keep s0', 'keep s0', 'star s0']);
    expect(radio).toEqual([]);
  });
});
