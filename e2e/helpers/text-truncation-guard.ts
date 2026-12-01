// UX guard that detects excessively cropped or clipped text across desktop
// and mobile viewports. Any visible title, button, tab, or short label that
// loses too much of its width to `text-overflow: ellipsis` or `overflow: hidden`
// signals a cramped layout and fails or warns before regressions ship.

import type { Page } from '@playwright/test';

export type CropSeverity = 'severe' | 'warning';

export interface CroppedTextIssue {
  severity: CropSeverity;
  tag: string;
  role: string;
  text: string;
  clientWidth: number;
  scrollWidth: number;
  croppedPct: number;
  verticalClipped: boolean;
  x: number;
  y: number;
  reason: string;
}

export interface TextCropScanOptions {
  /** Max allowed cropped percentage for primary titles, headings, buttons, and tabs (default: 25%). */
  maxPrimaryCropPct?: number;
  /** Max allowed cropped percentage for secondary metadata text (default: 45%). */
  maxSecondaryCropPct?: number;
  /** Minimum pixel width below which any truncated primary text is always flagged (default: 110px). */
  minPrimaryWidthPx?: number;
  /** CSS selector to scope the scan (default: entire visible document). */
  rootSelector?: string;
}

export interface TextCropReport {
  label: string;
  viewport: { width: number; height: number } | null;
  severe: CroppedTextIssue[];
  warnings: CroppedTextIssue[];
}

