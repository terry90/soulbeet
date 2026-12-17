// Standalone UX guard runner: audits all major routes across desktop (1280x800),
// tablet (768x1024), and mobile (390x844, 360x640; plus 375x812 with --all-viewports)
// viewports for excessively cropped, overflowing, or overlapping text.
// Uses SPA client-side link navigation after initial hydration so the full
// multi-viewport sweep finishes in seconds.
//
// Usage (against a running dev-seeded stack on http://127.0.0.1:9766):
//   cd soulful/e2e && npm run check:cropping
//   SOULBEET_E2E_LOCALE=fr npm run check:cropping
//   SOULBEET_E2E_LOCALE=pseudo npm run check:cropping -- --all-viewports

import { chromium, type Browser, type BrowserContext, type Page } from '@playwright/test';
import {
  formatTextCropReport,
  scanCroppedText,
  type TextCropReport,
  type TextCropScanOptions,
} from '../helpers/text-truncation-guard.js';

const BASE_URL = process.env.BASE_URL ?? 'http://127.0.0.1:9766';
const E2E_LOCALE = (process.env.SOULBEET_E2E_LOCALE ?? 'en').trim() || 'en';
const ALL_VIEWPORTS = process.argv.includes('--all-viewports');
const DETECT_PSEUDO =
  process.argv.includes('--pseudo') ||
  process.env.SOULBEET_E2E_PSEUDO === '1' ||
  E2E_LOCALE.toLowerCase() === 'pseudo' ||
  E2E_LOCALE.toLowerCase() === 'en-xa';

