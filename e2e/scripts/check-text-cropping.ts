// Standalone UX guard runner: audits all major routes across desktop (1280x800)
// and mobile (390x844, 375x812) viewports for excessively cropped text.
// Uses SPA client-side link navigation after initial hydration so the full
// multi-viewport sweep finishes in seconds.
//
// Usage (against a running dev-seeded stack on http://127.0.0.1:9766):
//   cd soulful/e2e && npm run check:cropping

import { chromium, type Page } from '@playwright/test';
import {
  formatTextCropReport,
  scanCroppedText,
  type TextCropReport,
} from '../helpers/text-truncation-guard.js';

const BASE_URL = process.env.BASE_URL ?? 'http://127.0.0.1:9766';

async function hydrate(page: Page, path = '/'): Promise<void> {
  await page.goto(`${BASE_URL}${path}`, { waitUntil: 'domcontentloaded' });
  await page.waitForSelector('main', { timeout: 25_000 });
  await page.waitForTimeout(1200);
}

async function navTo(page: Page, href: string, settleMs = 650): Promise<void> {
  const link = page.locator(`a[href="${href}"]:visible`).first();
  if ((await link.count()) > 0) {
    await link.click({ timeout: 4000 }).catch(() => {});
    await page.waitForTimeout(settleMs);
  } else {
    await hydrate(page, href);
  }
}

async function clickVisible(page: Page, selector: string, settleMs = 500): Promise<boolean> {
  const el = page.locator(`${selector}:visible`).first();
  if ((await el.count()) > 0) {
    await el.click({ timeout: 4000 }).catch(() => {});
    await page.waitForTimeout(settleMs);
    return true;
  }
  return false;
}

async function run(): Promise<void> {
  const browser = await chromium.launch({ headless: true });
  const reports: TextCropReport[] = [];

  try {
    // 1. Desktop (1280x800) — single WASM load + fast SPA navigation
    const dCtx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const dPage = await dCtx.newPage();
    await hydrate(dPage, '/');
    reports.push(await scanCroppedText(dPage, 'desktop-home'));

    for (const [label, href] of [
      ['desktop-discover', '/discover'],
      ['desktop-library', '/library'],
      ['desktop-mix', '/mix/winter_holiday'],
      ['desktop-activity', '/activity'],
      ['desktop-settings', '/settings'],
    ] as const) {
      await navTo(dPage, href);
      reports.push(await scanCroppedText(dPage, label));
    }

    // Play a discovery track on desktop Discover List + open Inspector
    await navTo(dPage, '/discover');
    await clickVisible(dPage, 'button:has-text("List")', 400);
    await clickVisible(dPage, 'main button[aria-label*="Play"]', 900);
    await clickVisible(dPage, 'footer button[aria-label*="Inspector"], footer button[title*="Inspector"]', 500);
    reports.push(await scanCroppedText(dPage, 'desktop-discover-playing-inspector'));
    await dCtx.close();

    // 2. Mobile (390x844 and narrow 375x812) — single WASM load per viewport
    for (const vp of [
      { name: 'mobile-390', width: 390, height: 844 },
      { name: 'mobile-375', width: 375, height: 812 },
    ]) {
      const mCtx = await browser.newContext({
        viewport: { width: vp.width, height: vp.height },
        isMobile: true,
        hasTouch: true,
      });
      const mPage = await mCtx.newPage();

      await hydrate(mPage, '/discover');
      reports.push(await scanCroppedText(mPage, `${vp.name}-discover-deck`));

      await clickVisible(mPage, 'button:has-text("List")', 400);
      await clickVisible(mPage, 'main button[aria-label*="Play"]', 900);
      reports.push(await scanCroppedText(mPage, `${vp.name}-discover-list-playing`));

      await navTo(mPage, '/library');
      reports.push(await scanCroppedText(mPage, `${vp.name}-library`));

      await navTo(mPage, '/settings');
      reports.push(await scanCroppedText(mPage, `${vp.name}-settings`));

      await mCtx.close();
    }
  } finally {
    await browser.close();
  }

  let totalSevere = 0;
  let totalWarnings = 0;
  for (const r of reports) {
    totalSevere += r.severe.length;
    totalWarnings += r.warnings.length;
    console.log(formatTextCropReport(r));
  }

  console.log(`\nSummary: ${totalSevere} severe, ${totalWarnings} warnings across ${reports.length} views.`);
  if (totalSevere > 0) {
    process.exitCode = 1;
  }
}

run().catch((err) => {
  console.error(err);
  process.exit(1);
});