export async function scanCroppedText(
  page: Page,
  label: string,
  options: TextCropScanOptions = {},
): Promise<TextCropReport> {
  const maxPrimaryCropPct = options.maxPrimaryCropPct ?? 25;
  const maxSecondaryCropPct = options.maxSecondaryCropPct ?? 45;
  const minPrimaryWidthPx = options.minPrimaryWidthPx ?? 110;
  const rootSelector = options.rootSelector ?? 'body';

  const issues = await page.evaluate(
    ({ rootSel, maxPrimary, maxSecondary, minPrimaryW }) => {
      const root = document.querySelector(rootSel) ?? document.body;
      const candidates = root.querySelectorAll(
        'h1, h2, h3, h4, p, span, a, button, label, [role="tab"]',
      );
      const found: Array<{
        severity: 'severe' | 'warning';
        tag: string;
        role: string;
        text: string;
        clientWidth: number;
        scrollWidth: number;
        croppedPct: number;
        verticalClipped: boolean;
        x: number;
        y: number;
        reason: string;
      }> = [];

      const vw = window.innerWidth;
      const vh = window.innerHeight;

      for (const el of Array.from(candidates)) {
        if (!(el instanceof HTMLElement)) continue;
        if (el.closest('[data-allow-truncate="true"], [aria-hidden="true"]')) continue;

        // Skip wrapper elements that contain block/text children of their own so we inspect leaf text holders.
        const hasTextChildEl = Array.from(el.children).some((c) => {
          const t = c.tagName;
          return t === 'P' || t === 'H1' || t === 'H2' || t === 'H3' || t === 'H4' || t === 'DIV';
        });
        if (hasTextChildEl) continue;

        const rect = el.getBoundingClientRect();
        // Skip invisible or screen-reader-only (.sr-only 1x1px) elements
        if (rect.width <= 2 || rect.height <= 2) continue;
        // Skip off-screen elements
        if (rect.right <= 0 || rect.left >= vw || rect.bottom <= 0 || rect.top >= vh) continue;

        const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
        if (text.length < 4) continue;

        const style = window.getComputedStyle(el);
        if (style.visibility === 'hidden' || style.opacity === '0') continue;

        const overflowX = style.overflowX;
        const overflowY = style.overflowY;
        const isClippedX =
          (overflowX === 'hidden' || overflowX === 'clip' || style.textOverflow === 'ellipsis') &&
          el.scrollWidth > el.clientWidth + 2;
        const isClippedY =
          (overflowY === 'hidden' || overflowY === 'clip') &&
          style.webkitLineClamp === 'none' &&
          el.scrollHeight > el.clientHeight + 4;

        if (!isClippedX && !isClippedY) continue;

        const clientWidth = Math.round(el.clientWidth);
        const scrollWidth = Math.round(el.scrollWidth);
        const croppedPct = isClippedX
          ? Math.max(0, Math.round((1 - clientWidth / Math.max(scrollWidth, 1)) * 100))
          : 0;

        // Skip filesystem paths (e.g. /home/doc/...) which are naturally long technical strings
        if (/^(\/[\w.-]+){3,}/.test(text)) continue;

        const tag = el.tagName.toLowerCase();
        const role = el.getAttribute('role') || '';
        const fontWeight = Number.parseInt(style.fontWeight, 10) || 400;
        const fontSize = Number.parseFloat(style.fontSize) || 14;
        const isPrimary =
          tag === 'h1' ||
          tag === 'h2' ||
          tag === 'h3' ||
          tag === 'h4' ||
          role === 'tab' ||
          (tag === 'button' && (fontWeight >= 500 || fontSize >= 13)) ||
          (tag === 'p' && (fontWeight >= 600 || fontSize >= 14));

        if (isPrimary) {
          if (croppedPct >= maxPrimary || (isClippedX && clientWidth < minPrimaryW) || isClippedY) {
            const reasons: string[] = [];
            if (croppedPct >= maxPrimary) reasons.push(`${croppedPct}% cropped (>= ${maxPrimary}%)`);
            if (isClippedX && clientWidth < minPrimaryW)
              reasons.push(`cramped width ${clientWidth}px (< ${minPrimaryW}px)`);
            if (isClippedY) reasons.push(`vertically clipped (${el.clientHeight}/${el.scrollHeight}px)`);
            found.push({
              severity: 'severe',
              tag,
              role,
              text: text.slice(0, 80),
              clientWidth,
              scrollWidth,
              croppedPct,
              verticalClipped: isClippedY,
              x: Math.round(rect.x),
              y: Math.round(rect.y),
              reason: reasons.join(', '),
            });
          } else if (croppedPct >= 15) {
            found.push({
              severity: 'warning',
              tag,
              role,
              text: text.slice(0, 80),
              clientWidth,
              scrollWidth,
              croppedPct,
              verticalClipped: isClippedY,
              x: Math.round(rect.x),
              y: Math.round(rect.y),
              reason: `${croppedPct}% cropped`,
            });
          }
        } else if (croppedPct >= maxSecondary || isClippedY) {
          found.push({
            severity: 'warning',
            tag,
            role,
            text: text.slice(0, 80),
            clientWidth,
            scrollWidth,
            croppedPct,
            verticalClipped: isClippedY,
            x: Math.round(rect.x),
            y: Math.round(rect.y),
            reason: isClippedY
              ? `vertically clipped (${el.clientHeight}/${el.scrollHeight}px)`
              : `${croppedPct}% cropped (>= ${maxSecondary}%)`,
          });
        }
      }

      return found;
    },
    {
      rootSel: rootSelector,
      maxPrimary: maxPrimaryCropPct,
      maxSecondary: maxSecondaryCropPct,
      minPrimaryW: minPrimaryWidthPx,
    },
  );

  return {
    label,
    viewport: page.viewportSize(),
    severe: issues.filter((i) => i.severity === 'severe'),
    warnings: issues.filter((i) => i.severity === 'warning'),
  };
}

export function formatTextCropReport(report: TextCropReport): string {
  const vp = report.viewport ? `${report.viewport.width}x${report.viewport.height}` : 'unknown';
  const lines = [`[${report.label} @ ${vp}] ${report.severe.length} severe, ${report.warnings.length} warnings`];
  for (const issue of [...report.severe, ...report.warnings]) {
    lines.push(
      `  [${issue.severity.toUpperCase()}] <${issue.tag}${issue.role ? ` role="${issue.role}"` : ''}> "${issue.text}" (${issue.clientWidth}px / ${issue.scrollWidth}px, ${issue.reason}) at (${issue.x},${issue.y})`,
    );
  }
  return lines.join('\n');
}

export async function assertNoExcessiveTextCropping(
  page: Page,
  label: string,
  options: TextCropScanOptions = {},
): Promise<TextCropReport> {
  const report = await scanCroppedText(page, label, options);
  if (report.warnings.length > 0) {
    console.warn(formatTextCropReport({ ...report, severe: [] }));
  }
  if (report.severe.length > 0) {
    throw new Error(`Excessive text cropping detected!\n${formatTextCropReport(report)}`);
  }
  return report;
}
