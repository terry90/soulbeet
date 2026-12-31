// MusicBrainz /ws/2 double. Both consumers speak the JSON web service:
// - soulbeet (musicbrainz_rs): recording / release-group search with the
//   entities inlined, an artist's release groups read a page at a time,
//   plus release lookup for tracklists
// - beets 2.x (musicbrainz plugin): recording search for candidate ids,
//   then per-id recording lookups
// Everything is served from the shared fixture dataset. A control API sets
// how beets is answered and lists what beets asked for (see MbControl);
// soulbeet is always answered normally.

import type { IncomingMessage, Server } from 'node:http';
import { setTimeout as sleep } from 'node:timers/promises';
import { genres } from '../../fixtures/discovery.js';
import {
  findRecording,
  findRelease,
  releases,
  type FixtureRelease,
  type FixtureTrack,
} from '../../fixtures/dataset.js';
import { createStubServer, sendJson, sendText, type RouteContext } from './router.js';

// ---- control ------------------------------------------------------------------

/**
 * normal: the dataset as is. weak: every recording is a poor match (a live
 * title and three times the length), so beets skips with candidates.
 * unavailable: 503 for everything, which beets reports as a lookup error.
 */
export type MbMode = 'normal' | 'weak' | 'unavailable';

const MB_MODES: MbMode[] = ['normal', 'weak', 'unavailable'];

export class MbControl {
  mode: MbMode = 'normal';
  /** delay before every answer to beets */
  latencyMs = 0;
  /** paths beets asked for since the last reset, oldest first */
  requests: string[] = [];

  reset(): void {
    this.mode = 'normal';
    this.latencyMs = 0;
    this.requests = [];
  }
}

/** beets 2.11 sends "beets/2.11.0 https://beets.io/"; soulbeet sends "Soulbeet/...". */
function isBeets(req: IncomingMessage): boolean {
  return req.headers['user-agent']?.startsWith('beets/') ?? false;
}

const WEAK_LENGTH_FACTOR = 3;

/** A track's title as weak mode serves it to beets. */
export function weakTitle(title: string): string {
  return `${title} (Live at Somewhere)`;
}

function weakened(release: FixtureRelease): FixtureRelease {
  return {
    ...release,
    tracks: release.tracks.map((track) => ({
      ...track,
      title: weakTitle(track.title),
      lengthMs: track.lengthMs * WEAK_LENGTH_FACTOR,
    })),
  };
}

function weakHit(hit: RecordingHit): RecordingHit {
  const release = weakened(hit.release);
  const track = release.tracks.find((t) => t.mbid === hit.track.mbid) as FixtureTrack;
  return { release, track };
}

// ---- Lucene query handling -------------------------------------------------

/**
 * The status clause of Soulful's discography search: groups with an official
 * release, or whose releases have no status at all.
 */
const RELEASE_TO_SHOW = 'NOT (status:* AND NOT status:official)';

/** Lower case and without accents, as MusicBrainz compares words. */
function folded(text: string): string {
  return text.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
}

function unescapeLucene(value: string): string {
  return folded(value.replace(/\\(.)/g, '$1')).trim();
}

/**
 * Parses the Lucene subset the two clients emit: `field:"phrase"` pairs
 * whose `"` and `\` are escaped (Soulful), single-box multi-word OR queries
 * `(field:"phrase"^8 OR ((field:"t1" OR artist:"t1") AND ...))` (Soulful),
 * and `field:(escaped terms)` groups (beets), joined with AND or whitespace.
 * Soulful's artist filter is `(name:"phrase" OR arid:"mbid" ...)`; every
 * `arid` is kept in `arids`. Soulful's discography search is `arid:"mbid" AND
 * (primarytype:album OR primarytype:ep) AND [NOT ]secondarytype:*` or
 * `arid:"mbid" AND primarytype:single`, then `AND RELEASE_TO_SHOW`: every
 * `primarytype` is kept in `primaryTypes`, `secondarytype:*` sets
 * `hasSecondaryType`, false after NOT, and RELEASE_TO_SHOW sets
 * `releaseToShow`.
 */
