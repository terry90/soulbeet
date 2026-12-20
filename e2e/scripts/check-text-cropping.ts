// Standalone UX guard runner: audits all major routes across desktop (1280x800),
// tablet (768x1024), and mobile (390x844, 360x640, plus 320x640 and 375x812 with --all-viewports)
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
  type CroppedTextIssue,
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
  E2E_LOCALE.toLowerCase() === 'en-xa' ||
  E2E_LOCALE.toLowerCase() === 'en-x-pseudo';

function resolveBrowserLocale(locale: string): string {
  const lower = locale.toLowerCase();
  if (lower === 'pseudo' || lower === 'en-x-pseudo') return 'en-US';
  if (/^[a-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(locale)) return locale;
  return 'en-US';
}

function expectedDocumentLang(locale: string, detectPseudo: boolean): string {
  if (detectPseudo) return 'en-x-pseudo';
  const normalized = locale.trim().replace(/_/g, '-').toLowerCase();
  const primary = normalized.split('-')[0];
  return primary || 'en';
}

function withPseudoQuery(path: string): string {
  if (!DETECT_PSEUDO || /[?&]lang=/.test(path)) return path;
  return `${path}${path.includes('?') ? '&' : '?'}lang=pseudo`;
}

const BROWSER_LOCALE = resolveBrowserLocale(E2E_LOCALE);
const EXPECTED_DOC_LANG = expectedDocumentLang(E2E_LOCALE, DETECT_PSEUDO);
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
  { name: 'mobile-320', width: 320, height: 640, layout: 'mobile', isMobile: true, hasTouch: true },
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

async function verifyDocumentLocale(page: Page, targetPath: string): Promise<void> {
  const actualLang = await page.evaluate(() =>
    (document.documentElement.lang || '').trim().toLowerCase(),
  );
  if (actualLang !== EXPECTED_DOC_LANG) {
    throw new Error(
      `Locale verification failed on ${targetPath}: expected <html lang="${EXPECTED_DOC_LANG}">, got "${actualLang || '(empty)'}"`,
    );
  }
}

async function hydrate(page: Page, path = '/'): Promise<void> {
  const targetPath = withPseudoQuery(path);
  await page.goto(`${BASE_URL}${targetPath}`, { waitUntil: 'domcontentloaded' });
  await page.waitForSelector('main', { timeout: 25_000 });
  await page.waitForTimeout(1200);
  // Auto-login can replace the query before the account locale has loaded.
  if (DETECT_PSEUDO && await page.locator('html').getAttribute('lang') !== EXPECTED_DOC_LANG) {
    if (path !== '/settings') await page.locator('a[href="/settings"]:visible').first().click();
    await page.locator('#web-settings-language').click();
    await page.getByRole('option', { name: /Pseudo/ }).click();
    if (path !== '/settings') await page.goBack();
    await page.waitForURL((url) => url.pathname === path);
  }
  await verifyDocumentLocale(page, targetPath);
}

async function navTo(page: Page, href: string, settleMs = 650): Promise<void> {
  const link = page.locator(`a[href="${href}"]:visible`).first();
  if ((await link.count()) > 0) {
    await link.click({ timeout: 4000 });
    await page.waitForTimeout(settleMs);
    await verifyDocumentLocale(page, href);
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

function issueKey(issue: CroppedTextIssue): string {
  return `${issue.severity}|${issue.tag}|${issue.role}|${issue.text}|${issue.reason}`;
}

async function scanWithScroll(
  page: Page,
  label: string,
  options: TextCropScanOptions,
): Promise<TextCropReport> {
  const baseReport = await scanCroppedText(page, label, options);
  const seen = new Set<string>([
    ...baseReport.severe.map(issueKey),
    ...baseReport.warnings.map(issueKey),
  ]);

  const scrollMeta = await page.evaluate(() => {
    const main = document.querySelector('main');
    if (main instanceof HTMLElement && main.scrollHeight > main.clientHeight + 80) {
      return {
        useMain: true,
        scrollHeight: main.scrollHeight,
        clientHeight: main.clientHeight,
      };
    }
    const root = document.scrollingElement;
    if (root && root.scrollHeight > root.clientHeight + 80) {
      return {
        useMain: false,
        scrollHeight: root.scrollHeight,
        clientHeight: root.clientHeight,
      };
    }
    return null;
  });

  if (!scrollMeta) {
    return baseReport;
  }

  const maxScroll = Math.max(0, scrollMeta.scrollHeight - scrollMeta.clientHeight);
  const step = Math.max(240, Math.round(scrollMeta.clientHeight * 0.85));
  const offsets: number[] = [];
  for (let y = step; y < maxScroll && offsets.length < 3; y += step) {
    offsets.push(y);
  }
  if (maxScroll > 0 && offsets[offsets.length - 1] !== maxScroll && offsets.length < 4) {
    offsets.push(maxScroll);
  }

  for (const offset of offsets) {
    await page.evaluate(
      ({ useMain, top }) => {
        if (useMain) {
          const main = document.querySelector('main');
          if (main instanceof HTMLElement) {
            main.scrollTop = top;
          }
        } else if (document.scrollingElement) {
          document.scrollingElement.scrollTop = top;
        }
      },
      { useMain: scrollMeta.useMain, top: offset },
    );
    await page.waitForTimeout(180);

    const stepReport = await scanCroppedText(page, label, options);
    for (const issue of stepReport.severe) {
      const key = issueKey(issue);
      if (!seen.has(key)) {
        seen.add(key);
        baseReport.severe.push(issue);
      }
    }
    for (const issue of stepReport.warnings) {
      const key = issueKey(issue);
      if (!seen.has(key)) {
        seen.add(key);
        baseReport.warnings.push(issue);
      }
    }
  }

  await page.evaluate((useMain: boolean) => {
    if (useMain) {
      const main = document.querySelector('main');
      if (main instanceof HTMLElement) {
        main.scrollTop = 0;
      }
    } else if (document.scrollingElement) {
      document.scrollingElement.scrollTop = 0;
    }
  }, scrollMeta.useMain);

  return baseReport;
}

async function auditAdditionalSettingsTabs(
  page: Page,
  vpName: string,
  reports: TextCropReport[],
): Promise<void> {
  const picker = page.locator('#settings-section-picker');
  await page.locator('#settings-panel-general').waitFor();
  // The seeded stack signs in as admin, so every section must be reachable.
  for (const name of ['library', 'discovery', 'account', 'users', 'connections', 'system', 'advanced']) {
    if (await picker.isVisible()) {
      await picker.selectOption(name);
    } else {
      await page.locator(`#settings-tab-${name}`).click();
    }
    await page.locator(`#settings-panel-${name}`).waitFor();
    await page.waitForTimeout(500);
    reports.push(await scanWithScroll(page, `${vpName}-settings-${name}`, SCAN_OPTIONS));
    if (name === 'discovery') {
      await page.locator('#settings-focus-mix-Balanced').click();
      await page.locator('#discovery-playlist-name').waitFor();
      reports.push(await scanWithScroll(page, `${vpName}-settings-discovery-mix`, SCAN_OPTIONS));
    }
  }
  for (const name of ['history', 'volume', 'queue', 'ratings']) {
    await page.locator(`#settings-focus-${name}`).click();
    await page.locator(`#settings-editor-${name}`).waitFor();
    reports.push(await scanWithScroll(page, `${vpName}-settings-advanced-${name}`, SCAN_OPTIONS));
  }
}

async function auditLoginView(
  browser: Browser,
  vp: ViewportPreset,
  reports: TextCropReport[],
): Promise<void> {
  const ctx = await createLocalizedContext(browser, vp);
  const page = await ctx.newPage();
  try {
    const target = withPseudoQuery('/login');
    await page.goto(`${BASE_URL}${target}`, { waitUntil: 'domcontentloaded' });
    await page.waitForSelector('form input[type="password"], main', { timeout: 25_000 });
    await page.waitForTimeout(1200);
    if (!new URL(page.url()).pathname.startsWith('/login')) return;
    await verifyDocumentLocale(page, target);

    reports.push(await scanWithScroll(page, `${vp.name}-login`, SCAN_OPTIONS));

    const pickerTrigger = page.locator('button[role="combobox"]:visible').first();
    if ((await pickerTrigger.count()) > 0) {
      const opened = await pickerTrigger
        .click({ timeout: 4000 })
        .then(() => true)
        .catch(() => false);
      if (opened) {
        await page.waitForSelector('[role="listbox"]', { timeout: 3000 }).catch(() => {});
        await page.waitForTimeout(250);
        reports.push(
          await scanCroppedText(page, `${vp.name}-login-language-picker`, SCAN_OPTIONS),
        );
        await page.keyboard.press('Escape').catch(() => {});
      }
    }
  } finally {
    await ctx.close();
  }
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
  reports.push(await scanWithScroll(page, `${vpName}-home`, SCAN_OPTIONS));

  for (const [suffix, href] of [
    ['discover', '/discover'],
    ['library', '/library'],
    ['mix', '/mix/winter_holiday'],
    ['activity', '/activity'],
    ['settings', '/settings'],
  ] as const) {
    await navTo(page, href);
    reports.push(await scanWithScroll(page, `${vpName}-${suffix}`, SCAN_OPTIONS));
    if (suffix === 'settings') {
      await auditAdditionalSettingsTabs(page, vpName, reports);
    }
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
  reports.push(await scanWithScroll(page, `${vpName}-discover`, SCAN_OPTIONS));

  await clickFirstVisible(page, DISCOVER_SECONDARY_TAB_SELECTORS, 400);
  await clickFirstVisible(page, DISCOVER_PLAY_SELECTORS, 900);
  reports.push(await scanCroppedText(page, `${vpName}-discover-playing`, SCAN_OPTIONS));

  for (const [suffix, href] of [
    ['library', '/library'],
    ['activity', '/activity'],
    ['settings', '/settings'],
  ] as const) {
    await navTo(page, href);
    reports.push(await scanWithScroll(page, `${vpName}-${suffix}`, SCAN_OPTIONS));
    if (suffix === 'settings') {
      await auditAdditionalSettingsTabs(page, vpName, reports);
    }
  }
}

async function run(): Promise<void> {
  const viewports = ALL_VIEWPORTS
    ? [...DEFAULT_VIEWPORTS, ...EXTRA_VIEWPORTS]
    : DEFAULT_VIEWPORTS;

  console.log(
    `Running text-truncation audit (locale=${E2E_LOCALE}, browserLocale=${BROWSER_LOCALE}, expectedLang=${EXPECTED_DOC_LANG}, pseudoCheck=${DETECT_PSEUDO}, viewports=${viewports.map((v) => `${v.width}x${v.height}`).join(',')})`,
  );

  const browser = await chromium.launch({ headless: true });
  const reports: TextCropReport[] = [];

  try {
    for (const vp of viewports) {
      await auditLoginView(browser, vp, reports);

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
