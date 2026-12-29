// A library with one album and three finds in Discovery. Every curation call is answered here, so
// no file is ever at risk.

import { type BrowserContext, type Page } from '@playwright/test';
import { freshSession } from './app.js';

const songs = Array.from({ length: 8 }, (_, i) => ({
  id: `s${i + 1}`, title: `Song ${i + 1}`, artist: 'Hollow Pines', album: 'Night Garden', albumId: 'night',
  track: i + 1, duration: 60, suffix: 'wav',
}));
const pending = ['Moth Lantern', 'Cold Frame', 'Wisteria'].map((title, i) => ({
  id: `d${i + 1}`, song_id: `find${i + 1}`, title, artist: 'Vela Norte', album: 'Senders', path: `/d${i + 1}.flac`,
  folder_id: 'f', profile: 'Balanced', rating: null, status: 'Pending', created_at: new Date().toISOString(),
}));

/** A minute of silence, so that songs really play. */
const silence = (() => {
  const wav = Buffer.alloc(44 + 8_000 * 60, 128);
  wav.write('RIFF', 0); wav.writeUInt32LE(wav.length - 8, 4); wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(8_000, 24); wav.writeUInt32LE(8_000, 28); wav.writeUInt16LE(1, 32); wav.writeUInt16LE(8, 34);
  wav.write('data', 36); wav.writeUInt32LE(wav.length - 44, 40);
  return wav;
})();

/** What the server was asked. `sure` tells whether a file may be deleted. */
export interface Call { what: string; id: string; sure?: boolean; at: number }

export interface Library {
  calls: Call[];
  /** Every removal fails with it from then on. */
  refuse?: { status: number; json: unknown };
  /** Other listeners keep every song, so it can only be hidden. */
  shared?: boolean;
  /** The songs whose files are deleted. */
  gone: Set<string>;
  /** Every removal is asked for and gets no answer. The server does it or not. */
  unheard?: 'done' | 'not done';
}

/** How the server words a failure. With `code` it is a refusal with a reason the client knows. */
export function refusal(message: string, code?: string, status = code ? 409 : 500) {
  const details = code ? { code, stage: 'input', message, cause: null, retry: 'not_retryable', retry_after_seconds: null, user_action: null } : null;
  const error = { message, code: status, details };
  return { status, json: { message: `error running server function: ${message}`, code: status, data: { ServerError: error } } };
}

/** Signs in to a library with one album and three finds in Discovery. */
export async function openLibrary(context: BrowserContext, page: Page, secondSong = 'Song 2'): Promise<Library> {
  const library: Library = { calls: [], gone: new Set() };
  await context.route('**/api/auth/me', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    return route.fulfill({ response, json: { ...(await response.json()), navidrome_status: 'Connected' } });
  });
  await context.route('**/api/client/bootstrap', async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    return route.fulfill({ response, json: {
      ...(await response.json()),
      navidrome: {
        base_url: '/api/navidrome-proxy', username: 'listener', subsonic_salt: 's', subsonic_token: 't',
        api_version: '1.16.1', client_name: 'Soulbeet', server_version: '0.55.0',
      },
    } });
  });
  await context.route('**/rest/**', (route) => {
    const method = new URL(route.request().url()).pathname.split('/').pop()!.replace('.view', '');
    if (method === 'stream') {
      // Without byte ranges Chromium can play the track but a seek will return it to zero.
      const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range ?? '');
      const start = Number(range?.[1] ?? 0);
      const end = range?.[2] ? Math.min(Number(range[2]), silence.length - 1) : silence.length - 1;
      return route.fulfill({
        status: range ? 206 : 200,
        contentType: 'audio/wav',
        headers: {
          'accept-ranges': 'bytes',
          ...(range ? { 'content-range': `bytes ${start}-${end}/${silence.length}` } : {}),
        },
        body: silence.subarray(start, end + 1),
      });
    }
    const album = { id: 'night', name: 'Night Garden', artist: 'Hollow Pines', artistId: 'h', year: 2016, songCount: songs.length };
    const answers: Record<string, Record<string, unknown>> = {
      getAlbum: { album: { ...album, song: songs.filter(({ id }) => !library.gone.has(id)).map((song) => song.id === 's2' ? { ...song, title: secondSong } : song) } },
      getAlbumList2: { albumList2: { album: [album] } },
      getStarred2: { starred2: {} },
      getPlaylists: { playlists: {} },
      getArtists: { artists: {} },
    };
    return route.fulfill({ json: { 'subsonic-response': { status: 'ok', version: '1.16.1', ...answers[method] } } });
  });
  await context.route('**/api/discovery/pending', (route) => route.fulfill({ json: pending }));
  await context.route('**/api/curation/guard-preview/**', (route) => {
    const id = route.request().url().split('/').pop()!;
    if (library.gone.has(id)) return route.fulfill(refusal('No such song', 'unknown_handle'));
    return route.fulfill({ json: {
      song_id: id, is_pending_discovery: false, can_delete: !library.shared, sole_owner: !library.shared,
      other_listeners: library.shared ? [{ kind: 'other_listener_mark', summary: 'Favorite of another listener' }] : [],
    } });
  });
  for (const what of ['drop', 'star', 'rate']) {
    await context.route(new RegExp(`/api/curation/${what}(\\?|$)`), (route) => {
      const { req } = route.request().postDataJSON();
      library.calls.push({ what, id: req.song_id, sure: req.confirm_delete, at: Date.now() });
      if (library.refuse) return route.fulfill(library.refuse);
      if (req.confirm_delete && library.unheard !== 'not done') library.gone.add(req.song_id);
      if (library.unheard) return route.abort();
      const action = { drop: req.confirm_delete ? 'DeletedFromLibrary' : 'DroppedDiscovery', star: 'Unstarred', rate: 'Rated' }[what];
      return route.fulfill({ json: {
        song_id: req.song_id, action, promoted_discovery: false, starred: null, rating: null,
        deleted_from_disk: what === 'drop', archival_upgrade_queued: false, message: 'Done',
      } });
    });
  }
  await context.route('**/api/auth/logout', (route) => {
    library.calls.push({ what: 'logout', id: '', at: Date.now() });
    return route.continue();
  });
  await freshSession(context, page, 'undo');
  return library;
}

export const main = (page: Page) => page.getByRole('main');
/** The Undo button of the one notice that is shown. */
export const undo = (page: Page) => page.locator('[data-undo]').filter({ visible: true });
export const notice = (page: Page) => undo(page).locator('xpath=..').locator('p');
export const row = (page: Page, title: string) => main(page).getByText(title, { exact: true }).filter({ visible: true });

/** Asks to delete a song of the open album and confirms what the dialog offers. */
export async function deleteSong(page: Page, title: string, confirm = 'Delete Permanently'): Promise<void> {
  await main(page).getByRole('button', { name: `More actions for ${title}` }).click();
  await page.getByRole('menuitem', { name: 'Delete from Library' }).click();
  await page.getByRole('button', { name: confirm }).click();
}

/** Changes the page without loading it again. */
export const visit = (page: Page, name: RegExp) =>
  page.locator('nav, aside').getByRole('link', { name }).filter({ visible: true }).first().click();