function parseLucene(query: string): {
  fields: Map<string, string>;
  arids: string[];
  primaryTypes: string[];
  hasSecondaryType: boolean | undefined;
  releaseToShow: boolean;
  freeText: string[];
  multiWordExact: string | undefined;
  multiWordTokens: string[];
} {
  const fields = new Map<string, string>();
  const arids: string[] = [];
  const primaryTypes: string[] = [];
  let hasSecondaryType: boolean | undefined;
  const releaseToShow = query.includes(RELEASE_TO_SHOW);
  // Strip discography status clause and video exclusion before field parsing.
  const clauses = query
    .replace(RELEASE_TO_SHOW, ' ')
    .replace(/\bAND\s+NOT\s+video:true\b/gi, ' ')
    .trim();

  // Single-box multi-word query: `(field:"phrase"^8 OR ((field:"t1" OR name:"t1") AND ...))`
  const multiWordMatch =
    /^\((?:recording|releasegroup):"((?:[^"\\]|\\.)*)"\^8\s+OR\s+\((.+)\)\)$/i.exec(clauses);
  if (multiWordMatch) {
    const multiWordExact = unescapeLucene(multiWordMatch[1] ?? '');
    const tokenPattern =
      /\((?:recording|releasegroup):"((?:[^"\\]|\\.)*)"\s+OR\s+(?:artistname|artist):"((?:[^"\\]|\\.)*)"\)/gi;
    const multiWordTokens: string[] = [];
    let tokenMatch: RegExpExecArray | null;
    while ((tokenMatch = tokenPattern.exec(multiWordMatch[2] ?? '')) !== null) {
      const token = unescapeLucene(tokenMatch[1] ?? '');
      if (token.length > 0) {
        multiWordTokens.push(token);
      }
    }
    return {
      fields,
      arids,
      primaryTypes,
      hasSecondaryType,
      releaseToShow,
      freeText: [],
      multiWordExact,
      multiWordTokens,
    };
  }

  const fieldPattern = /([a-z]+):(?:"((?:[^"\\]|\\.)*)"|\(((?:[^)\\]|\\.)*)\)|([^\s()]+))/gi;
  let match: RegExpExecArray | null;
  const consumed: string[] = [];
  while ((match = fieldPattern.exec(clauses)) !== null) {
    const key = (match[1] ?? '').toLowerCase();
    const value = match[2] ?? match[3] ?? match[4] ?? '';
    // beets escapes Lucene metacharacters, and Soulful a phrase's quote and
    // backslash, with backslashes; undo that.
    const text = unescapeLucene(value);
    if (key === 'arid') {
      arids.push(text);
    } else if (key === 'primarytype') {
      primaryTypes.push(text);
    } else if (key === 'secondarytype' && text === '*') {
      hasSecondaryType = !/\bNOT\s+$/.test(clauses.slice(0, match.index));
    } else {
      fields.set(key, text);
    }
    consumed.push(match[0] as string);
  }
  let rest = clauses;
  for (const piece of consumed) {
    rest = rest.replace(piece, ' ');
  }
  const freeText = rest
    .replace(/\bAND\b|\bOR\b|\bNOT\b|[()]/g, ' ')
    .toLowerCase()
    .split(/\s+/)
    .filter((t) => t.length > 0);
  return {
    fields,
    arids,
    primaryTypes,
    hasSecondaryType,
    releaseToShow,
    freeText,
    multiWordExact: undefined,
    multiWordTokens: [],
  };
}

/**
 * Whether the release's artist is the one a query's artist filter names.
 * With no name, the `arid` clauses alone filter, when there are any.
 */
function artistMatches(release: FixtureRelease, name: string | undefined, arids: string[]): boolean {
  const byMbid = arids.includes(release.artistMbid.toLowerCase());
  if (name === undefined && arids.length > 0) {
    return byMbid;
  }
  return matchesText(release.artist, name) || byMbid;
}

function matchesText(haystack: string, needle: string | undefined): boolean {
  if (needle === undefined || needle.length === 0) {
    return true;
  }
  return folded(haystack).includes(needle);
}

