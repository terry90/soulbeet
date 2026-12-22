import type { ServerResponse } from 'node:http';
import { createServer, request } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect } from '@playwright/test';
import { baseUrl } from './env.js';

/** One answer that is kept back, and whether the browser still waits for it. */
interface Kept {
  /** What the request said it takes. */
  accept: string | undefined;
  abandoned: boolean;
  release: () => Promise<void>;
}

/**
 * The app behind a slow connection: the server gets every request at once, but the answers to
 * `paths` stay back until released. A route of the page cannot do this, it takes the answer
 * and its cookies before the browser does.
 */
export async function slowConnection(paths: string[]) {
  const kept: Kept[] = [];
  let keeping = true;
  const server = createServer((req, res) => {
    const path = new URL(req.url ?? '/', baseUrl).pathname;
    const upstream = request(new URL(req.url ?? '/', baseUrl), { method: req.method, headers: req.headers }, (answer) => {
      const send = () => {
        res.writeHead(answer.statusCode ?? 502, answer.headers);
        answer.pipe(res);
      };
      if (keeping && paths.includes(path)) kept.push(keepBack(req.headers.accept, res, send));
      else send();
    });
    upstream.on('error', () => res.destroy());
    req.pipe(upstream);
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  return {
    url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
    /** The `nth` answer kept back, as soon as the server gave it. */
    answer: async (nth = 0): Promise<Kept> => {
      await expect.poll(() => kept.length).toBeGreaterThan(nth);
      return kept[nth] as Kept;
    },
    /** Lets every later answer through. */
    speedUp: () => {
      keeping = false;
    },
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

function keepBack(accept: string | undefined, res: ServerResponse, send: () => void): Kept {
  const answer: Kept = {
    accept,
    abandoned: false,
    release: async () => {
      if (answer.abandoned) return;
      const sent = new Promise<void>((resolve) => res.once('close', resolve).once('finish', resolve));
      send();
      await sent;
    },
  };
  res.once('close', () => {
    answer.abandoned = !res.writableEnded;
  });
  return answer;
}
