// A TCP forwarder the suite can switch off: "Navidrome down" for the app, which
// dials the proxy while the real Navidrome keeps running behind it. Down closes
// the listener and destroys every open socket, so clients get ECONNREFUSED.
// Silent keeps listening and never answers: a Navidrome that hangs.

import { createServer, connect } from 'node:net';
import type { Server, Socket } from 'node:net';

export class TcpProxy {
  private server: Server | null = null;
  private readonly sockets = new Set<Socket>();
  private silent = false;

  constructor(
    private readonly listenPort: number,
    private readonly upstreamHost: string,
    private readonly upstreamPort: number,
  ) {}

  /** Listens; resolves once listening. */
  async start(): Promise<void> {
    if (this.server) {
      return;
    }
    const server = createServer((client) => this.forward(client));
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject);
      server.listen(this.listenPort, '0.0.0.0', () => {
        server.off('error', reject);
        resolve();
      });
    });
    this.server = server;
  }

  /** Down: stops listening and destroys every open socket. Up: listens again. */
  async setDown(down: boolean): Promise<void> {
    if (!down) {
      await this.start();
      return;
    }
    const server = this.server;
    this.server = null;
    for (const socket of this.sockets) {
      socket.destroy();
    }
    this.sockets.clear();
    if (server) {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  }

  /** Silent: new connections are taken and get nothing. Open ones, kept for reuse, are closed. */
  setSilent(silent: boolean): void {
    this.silent = silent;
    for (const socket of this.sockets) {
      socket.destroy();
    }
  }

  private forward(client: Socket): void {
    if (this.silent) {
      this.sockets.add(client);
      client.on('close', () => this.sockets.delete(client));
      client.on('error', () => client.destroy());
      client.resume();
      return;
    }
    const upstream = connect(this.upstreamPort, this.upstreamHost);
    for (const socket of [client, upstream]) {
      this.sockets.add(socket);
      socket.on('close', () => this.sockets.delete(socket));
      socket.on('error', () => socket.destroy());
    }
    client.on('close', () => upstream.destroy());
    upstream.on('close', () => client.destroy());
    client.pipe(upstream);
    upstream.pipe(client);
  }
}

/** NAVIDROME_PROXY_PORT and NAVIDROME_UPSTREAM ("host:port") together, or neither (null). One alone throws. */
export function proxyFromEnv(env: NodeJS.ProcessEnv): TcpProxy | null {
  const port = env.NAVIDROME_PROXY_PORT;
  const upstream = env.NAVIDROME_UPSTREAM;
  if (port === undefined && upstream === undefined) {
    return null;
  }
  if (port === undefined || upstream === undefined) {
    throw new Error('NAVIDROME_PROXY_PORT and NAVIDROME_UPSTREAM must be set together');
  }
  const split = upstream.lastIndexOf(':');
  const upstreamPort = portNumber(upstream.slice(split + 1));
  const listenPort = portNumber(port);
  if (split <= 0 || upstreamPort === null || listenPort === null) {
    throw new Error(`NAVIDROME_UPSTREAM must be host:port and NAVIDROME_PROXY_PORT a port, got "${upstream}" and "${port}"`);
  }
  return new TcpProxy(listenPort, upstream.slice(0, split), upstreamPort);
}

/** A port given as text: digits only, 1 to 65535; null for anything else, the empty text included. */
function portNumber(text: string): number | null {
  if (!/^\d+$/.test(text)) return null;
  const port = Number(text);
  return port >= 1 && port <= 65535 ? port : null;
}