/** The fixture artists whose name holds the query's `artist` field. */
function searchArtists(query: string): FixtureRelease[] {
  const { fields, freeText } = parseLucene(query);
  const name = fields.get('artist') ?? (freeText.length > 0 ? freeText.join(' ') : undefined);
  const seen = new Set<string>();
  return releases.filter((release) => {
    if (name === undefined || !matchesText(release.artist, name) || seen.has(release.artistMbid)) {
      return false;
    }
    seen.add(release.artistMbid);
    return true;
  });
}

/** The fixture releases holding the recording `mbid`. */
function releasesOfRecording(mbid: string): FixtureRelease[] {
  return releases.filter((release) => release.tracks.some((track) => track.mbid === mbid));
}

interface RecordingHit {
  release: FixtureRelease;
  track: FixtureTrack;
}

function matchesMultiWord(
  itemTitle: string,
  artistName: string,
  exactPhrase: string,
  tokens: string[],
): boolean {
  if (exactPhrase.length > 0 && matchesText(itemTitle, exactPhrase)) {
    return true;
  }
  if (tokens.length === 0) {
    return false;
  }
  return tokens.every(
    (token) => matchesText(itemTitle, token) || matchesText(artistName, token),
  );
}

function searchRecordings(query: string): RecordingHit[] {
  const { fields, arids, freeText, multiWordExact, multiWordTokens } = parseLucene(query);
  if (multiWordExact !== undefined) {
    const hits: RecordingHit[] = [];
    for (const release of releases) {
      for (const track of release.tracks) {
        if (matchesMultiWord(track.title, release.artist, multiWordExact, multiWordTokens)) {
          hits.push({ release, track });
        }
      }
    }
    return hits;
  }

  const title = fields.get('recording') ?? fields.get('recordingaccent');
  const artist = fields.get('artistname') ?? fields.get('artist');
  const free = freeText.join(' ');
  const hasCriteria = title !== undefined || artist !== undefined || free.length > 0;

  const hits: RecordingHit[] = [];
  for (const release of releases) {
    for (const track of release.tracks) {
      const titleOk = matchesText(track.title, title);
      const artistOk = artistMatches(release, artist, arids);
      const freeOk =
        title === undefined && artist === undefined
          ? matchesText(`${release.artist} ${track.title}`, free)
          : true;
      if (hasCriteria && titleOk && artistOk && freeOk) {
        hits.push({ release, track });
      }
    }
  }
  return hits;
}

function secondaryTypes(release: FixtureRelease): string[] {
  return release.secondaryTypes ?? [];
}

type ReleaseStatus = NonNullable<FixtureRelease['status']>;

/** The release's status; null when it has none. */
function releaseStatus(release: FixtureRelease): ReleaseStatus | null {
  return release.status === undefined ? 'Official' : release.status;
}

/**
 * A release group matches RELEASE_TO_SHOW when it has an official release or
 * its releases have no status; each fixture group holds one release.
 */
function searchReleaseGroups(query: string): FixtureRelease[] {
  const {
    fields,
    arids,
    primaryTypes,
    hasSecondaryType,
    releaseToShow,
    freeText,
    multiWordExact,
    multiWordTokens,
  } = parseLucene(query);
  if (multiWordExact !== undefined) {
    return releases.filter((release) =>
      matchesMultiWord(release.title, release.artist, multiWordExact, multiWordTokens),
    );
  }

  const title =
    fields.get('releasegroup') ?? fields.get('releasegroupaccent') ?? fields.get('release');
  const artist = fields.get('artist') ?? fields.get('artistname');
  const free = freeText.join(' ');
  const hasCriteria =
    title !== undefined || artist !== undefined || arids.length > 0 || free.length > 0;

  return releases.filter((release) => {
    const titleOk = matchesText(release.title, title);
    const artistOk = artistMatches(release, artist, arids);
    const freeOk =
      title === undefined && artist === undefined
        ? matchesText(`${release.artist} ${release.title}`, free)
        : true;
    const typeOk =
      primaryTypes.length === 0 || primaryTypes.includes(release.primaryType.toLowerCase());
    const secondaryOk =
      hasSecondaryType === undefined || hasSecondaryType === secondaryTypes(release).length > 0;
    const status = releaseStatus(release);
    const statusOk = !releaseToShow || status === 'Official' || status === null;
    return hasCriteria && titleOk && artistOk && freeOk && typeOk && secondaryOk && statusOk;
  });
}