function resolveBrowserLocale(locale: string): string {
  const lower = locale.toLowerCase();
  if (lower === 'pseudo') return 'en-US';
  if (/^[a-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(locale)) return locale;
  return 'en-US';
}

const BROWSER_LOCALE = resolveBrowserLocale(E2E_LOCALE);
const SCAN_OPTIONS: TextCropScanOptions = {
  detectPseudoTruncation: DETECT_PSEUDO,
};

interface ViewportPreset {
  name: string;
  width: number;
  height: number;
  layout: 'wide' | 'mobile';
  isMobile?: boolean;
  hasTouch?: boolean;
}

const DEFAULT_VIEWPORTS: ViewportPreset[] = [
  { name: 'desktop-1280', width: 1280, height: 800, layout: 'wide' },
  { name: 'tablet-768', width: 768, height: 1024, layout: 'wide' },
  { name: 'mobile-390', width: 390, height: 844, layout: 'mobile', isMobile: true, hasTouch: true },
  { name: 'mobile-360', width: 360, height: 640, layout: 'mobile', isMobile: true, hasTouch: true },
];

const EXTRA_VIEWPORTS: ViewportPreset[] = [
  { name: 'mobile-375', width: 375, height: 812, layout: 'mobile', isMobile: true, hasTouch: true },
];

async function createLocalizedContext(
  browser: Browser,
  vp: ViewportPreset,
): Promise<BrowserContext> {
  const ctx = await browser.newContext({
    viewport: { width: vp.width, height: vp.height },
    locale: BROWSER_LOCALE,
    isMobile: vp.isMobile ?? false,
    hasTouch: vp.hasTouch ?? false,
  });
  await ctx.addInitScript((loc: string) => {
    try {
      window.localStorage.setItem('soulbeet_locale', loc);
    } catch {
      // Ignore opaque origins prior to navigation.
    }
  }, E2E_LOCALE);
  return ctx;
}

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

async function clickFirstVisible(
  page: Page,
  selectors: readonly string[],
  settleMs = 500,
): Promise<boolean> {
  for (const selector of selectors) {
    const el = page.locator(`${selector}:visible`).first();
    if ((await el.count()) > 0) {
      const clicked = await el
        .click({ timeout: 4000 })
        .then(() => true)
        .catch(() => false);
      if (clicked) {
        await page.waitForTimeout(settleMs);
        return true;
      }
    }
  }
  return false;
}

// Locale-agnostic selectors with English attribute fallbacks only as last resort.
const DISCOVER_SECONDARY_TAB_SELECTORS = [
  'main [role="tablist"] [role="tab"][aria-selected="false"]',
  'main [data-testid="discover-list-toggle"]',
] as const;

const DISCOVER_PLAY_SELECTORS = [
  'main button[type="button"]:has(img)',
  'main article[data-mix-sleeve-host="true"] button.rounded-full:not([disabled])',
  'main button[aria-label*="Play"]',
] as const;

const FOOTER_INSPECTOR_SELECTORS = [
  'footer button[title*="(I)"]',
  'footer button[aria-pressed="false"]:last-of-type',
  'footer button[aria-label*="Inspector"]',
  'footer button[title*="Inspector"]',
] as const;

async function sweepWideViewport(
  page: Page,
  vpName: string,
  reports: TextCropReport[],
): Promise<void> {
  await hydrate(page, '/');
  reports.push(await scanCroppedText(page, `${vpName}-home`, SCAN_OPTIONS));

  for (const [suffix, href] of [
    ['discover', '/discover'],
    ['library', '/library'],
    ['mix', '/mix/winter_holiday'],
    ['activity', '/activity'],
    ['settings', '/settings'],
  ] as const) {
    await navTo(page, href);
    reports.push(await scanCroppedText(page, `${vpName}-${suffix}`, SCAN_OPTIONS));
  }

  // Exercise interactive Discover tab/playback + Track Inspector drawer
  await navTo(page, '/discover');
  await clickFirstVisible(page, DISCOVER_SECONDARY_TAB_SELECTORS, 400);
  await clickFirstVisible(page, DISCOVER_PLAY_SELECTORS, 900);
  await clickFirstVisible(page, FOOTER_INSPECTOR_SELECTORS, 500);
  reports.push(await scanCroppedText(page, `${vpName}-discover-playing-inspector`, SCAN_OPTIONS));
}

async function sweepMobileViewport(
  page: Page,
  vpName: string,
  reports: TextCropReport[],
): Promise<void> {
  await hydrate(page, '/discover');
  reports.push(await scanCroppedText(page, `${vpName}-discover`, SCAN_OPTIONS));

  await clickFirstVisible(page, DISCOVER_SECONDARY_TAB_SELECTORS, 400);
  await clickFirstVisible(page, DISCOVER_PLAY_SELECTORS, 900);
  reports.push(await scanCroppedText(page, `${vpName}-discover-playing`, SCAN_OPTIONS));

  for (const [suffix, href] of [
    ['library', '/library'],
    ['activity', '/activity'],
    ['settings', '/settings'],
  ] as const) {
    await navTo(page, href);
    reports.push(await scanCroppedText(page, `${vpName}-${suffix}`, SCAN_OPTIONS));
  }
}

async function run(): Promise<void> {
  const viewports = ALL_VIEWPORTS
    ? [...DEFAULT_VIEWPORTS, ...EXTRA_VIEWPORTS]
    : DEFAULT_VIEWPORTS;

  console.log(
    `Running text-truncation audit (locale=${E2E_LOCALE}, browserLocale=${BROWSER_LOCALE}, pseudoCheck=${DETECT_PSEUDO}, viewports=${viewports.map((v) => `${v.width}x${v.height}`).join(',')})`,
  );

  const browser = await chromium.launch({ headless: true });
  const reports: TextCropReport[] = [];

  try {
    for (const vp of viewports) {
      const ctx = await createLocalizedContext(browser, vp);
      const page = await ctx.newPage();
      try {
        if (vp.layout === 'wide') {
          await sweepWideViewport(page, vp.name, reports);
        } else {
          await sweepMobileViewport(page, vp.name, reports);
        }
      } finally {
        await ctx.close();
      }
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
