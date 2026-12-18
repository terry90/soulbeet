// UX guard (v2) that detects excessively cropped, clipped, overflowing, or
// overlapping text and controls across desktop, tablet, and mobile viewports.
// Catches self-clipped ellipsis/overflow, unclipped overflow on interactive
// controls and headings, ancestor-clipped overflow, sibling bounding-box
// collisions inside flex/grid containers, short (2-3 char) buttons/tabs, and
// optional pseudolocalization bracket truncation.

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
  /**
   * When true, flags any visible element whose text starts with `[` and is
   * truncated before its closing `]` (either missing `]` or visually clipped).
   * Designed for pseudolocalization QA sweeps.
   */
  detectPseudoTruncation?: boolean;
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
  const detectPseudoTruncation = options.detectPseudoTruncation ?? false;

  // NOTE: Keep this evaluate callback free of named inner function declarations
  // or const-assigned arrow helpers so tsx/esbuild keepNames never injects
  // `__name(...)` references into browser-evaluated code.
  const issues = await page.evaluate(
    ({ rootSel, maxPrimary, maxSecondary, minPrimaryW, detectPseudo }) => {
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
      const reportedEls = new Set<HTMLElement>();

      // Pass 1: Self clipping, unclipped interactive/heading overflow, ancestor
      // clipping, short interactive buttons/tabs, and pseudo-locale truncation.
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

        const tag = el.tagName.toLowerCase();
        const role = el.getAttribute('role') || '';
        const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();

        // Blind spot 4: allow 2-3 char interactive buttons/tabs (e.g. "OK", "FR", "Go")
        // instead of skipping everything under 4 chars.
        const isShortEligible =
          tag === 'button' || role === 'tab' || (detectPseudo && text.startsWith('['));
        if (text.length < (isShortEligible ? 2 : 4)) continue;

        // Skip filesystem paths (e.g. /home/doc/...) which are naturally long technical strings
        if (/^(\/[\w.-]+){3,}/.test(text)) continue;

        const style = window.getComputedStyle(el);
        if (style.visibility === 'hidden' || style.opacity === '0') continue;

        const overflowX = style.overflowX;
        const overflowY = style.overflowY;
        const hasSelfClipStyleX =
          overflowX === 'hidden' || overflowX === 'clip' || style.textOverflow === 'ellipsis';
        const isSelfClippedX =
          hasSelfClipStyleX && el.clientWidth > 0 && el.scrollWidth > el.clientWidth + 2;

        // Blind spot 1: unclipped horizontal overflow on interactive controls and headings
        const isUnclippedEligible =
          tag === 'button' ||
          tag === 'a' ||
          role === 'tab' ||
          tag === 'label' ||
          tag === 'h1' ||
          tag === 'h2' ||
          tag === 'h3' ||
          tag === 'h4';
        let isUnclippedOverflowX = false;
        if (
          !isSelfClippedX &&
          isUnclippedEligible &&
          style.display !== 'inline' &&
          overflowX !== 'auto' &&
          overflowX !== 'scroll' &&
          el.clientWidth > 0 &&
          el.scrollWidth > el.clientWidth + 2
        ) {
          // Ensure overflow is from in-flow content rather than solely an intentional
          // position: absolute/fixed corner badge extending outside the box.
          let hasOutOfBoundsPositionedChild = false;
          for (const desc of Array.from(el.querySelectorAll('*'))) {
            if (!(desc instanceof HTMLElement)) continue;
            const dStyle = window.getComputedStyle(desc);
            if (dStyle.position === 'absolute' || dStyle.position === 'fixed') {
              const dRect = desc.getBoundingClientRect();
              if (dRect.right > rect.right + 2 || dRect.left < rect.left - 2) {
                hasOutOfBoundsPositionedChild = true;
                break;
              }
            }
          }
          if (!hasOutOfBoundsPositionedChild) {
            isUnclippedOverflowX = true;
          } else {
            const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
            const range = document.createRange();
            let node = walker.nextNode();
            while (node) {
              if (node.nodeValue && node.nodeValue.trim().length > 0) {
                let positioned = false;
                let parent = node.parentElement;
                while (parent && parent !== el) {
                  const pStyle = window.getComputedStyle(parent);
                  if (pStyle.position === 'absolute' || pStyle.position === 'fixed') {
                    positioned = true;
                    break;
                  }
                  parent = parent.parentElement;
                }
                if (!positioned) {
                  range.selectNodeContents(node);
                  const tRect = range.getBoundingClientRect();
                  if (tRect.width > 0 && (tRect.right > rect.right + 2 || tRect.left < rect.left - 2)) {
                    isUnclippedOverflowX = true;
                    break;
                  }
                }
              }
              node = walker.nextNode();
            }
          }
        }

        const isClippedY =
          (overflowY === 'hidden' || overflowY === 'clip') &&
          style.webkitLineClamp === 'none' &&
          el.clientHeight > 0 &&
          el.scrollHeight > el.clientHeight + 4;

        const isLineClampedOverflowY =
          (overflowY === 'hidden' || overflowY === 'clip') &&
          style.webkitLineClamp !== 'none' &&
          el.clientHeight > 0 &&
          el.scrollHeight > el.clientHeight + 2;

        // Blind spot 2: walk up to nearest ancestor with overflow-x: hidden/clip
        // (excluding body/html viewport clipping, stopping at auto/scroll or fixed boundaries).
        let ancestorClip: {
          ancestor: HTMLElement;
          ancestorTag: string;
          clipRight: number;
          clipLeft: number;
          visibleWidth: number;
          fullWidth: number;
          croppedPct: number;
        } | null = null;

        if (style.position !== 'fixed') {
          let ancestor = el.parentElement;
          while (ancestor && ancestor !== document.body && ancestor !== document.documentElement) {
            if (ancestor.matches('[data-allow-truncate="true"]')) break;
            const aStyle = window.getComputedStyle(ancestor);
            const aOverflowX = aStyle.overflowX;

            if (aOverflowX === 'auto' || aOverflowX === 'scroll') break;

            if (aOverflowX === 'hidden' || aOverflowX === 'clip') {
              const aRect = ancestor.getBoundingClientRect();
              if (aRect.width > 2 && aRect.height > 2) {
                const intersectsX = rect.left < aRect.right - 1 && rect.right > aRect.left + 1;
                const intersectsY = rect.top < aRect.bottom - 1 && rect.bottom > aRect.top + 1;
                if (intersectsX && intersectsY) {
                  const clipRight = rect.right - aRect.right;
                  const clipLeft = aRect.left - rect.left;
                  if (clipRight > 2 || clipLeft > 2) {
                    const visibleWidth = Math.max(
                      0,
                      Math.min(rect.right, aRect.right) - Math.max(rect.left, aRect.left),
                    );
                    const fullWidth = Math.max(rect.width, 1);
                    const ancCroppedPct = Math.max(
                      0,
                      Math.round((1 - visibleWidth / fullWidth) * 100),
                    );
                    ancestorClip = {
                      ancestor,
                      ancestorTag: ancestor.tagName.toLowerCase(),
                      clipRight: Math.round(Math.max(0, clipRight)),
                      clipLeft: Math.round(Math.max(0, clipLeft)),
                      visibleWidth: Math.round(visibleWidth),
                      fullWidth: Math.round(fullWidth),
                      croppedPct: ancCroppedPct,
                    };
                  }
                }
              }
              // Only inspect the nearest overflow-x: hidden/clip ancestor.
              break;
            }

            if (aStyle.position === 'fixed') break;
            ancestor = ancestor.parentElement;
          }
        }

        if (
          ancestorClip &&
          reportedEls.has(ancestorClip.ancestor) &&
          (ancestorClip.ancestor.innerText || ancestorClip.ancestor.textContent || '')
            .replace(/\s+/g, ' ')
            .trim() === text
        ) {
          ancestorClip = null;
        }

        // Pseudo-locale truncation detection: visible text starting with '[' truncated before closing ']'
        const pseudoMissingClose =
          detectPseudo &&
          text.startsWith('[') &&
          (!text.includes(']') || text.lastIndexOf('[') > text.lastIndexOf(']'));
        const isPseudoTruncated =
          detectPseudo &&
          text.startsWith('[') &&
          (pseudoMissingClose ||
            isSelfClippedX ||
            isUnclippedOverflowX ||
            isClippedY ||
            isLineClampedOverflowY ||
            ancestorClip !== null);

        if (
          !isSelfClippedX &&
          !isUnclippedOverflowX &&
          !isClippedY &&
          !ancestorClip &&
          !isPseudoTruncated
        ) {
          continue;
        }

        const selfClientWidth = Math.round(el.clientWidth || rect.width);
        const selfScrollWidth = Math.round(el.scrollWidth || rect.width);
        const selfCroppedPct =
          isSelfClippedX || isUnclippedOverflowX
            ? Math.max(0, Math.round((1 - selfClientWidth / Math.max(selfScrollWidth, 1)) * 100))
            : 0;

        const useAncestorMetrics = Boolean(ancestorClip && !isSelfClippedX && !isUnclippedOverflowX);
        const clientWidth = useAncestorMetrics && ancestorClip ? ancestorClip.visibleWidth : selfClientWidth;
        const scrollWidth = useAncestorMetrics && ancestorClip ? ancestorClip.fullWidth : selfScrollWidth;
        const croppedPct = Math.max(selfCroppedPct, ancestorClip ? ancestorClip.croppedPct : 0);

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

        const ancestorDetail = ancestorClip
          ? `ancestor-clipped by <${ancestorClip.ancestorTag}> (${ancestorClip.croppedPct}%${ancestorClip.clipRight > 2 ? `, +${ancestorClip.clipRight}px right` : ''}${ancestorClip.clipLeft > 2 ? `, +${ancestorClip.clipLeft}px left` : ''})`
          : '';

        if (isPseudoTruncated) {
          const reasons: string[] = ['pseudo-locale text truncated before closing "]"'];
          if (pseudoMissingClose) reasons.push('missing closing "]"');
          if (isSelfClippedX) reasons.push(`${selfCroppedPct}% cropped`);
          if (isUnclippedOverflowX) reasons.push(`unclipped overflow (${selfCroppedPct}%)`);
          if (ancestorDetail) reasons.push(ancestorDetail);
          if (isClippedY || isLineClampedOverflowY) {
            reasons.push(`vertically clipped (${el.clientHeight}/${el.scrollHeight}px)`);
          }
          found.push({
            severity: 'severe',
            tag,
            role,
            text: text.slice(0, 80),
            clientWidth,
            scrollWidth,
            croppedPct,
            verticalClipped: isClippedY || isLineClampedOverflowY,
            x: Math.round(rect.x),
            y: Math.round(rect.y),
            reason: reasons.join(', '),
          });
          reportedEls.add(el);
          continue;
        }

        if (isUnclippedOverflowX) {
          const reasons: string[] = [`unclipped overflow (${selfCroppedPct}%)`];
          if (clientWidth < minPrimaryW) {
            reasons.push(`cramped width ${clientWidth}px (< ${minPrimaryW}px)`);
          }
          if (ancestorDetail) reasons.push(ancestorDetail);
          if (isClippedY) reasons.push(`vertically clipped (${el.clientHeight}/${el.scrollHeight}px)`);

          const isSevereUnclipped =
            (isPrimary || tag === 'button' || tag === 'a') &&
            (croppedPct >= maxPrimary || clientWidth < minPrimaryW || isClippedY);
          found.push({
            severity: isSevereUnclipped ? 'severe' : 'warning',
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
          reportedEls.add(el);
          continue;
        }

        const isClippedHorizontally = isSelfClippedX || ancestorClip !== null;

        if (isPrimary) {
          if (
            croppedPct >= maxPrimary ||
            (isClippedHorizontally && clientWidth < minPrimaryW) ||
            isClippedY
          ) {
            const reasons: string[] = [];
            if (isSelfClippedX && croppedPct >= maxPrimary) {
              reasons.push(`${croppedPct}% cropped (>= ${maxPrimary}%)`);
            }
            if (ancestorDetail) reasons.push(ancestorDetail);
            if (isClippedHorizontally && clientWidth < minPrimaryW) {
              reasons.push(`cramped width ${clientWidth}px (< ${minPrimaryW}px)`);
            }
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
            reportedEls.add(el);
          } else if (croppedPct >= 15 || ancestorClip !== null) {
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
              reason: ancestorDetail || `${croppedPct}% cropped`,
            });
            reportedEls.add(el);
          }
        } else if (
          croppedPct >= maxSecondary ||
          isClippedY ||
          (ancestorClip !== null && isUnclippedEligible)
        ) {
          const reasons: string[] = [];
          if (ancestorDetail) {
            reasons.push(ancestorDetail);
          } else if (isSelfClippedX && croppedPct >= maxSecondary) {
            reasons.push(`${croppedPct}% cropped (>= ${maxSecondary}%)`);
          }
          if (isClippedY) reasons.push(`vertically clipped (${el.clientHeight}/${el.scrollHeight}px)`);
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
            reason: reasons.join(', '),
          });
          reportedEls.add(el);
        }
      }

      // Pass 2 (Blind spot 3): Sibling bounding-box overlap inside non-absolute
      // flex/grid containers for interactive children (button, a, [role="tab"]).
      const containers = root.querySelectorAll('*');
      for (const container of Array.from(containers)) {
        if (!(container instanceof HTMLElement)) continue;
        if (container.children.length < 2) continue;
        if (container.closest('[data-allow-truncate="true"], [aria-hidden="true"]')) continue;

        const cStyle = window.getComputedStyle(container);
        const display = cStyle.display;
        if (
          display !== 'flex' &&
          display !== 'inline-flex' &&
          display !== 'grid' &&
          display !== 'inline-grid'
        ) {
          continue;
        }
        if (
          cStyle.position === 'absolute' ||
          cStyle.position === 'fixed' ||
          cStyle.visibility === 'hidden' ||
          cStyle.opacity === '0'
        ) {
          continue;
        }

        const cRect = container.getBoundingClientRect();
        if (cRect.width <= 2 || cRect.height <= 2) continue;
        if (cRect.right <= 0 || cRect.left >= vw || cRect.bottom <= 0 || cRect.top >= vh) continue;

        const interactiveKids: Array<{ el: HTMLElement; rect: DOMRect }> = [];
        for (const child of Array.from(container.children)) {
          if (!(child instanceof HTMLElement)) continue;
          if (child.closest('[data-allow-truncate="true"], [aria-hidden="true"]')) continue;

          const childStyle = window.getComputedStyle(child);
          if (
            childStyle.position === 'absolute' ||
            childStyle.position === 'fixed' ||
            childStyle.display === 'none' ||
            childStyle.visibility === 'hidden' ||
            childStyle.opacity === '0'
          ) {
            continue;
          }

          let target: HTMLElement | null = null;
          if (child.matches('button, a, [role="tab"]')) {
            target = child;
          } else if (child.tagName === 'LI' && child.children.length === 1) {
            const inner = child.firstElementChild;
            if (inner instanceof HTMLElement && inner.matches('button, a, [role="tab"]')) {
              const innerStyle = window.getComputedStyle(inner);
              if (
                innerStyle.position !== 'absolute' &&
                innerStyle.position !== 'fixed' &&
                innerStyle.display !== 'none' &&
                innerStyle.visibility !== 'hidden' &&
                innerStyle.opacity !== '0'
              ) {
                target = inner;
              }
            }
          }

          if (!target) continue;
          const kRect = target.getBoundingClientRect();
          if (kRect.width <= 2 || kRect.height <= 2) continue;
          if (kRect.right <= 0 || kRect.left >= vw || kRect.bottom <= 0 || kRect.top >= vh) continue;
          interactiveKids.push({ el: target, rect: kRect });
        }

        if (interactiveKids.length < 2) continue;

        for (let i = 0; i < interactiveKids.length; i++) {
          const itemA = interactiveKids[i];
          if (!itemA) continue;
          for (let j = i + 1; j < interactiveKids.length; j++) {
            const itemB = interactiveKids[j];
            if (!itemB) continue;

            const overlapX =
              Math.min(itemA.rect.right, itemB.rect.right) - Math.max(itemA.rect.left, itemB.rect.left);
            const overlapY =
              Math.min(itemA.rect.bottom, itemB.rect.bottom) - Math.max(itemA.rect.top, itemB.rect.top);
            if (overlapX > 3 && overlapY > 3) {
              const tagA = itemA.el.tagName.toLowerCase();
              const tagB = itemB.el.tagName.toLowerCase();
              const roleB = itemB.el.getAttribute('role') || '';
              const labelA =
                (itemA.el.innerText || itemA.el.textContent || '').replace(/\s+/g, ' ').trim() ||
                (itemA.el.getAttribute('aria-label') || itemA.el.getAttribute('title') || '').trim() ||
                `<${tagA}>`;
              const labelB =
                (itemB.el.innerText || itemB.el.textContent || '').replace(/\s+/g, ' ').trim() ||
                (itemB.el.getAttribute('aria-label') || itemB.el.getAttribute('title') || '').trim() ||
                `<${tagB}>`;
              const minW = Math.max(Math.min(itemA.rect.width, itemB.rect.width), 1);
              const overlapPct = Math.min(100, Math.round((Math.min(overlapX, minW) / minW) * 100));

              found.push({
                severity: 'severe',
                tag: tagB,
                role: roleB,
                text: `${labelA} <> ${labelB}`.slice(0, 80),
                clientWidth: Math.round(itemB.rect.width),
                scrollWidth: Math.round(itemB.rect.width + overlapX),
                croppedPct: overlapPct,
                verticalClipped: false,
                x: Math.round(Math.max(itemA.rect.left, itemB.rect.left)),
                y: Math.round(Math.max(itemA.rect.top, itemB.rect.top)),
                reason: `sibling overlap (${Math.round(overlapX)}x${Math.round(overlapY)}px with <${tagA}> "${labelA.slice(0, 30)}")`,
              });
            }
          }
        }
      }

      // Pass 3: Detect horizontal overflow on [role="radiogroup"] and .no-scrollbar
      // elements even when they have overflow-x: auto/scroll, so silently clipped
      // segmented controls and hidden-scrollbar control strips never pass undetected.
      const overflowContainers = root.querySelectorAll('[role="radiogroup"], .no-scrollbar');
      for (const container of Array.from(overflowContainers)) {
        if (!(container instanceof HTMLElement)) continue;
        if (
          container.closest(
            '[data-allow-truncate="true"], [aria-hidden="true"], [data-allow-scroll="true"]',
          )
        ) {
          continue;
        }

        const cStyle = window.getComputedStyle(container);
        if (
          cStyle.visibility === 'hidden' ||
          cStyle.opacity === '0' ||
          cStyle.display === 'none'
        ) {
          continue;
        }

        const cRect = container.getBoundingClientRect();
        if (cRect.width <= 2 || cRect.height <= 2) continue;
        if (cRect.right <= 0 || cRect.left >= vw || cRect.bottom <= 0 || cRect.top >= vh) continue;

        if (container.clientWidth <= 0 || container.scrollWidth <= container.clientWidth + 2) {
          continue;
        }

        const cRole = container.getAttribute('role') || '';
        const isRadioGroup =
          cRole === 'radiogroup' || container.querySelector('[role="radio"]') !== null;

        // Intentional snap-x card carousels scroll horizontally by design.
        if (!isRadioGroup && container.classList.contains('snap-x')) {
          continue;
        }

        const hiddenPx = Math.round(container.scrollWidth - container.clientWidth);
        const croppedPct = Math.max(
          0,
          Math.round((1 - container.clientWidth / Math.max(container.scrollWidth, 1)) * 100),
        );
        const labelText = (
          container.getAttribute('aria-label') ||
          container.innerText ||
          container.textContent ||
          ''
        )
          .replace(/\s+/g, ' ')
          .trim()
          .slice(0, 80);

        found.push({
          severity: isRadioGroup ? 'severe' : 'warning',
          tag: container.tagName.toLowerCase(),
          role: cRole,
          text: labelText || `<${container.tagName.toLowerCase()}.no-scrollbar>`,
          clientWidth: Math.round(container.clientWidth),
          scrollWidth: Math.round(container.scrollWidth),
          croppedPct,
          verticalClipped: false,
          x: Math.round(cRect.x),
          y: Math.round(cRect.y),
          reason: isRadioGroup
            ? `radiogroup horizontal overflow (${croppedPct}%, +${hiddenPx}px hidden, overflow-x: ${cStyle.overflowX})`
            : `hidden-scrollbar horizontal overflow (${croppedPct}%, +${hiddenPx}px, overflow-x: ${cStyle.overflowX})`,
        });
      }

      return found;
    },
    {
      rootSel: rootSelector,
      maxPrimary: maxPrimaryCropPct,
      maxSecondary: maxSecondaryCropPct,
      minPrimaryW: minPrimaryWidthPx,
      detectPseudo: detectPseudoTruncation,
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
