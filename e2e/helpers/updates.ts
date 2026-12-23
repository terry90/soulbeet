// The updates socket of a page, answered here instead of by the server, so that a test decides
// what the page knows and when its connection goes.

import type { Page, WebSocketRoute } from '@playwright/test';

export type UpdateRow = Record<string, unknown>;

export interface Updates {
  /** How many connections the page made so far. */
  made: () => number;
  /** How many of them are open. */
  open: () => number;
  /** Any event, over every open connection. */
  send: (event: Record<string, unknown>) => void;
  /** Some rows, which say nothing about the others. */
  progress: (rows: UpdateRow[]) => void;
  /** The whole list, also over every connection made after this. Null to answer nothing. */
  list: (rows: UpdateRow[] | null) => void;
  /** The whole list, for connections made after this only. */
  keep: (rows: UpdateRow[]) => void;
  /** Closes every connection. The page may make another one. */
  drop: () => Promise<void>;
}

/**
 * Call before the page opens. It hears nothing until `list` is called, except for the greeting of
 * the real server with `greets`.
 */
export async function answerUpdates(page: Page, { greets = false } = {}): Promise<Updates> {
  let made = 0;
  let listed: UpdateRow[] | null = null;
  const sockets = new Set<WebSocketRoute>();
  // The app sends its events as JSON in binary frames.
  const frame = (event: Record<string, unknown>) => Buffer.from(JSON.stringify(event));
  const send = (event: Record<string, unknown>) => {
    for (const socket of sockets) {
      socket.send(frame(event));
    }
  };
  await page.routeWebSocket(/\/api\/downloads\/updates/, (socket) => {
    made += 1;
    sockets.add(socket);
    const server = greets ? socket.connectToServer() : null;
    server?.onMessage((message) => {
      if (Object.hasOwn(JSON.parse(message.toString()) as object, 'Hello')) {
        socket.send(message);
      }
    });
    socket.onClose(() => {
      sockets.delete(socket);
      void server?.close();
    });
    if (listed) {
      socket.send(frame({ Snapshot: listed }));
    }
  });
  return {
    made: () => made,
    open: () => sockets.size,
    send,
    progress: (rows) => send({ Progress: rows }),
    keep: (rows) => {
      listed = rows;
    },
    list: (rows) => {
      listed = rows;
      if (rows) {
        send({ Snapshot: rows });
      }
    },
    drop: async () => {
      const open = [...sockets];
      sockets.clear();
      await Promise.all(open.map((socket) => socket.close()));
    },
  };
}
