// The downloads drawer shows what the browser receives on its updates socket.
// For the downloads screenshot, the socket is answered here with both a single
// downloading track and an album batch partway through, so the picture stays
// deterministic without running live P2P transfers.

import type { Page, WebSocketRoute } from '@playwright/test';

/** Each step a file goes through inside the grouped album batch. */
const STEPS = [
  { state: 'Imported', percent: 100, index: 'listed' },
  { state: 'Imported', percent: 100, index: 'listed' },
  { state: 'Importing', percent: 100 },
  { state: 'InProgress', percent: 62 },
  { state: 'Queued', percent: 0 },
] as const;

export interface TransferBatchInput {
  artist: string;
  album: string;
  titles: string[];
  single?: {
    artist: string;
    album: string;
    title: string;
    percent: number;
    speed: number;
  };
}

/**
 * Intercepts the page's updates socket instead of the live server. Call before
 * navigating; `push` sends a standalone track plus an album batch into the
 * Active Transfers drawer, and `clear` resets the drawer to empty afterward.
 */
export async function holdTransfers(page: Page): Promise<{
  push: (input: TransferBatchInput) => void;
  clear: () => void;
}> {
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    sockets.push(socket);
  });
  const sendRows = (rows: Record<string, unknown>[]) => {
    // The app sends its events as JSON in binary frames.
    const frame = Buffer.from(JSON.stringify({ Progress: rows }));
    for (const socket of sockets) {
      socket.send(frame);
    }
  };
  const push = ({ artist, album, titles, single }: TransferBatchInput) => {
    const rows: Record<string, unknown>[] = [];
    if (single) {
      const singleSize = 31_400_000;
      rows.push({
        id: 'shot-single-0',
        source: 'peer-north',
        item: `${single.artist}\\${single.album}\\02 ${single.title.replace(/[\\/]/g, ' ')}.flac`,
        size: singleSize,
        transferred: Math.round((singleSize * single.percent) / 100),
        state: 'InProgress',
        percent: single.percent,
        speed: single.speed,
        error: null,
        backend: 'slskd',
        batch_id: null,
        batch_label: null,
        index: null,
      });
    }
    for (let i = 0; i < Math.min(STEPS.length, titles.length); i++) {
      const step = STEPS[i];
      const title = titles[i];
      if (step === undefined || title === undefined) {
        continue;
      }
      const size = (24 + ((i * 7) % 15)) * 1_000_000;
      rows.push({
        id: `shot-${i}`,
        source: 'peer-studio',
        item: `${artist}\\${album}\\${String(i + 1).padStart(2, '0')} ${title.replace(/[\\/]/g, ' ')}.flac`,
        size,
        transferred: Math.round((size * step.percent) / 100),
        state: step.state,
        percent: step.percent,
        speed: step.state === 'InProgress' ? 1_760_000 : 0,
        error: null,
        backend: 'slskd',
        batch_id: 'shot-album',
        batch_label: album,
        index: 'index' in step ? step.index : null,
      });
    }
    sendRows(rows);
  };
  return { push, clear: () => sendRows([]) };
}