// ---- JSON entity builders ----------------------------------------------------

/** MusicBrainz's release status ids. */
const STATUS_IDS: Record<ReleaseStatus, string> = {
  Official: '4e304316-386d-3409-af2e-78857eec5cfe',
  Bootleg: '1156806e-d06a-38bd-83f0-cf2284a808b9',
};

function artistCreditJson(release: FixtureRelease): Array<Record<string, unknown>> {
  return [
    {
      name: release.artist,
      joinphrase: '',
      artist: {
        id: release.artistMbid,
        name: release.artist,
        'sort-name': release.artist,
        disambiguation: '',
        type: 'Group',
      },
    },
  ];
}

function releaseJson(release: FixtureRelease): Record<string, unknown> {
  const status = releaseStatus(release);
  return {
    id: release.releaseMbid,
    title: release.title,
    status,
    date: release.date,
    country: 'XW',
    disambiguation: '',
    quality: 'normal',
    asin: null,
    barcode: null,
    packaging: null,
    'status-id': status === null ? null : STATUS_IDS[status],
    'release-events': [{ date: release.date, area: null }],
    'text-representation': { language: 'eng', script: 'Latn' },
    'artist-credit': artistCreditJson(release),
    'release-group': {
      id: release.releaseGroupMbid,
      title: release.title,
      'primary-type': release.primaryType,
      'first-release-date': release.date,
      'secondary-types': secondaryTypes(release),
      disambiguation: '',
    },
  };
}

function trackId(track: FixtureTrack): string {
  return `00000000-0000-4000-8000-${track.mbid.slice(0, 8)}${track.mbid.slice(-4)}`;
}

/** A recording search names the release with the one track that holds the recording. */
function releaseOfHitJson({ release, track }: RecordingHit): Record<string, unknown> {
  return {
    ...releaseJson(release),
    'track-count': release.tracks.length,
    media: [
      {
        position: 1,
        format: 'Digital Media',
        'track-count': release.tracks.length,
        'track-offset': track.position - 1,
        track: [
          {
            id: trackId(track),
            number: String(track.position),
            title: track.title,
            length: track.lengthMs,
          },
        ],
      },
    ],
  };
}

function recordingJson(hit: RecordingHit, withReleases: boolean): Record<string, unknown> {
  return {
    id: hit.track.mbid,
    title: hit.track.title,
    length: hit.track.lengthMs,
    video: false,
    disambiguation: '',
    'first-release-date': hit.release.date,
    'artist-credit': artistCreditJson(hit.release),
    aliases: [],
    isrcs: [],
    relations: [],
    ...(withReleases ? { releases: [releaseOfHitJson(hit)] } : {}),
    rating: { 'votes-count': 12, value: hit.release.rating / 20 },
    score: 100,
  };
}

function releaseGroupJson(release: FixtureRelease): Record<string, unknown> {
  return {
    id: release.releaseGroupMbid,
    title: release.title,
    'primary-type': release.primaryType,
    'secondary-types': secondaryTypes(release),
    'first-release-date': release.date,
    disambiguation: '',
    'artist-credit': artistCreditJson(release),
    releases: [releaseJson(release)],
    rating: { 'votes-count': 12, value: release.rating / 20 },
    score: 100,
  };
}

function artistJson(release: FixtureRelease): Record<string, unknown> {
  return {
    id: release.artistMbid,
    type: 'Group',
    'type-id': 'e431f5f6-b5d2-343d-8b36-72607fffb74b',
    name: release.artist,
    'sort-name': release.artist,
    'life-span': { ended: null },
  };
}

function releaseWithRecordingsJson(release: FixtureRelease): Record<string, unknown> {
  return {
    ...releaseJson(release),
    'label-info': [],
    media: [
      {
        position: 1,
        format: 'Digital Media',
        title: '',
        'track-count': release.tracks.length,
        'track-offset': 0,
        tracks: release.tracks.map((track) => ({
          id: trackId(track),
          position: track.position,
          number: String(track.position),
          title: track.title,
          length: track.lengthMs,
          'artist-credit': artistCreditJson(release),
          recording: {
            id: track.mbid,
            title: track.title,
            length: track.lengthMs,
            video: false,
            disambiguation: '',
            'first-release-date': release.date,
            'artist-credit': artistCreditJson(release),
            aliases: [],
            isrcs: [],
            relations: [],
          },
        })),
      },
    ],
  };
}

