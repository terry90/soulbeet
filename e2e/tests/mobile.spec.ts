// Mobile interaction coverage (Pixel 7 emulation, touch enabled). Guards tap
// handling on the download icon and source picker so the UI stays responsive
// on phones.

import { expect, test } from '@playwright/test';
import {
  downloadTrackRow,
  freshSession,
  performSearch,
  searchTrackSources,
  shellPositions,
} from '../helpers/app.js';
import { expectFileAppears, importedTrackPath } from '../helpers/files.js';
import { assertNoExcessiveTextCropping } from '../helpers/text-truncation-guard.js';
import { foglight } from '../fixtures/dataset.js';

test.describe.configure({ timeout: 180_000 });

test('taps a track to download it', async ({ context, page }) => {
  const { folder } = await freshSession(context, page, 'mobile-tap');

  await performSearch(page, foglight.title, 'TRACK');
  const row = page.locator('li').filter({ hasText: foglight.title }).first();
  await downloadTrackRow(row, { tap: true });

  // The page must stay responsive while the pipeline runs: this used to
  // freeze when a dropped-signal write panicked the WASM runtime.
  await page.getByRole('button', { name: 'Active transfers drawer' }).tap();
  await expect(page.getByTestId('downloads-drawer-panel').getByRole('heading', { name: 'Transfers' })).toBeVisible();

  const imported = importedTrackPath(
    folder.name,
    foglight.artist,
    foglight.title,
    foglight.tracks[0]!.title,
    'flac',
  );
  await expectFileAppears(imported, 120_000);
});

test('taps search sources to open download options and returns to catalog', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'mobile-sources');

  await performSearch(page, 'Paper Lanterns', 'TRACK');
  const row = page.locator('li').filter({ hasText: 'Paper Lanterns' }).first();
  await searchTrackSources(row, { tap: true });

  await expect(page.getByText('Download Options')).toBeVisible();
  await page.getByRole('button', { name: 'Back' }).tap();
  await expect(page.getByRole('heading', { name: 'Catalog', exact: true })).toBeVisible();
});

test('shows 5-tab mobile nav and opens Settings from the top bar gear', async ({
  context,
  page,
}) => {
  await freshSession(context, page, 'mobile-nav');

  const mobileNav = page.getByRole('navigation', { name: 'Mobile navigation' });
  await expect(mobileNav).toBeVisible();
  await expect(mobileNav.getByRole('link')).toHaveCount(5);
  for (const label of ['Home', 'Search', 'Library', 'Discover', 'Activity']) {
    await expect(mobileNav.getByRole('link', { name: label, exact: true })).toBeVisible();
  }
  await expect(mobileNav.getByRole('link', { name: 'Settings' })).toHaveCount(0);

  // Regression guard for #188: shell must be viewport-pinned (not 100vh flow),
  // head must emit a single viewport-fit=cover meta tag, and mobile nav must stay
  // fully inside the visible viewport before and after tab switches.
  const viewportMetas = await page.evaluate(() =>
    Array.from(document.querySelectorAll('meta[name="viewport"]')).map(
      (m) => m.getAttribute('content') ?? '',
    ),
  );
  expect(viewportMetas).toHaveLength(1);
  expect(viewportMetas[0]).toContain('viewport-fit=cover');

  const assertMobileNavInViewport = async () => {
    const metrics = await page.evaluate(() => {
      const nav = document.querySelector('nav[aria-label="Mobile navigation"]');
      const rect = nav?.getBoundingClientRect();
      const shell = nav?.parentElement;
      return {
        innerHeight: window.innerHeight,
        shellPosition: shell ? getComputedStyle(shell).position : '',
        top: rect?.top ?? -1,
        bottom: rect?.bottom ?? -1,
        height: rect?.height ?? 0,
      };
    });
    expect(metrics.shellPosition).toBe('fixed');
    expect(metrics.height).toBeGreaterThanOrEqual(58);
    expect(metrics.top).toBeGreaterThan(0);
    expect(metrics.bottom).toBeLessThanOrEqual(metrics.innerHeight + 1);
  };
  await assertMobileNavInViewport();

  const settingsGear = page.locator('header a[href="/settings"][aria-label="Settings"]');
  await expect(settingsGear).toBeVisible();
  await settingsGear.tap();
  await expect(page).toHaveURL(/\/settings$/);
  await expect(page.getByRole('heading', { name: 'Settings', exact: true })).toBeVisible();
  await assertMobileNavInViewport();

  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);

  // UX guard: fail if any primary title, heading, tab, or action button is severely cropped on mobile.
  await assertNoExcessiveTextCropping(page, 'mobile-settings');
  const picker = page.getByRole('combobox', { name: 'Settings sections' });
  await expect(picker.locator('option')).toHaveText([
    'General', 'My Library', 'Discovery', 'Account', 'Advanced',
  ]);
  await expect(page.getByRole('tablist')).toHaveCount(0);
  await picker.focus();
  // Discovery is last: opening or closing a mix moves focus to its row a moment later.
  for (const section of ['library', 'account', 'advanced', 'discovery']) {
    await picker.selectOption(section);
    await expect(page.locator(`#settings-panel-${section}`)).toBeVisible();
    await expect(picker).toBeFocused();
    await assertNoExcessiveTextCropping(page, `mobile-settings-${section}`);
    if (section === 'discovery') {
      const history = page.getByRole('button', { name: /Include Discovery previews in listening history/ });
      const status = history.getByText('Off', { exact: true });
      const lines = await status.evaluate(
        (el) => el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight),
      );
      expect(lines).toBeCloseTo(1, 0);
      const row = page.getByRole('button', { name: 'Fresh Picks', exact: true });
      const positions = await shellPositions(page);
      await row.tap();
      await expect(row).toHaveAttribute('aria-expanded', 'true');
      await expect(picker).toHaveValue('discovery');
      await expect(page.locator('#discovery-tracks')).toBeEditable();
      await assertNoExcessiveTextCropping(page, 'mobile-settings-mix');
      expect(await shellPositions(page)).toEqual(positions);
      await row.tap();
      await expect(row).toHaveAttribute('aria-expanded', 'false');
      expect(await shellPositions(page)).toEqual(positions);
    }
  }
  await picker.selectOption('advanced');
  await page.locator('#settings-focus-history').tap();
  await expect(page.getByRole('switch', { name: 'Include Discovery previews in listening history' })).toBeVisible();
  await assertNoExcessiveTextCropping(page, 'mobile-settings-history');
  await assertMobileNavInViewport();
  await page.getByRole('navigation', { name: 'Mobile navigation' }).getByRole('link', { name: 'Discover', exact: true }).tap();
  await expect(page.getByRole('heading', { name: 'Discover', exact: true })).toBeVisible();
  await assertMobileNavInViewport();
  await assertNoExcessiveTextCropping(page, 'mobile-discover');
});