// ---- server -----------------------------------------------------------------

/** The page a search or browse asks for: `limit` (25 when not given) and `offset`. */
function requestedPage(url: URL): { limit: number; offset: number } {
  const limitParam = Number(url.searchParams.get('limit') ?? '25');
  const offsetParam = Number(url.searchParams.get('offset') ?? '0');
  return {
    limit: Number.isFinite(limitParam) && limitParam > 0 ? limitParam : 25,
    offset: Number.isFinite(offsetParam) && offsetParam > 0 ? offsetParam : 0,
  };
}

/**
 * Applies the control to beets requests: logs them, waits the latency, then
 * answers 503 when unavailable. The handler gets whether to weaken what it
 * serves.
 */
function served(
  control: MbControl,
  handler: (ctx: RouteContext, weak: boolean) => void,
): (ctx: RouteContext) => Promise<void> {
  return async (ctx) => {
    if (!isBeets(ctx.req)) {
      handler(ctx, false);
      return;
    }
    control.requests.push(ctx.url.pathname);
    if (control.latencyMs > 0) {
      await sleep(control.latencyMs);
    }
    if (control.mode === 'unavailable') {
      console.log(`[mb] unavailable: 503 for ${ctx.url.pathname}`);
      sendJson(ctx.res, 503, { error: 'Service Temporarily Unavailable' });
      return;
    }
    handler(ctx, control.mode === 'weak');
  };
}

export function createMusicBrainzServer(control: MbControl): Server {
  return createStubServer({
    name: 'musicbrainz',
    routes: [
      {
        method: 'GET',
        pattern: '/ws/2/recording',
        handler: served(control, ({ res, url }, weak) => {
          const query = url.searchParams.get('query') ?? '';
          const { limit } = requestedPage(url);
          const hits = searchRecordings(query)
            .sort((a, b) => b.release.rating - a.release.rating)
            .slice(0, limit)
            .map((hit) => (weak ? weakHit(hit) : hit));
          console.log(`[mb] recording search "${query}" -> ${hits.length}`);
          sendJson(res, 200, {
            created: new Date().toISOString(),
            count: hits.length,
            offset: 0,
            recordings: hits.map((hit) => recordingJson(hit, true)),
          });
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/recording/:id',
        handler: served(control, ({ res, params }, weak) => {
          const hit = findRecording(params.id as string);
          console.log(`[mb] recording lookup ${params.id} -> ${hit ? 'hit' : 'miss'}`);
          if (!hit) {
            sendJson(res, 404, { error: 'Not Found' });
            return;
          }
          sendJson(res, 200, recordingJson(weak ? weakHit(hit) : hit, true));
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/release-group',
        handler: served(control, ({ res, url }) => {
          const query = url.searchParams.get('query') ?? '';
          const { limit, offset } = requestedPage(url);
          const found = searchReleaseGroups(query).sort((a, b) => b.rating - a.rating);
          console.log(`[mb] release-group search "${query}" -> ${found.length}`);
          sendJson(res, 200, {
            created: new Date().toISOString(),
            count: found.length,
            offset,
            'release-groups': found.slice(offset, offset + limit).map((r) => releaseGroupJson(r)),
          });
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/artist',
        handler: served(control, ({ res, url }) => {
          // An artist search answer (GET /ws/2/artist?query=...): {created, count, offset, artists}.
          const query = url.searchParams.get('query') ?? '';
          const { limit } = requestedPage(url);
          const found = searchArtists(query);
          console.log(`[mb] artist search "${query}" -> ${found.length}`);
          sendJson(res, 200, {
            created: new Date().toISOString(),
            count: found.length,
            offset: 0,
            artists: found
              .slice(0, limit)
              .map((release) => ({ ...artistJson(release), score: 100 })),
          });
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/artist/:id',
        handler: served(control, ({ res, params }) => {
          const release = releases.find(({ artistMbid }) => artistMbid === params.id);
          console.log(`[mb] artist lookup ${params.id} -> ${release ? 'hit' : 'miss'}`);
          if (!release) {
            sendJson(res, 404, { error: 'Not Found' });
            return;
          }
          sendJson(res, 200, artistJson(release));
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/genre/all',
        handler: served(control, ({ res }) => {
          // The genre list as text/plain, one name per line (?fmt=txt).
          sendText(res, 200, `${genres.join('\n')}\n`);
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/release',
        handler: served(control, ({ res, url }, weak) => {
          const query = url.searchParams.get('query');
          const { limit, offset } = requestedPage(url);
          if (query !== null) {
            // A release search (GET /ws/2/release?query=...), used by beets album imports.
            const matched = searchReleaseGroups(query).sort((a, b) => b.rating - a.rating);
            const page = matched
              .slice(offset, offset + limit)
              .map((release) => (weak ? weakened(release) : release));
            console.log(`[mb] release search "${query}" -> ${matched.length}`);
            sendJson(res, 200, {
              created: new Date().toISOString(),
              count: matched.length,
              offset,
              releases: page.map((release) => ({ ...releaseJson(release), score: 100 })),
            });
            return;
          }
          // A release browse by recording or by release group
          // (GET /ws/2/release?recording=...&inc=release-groups, ?release-group=...&inc=media):
          // {release-count, release-offset, releases}, each release with its release group.
          const group = url.searchParams.get('release-group');
          const recording = url.searchParams.get('recording') ?? '';
          const found =
            group === null
              ? releasesOfRecording(recording)
              : releases.filter(({ releaseGroupMbid }) => releaseGroupMbid === group);
          console.log(
            `[mb] releases of ${group === null ? `recording ${recording}` : `group ${group}`} -> ${found.length}`,
          );
          sendJson(res, 200, {
            'release-count': found.length,
            'release-offset': offset,
            releases: found.slice(offset, offset + limit).map((release) => ({
              ...releaseJson(release),
              media: [{ position: 1, format: 'Digital Media', 'track-count': release.tracks.length }],
            })),
          });
        }),
      },
      {
        method: 'GET',
        pattern: '/ws/2/release/:id',
        handler: served(control, ({ res, params }, weak) => {
          const release = findRelease(params.id as string);
          console.log(`[mb] release lookup ${params.id} -> ${release ? 'hit' : 'miss'}`);
          if (!release) {
            sendJson(res, 404, { error: 'Not Found' });
            return;
          }
          sendJson(res, 200, releaseWithRecordingsJson(weak ? weakened(release) : release));
        }),
      },

      // ---- control API (specs only, not part of MusicBrainz) ----------------
      {
        method: 'POST',
        pattern: '/_control/mode',
        handler: ({ res, body }) => {
          const request = (body ?? {}) as { mode?: unknown; latencyMs?: unknown };
          const mode = request.mode as MbMode | undefined;
          if (mode !== undefined && !MB_MODES.includes(mode)) {
            sendJson(res, 400, { error: `mode must be one of ${MB_MODES.join(', ')}` });
            return;
          }
          const latencyMs = request.latencyMs;
          if (
            latencyMs !== undefined &&
            (typeof latencyMs !== 'number' || !Number.isFinite(latencyMs) || latencyMs < 0)
          ) {
            sendJson(res, 400, { error: 'latencyMs must be a number of milliseconds >= 0' });
            return;
          }
          control.mode = mode ?? control.mode;
          control.latencyMs = latencyMs ?? control.latencyMs;
          console.log(`[mb] mode ${control.mode}, beets latency ${control.latencyMs} ms`);
          sendJson(res, 200, { ok: true, mode: control.mode, latencyMs: control.latencyMs });
        },
      },
      {
        method: 'GET',
        pattern: '/_control/requests',
        handler: ({ res }) => {
          sendJson(res, 200, control.requests);
        },
      },
      {
        method: 'POST',
        pattern: '/_control/reset',
        handler: ({ res }) => {
          control.reset();
          sendJson(res, 200, { ok: true });
        },
      },
    ],
  });
}
