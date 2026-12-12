// Deterministic API staging for repository screenshots.
//
// `stageOutside` answers the footer's GitHub version check locally, permits
// loopback requests (the local app + local mock Navidrome/stubs), and blocks
// any external host so screenshots never depend on the internet.
//
// `stageApp` enriches local endpoints with realistic, clean showcase data
// (Library Insights, Endless continuation, Play a Mood full audio analysis,
// Library Care health cards, and System Readiness) while preserving live
// mock-navidrome artwork, albums, playlists, and search.

import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import type { Page, Route } from '@playwright/test';
import { expect } from '@playwright/test';
import { baseUrl, e2eRoot } from '../helpers/env.js';

/** The user's single personal library folder, as a typical install mounts it. */
const LIBRARY = { id: 'dev-folder-library', user_id: '00000000-0000-0000-0000-000000000000', name: 'Library', path: '/music/library' };
const FOLDERS = [LIBRARY];

/** Library Insights counts, matching the seeded Studio dataset. */
const LIBRARY_STATS = {
  total_tracks: 2384,
  rated_tracks: 612,
  unrated_tracks: 1772,
  average_rating: 4.1,
  rating_distribution: [18, 42, 134, 248, 170],
  total_albums: 214,
  total_artists: 131,
  total_plays: 14826,
  total_duration_secs: 571200,
  top_played_artists: [
    ['Hollow Pines', 642],
    ['Beach House', 518],
    ['Bonobo', 436],
    ['Khruangbin', 389],
    ['Radiohead', 344],
    ['Vela Norte', 298],
  ],
  top_played_tracks: [
    { song_id: 'song-moth', title: 'Moth Lantern', artist: 'Hollow Pines', album: 'Night Garden', play_count: 148, rating: 5, duration: 252 },
    { song_id: 'song-antenna', title: 'Quiet Antenna', artist: 'Vela Norte', album: 'Senders', play_count: 131, rating: 5, duration: 238 },
    { song_id: 'song-wisteria', title: 'Wisteria', artist: 'Hollow Pines', album: 'Night Garden', play_count: 119, rating: 5, duration: 303 },
    { song_id: 'song-lanterns', title: 'Paper Lanterns', artist: 'Static Harbor', album: 'Glass Atlas', play_count: 104, rating: 4, duration: 274 },
  ],
  genres: [
    ['Indie Rock', 412],
    ['Dream Pop', 288],
    ['Electronic', 251],
    ['Shoegaze', 174],
    ['Folk', 163],
    ['Post-Rock', 121],
  ],
};

/** Endless continuation queue tracks using real mock-navidrome IDs. */
const ENDLESS_NEXT = {
  tracks: [
    {
      song_id: 'song-lanterns',
      title: 'Paper Lanterns',
      artist: 'Static Harbor',
      album: 'Glass Atlas',
      album_id: 'al-glass-atlas',
      cover_art_id: 'song-lanterns',
      duration: 274,
      rating: 4,
      starred: true,
      is_discovery: false,
      reason_label: 'Similar vibe',
      replay_gain: null,
      score: 0.94,
      suffix: 'flac',
      content_type: 'audio/flac',
    },
    {
      song_id: 'song-antenna',
      title: 'Quiet Antenna',
      artist: 'Vela Norte',
      album: 'Senders',
      album_id: 'al-senders',
      cover_art_id: 'song-antenna',
      duration: 238,
      rating: 5,
      starred: true,
      is_discovery: false,
      reason_label: 'Harmonic flow',
      replay_gain: null,
      score: 0.91,
      suffix: 'flac',
      content_type: 'audio/flac',
    },
    {
      song_id: 'song-kiln',
      title: 'Kiln Weather',
      artist: 'Marrow Choir',
      album: 'Copper Season',
      album_id: 'al-copper-season',
      cover_art_id: 'song-kiln',
      duration: 221,
      rating: 4,
      starred: true,
      is_discovery: false,
      reason_label: 'Related artist',
      replay_gain: null,
      score: 0.89,
      suffix: 'flac',
      content_type: 'audio/flac',
    },
    {
      song_id: 'song-midnight',
      title: 'Solstice Echoes',
      artist: 'Luma Drift',
      album: 'Solstice Echoes',
      album_id: 'al-solstice',
      cover_art_id: 'song-midnight',
      duration: 265,
      rating: 5,
      starred: true,
      is_discovery: false,
      reason_label: 'Same mood',
      replay_gain: null,
      score: 0.87,
      suffix: 'flac',
      content_type: 'audio/flac',
    },
  ],
  feel: 'balanced',
  used_sonic: true,
};

/** Background audio analysis status for Settings > System & Health. */
const SONIC_STATUS = {
  available: true,
  state: 'idle',
  analyzed_tracks: 2384,
  total_tracks: 2384,
  pending_tracks: 0,
  failed_tracks: 0,
  workers: 2,
  paused: false,
  yield_reason: null,
  model_name: 'Full Library Analysis',
  last_error: null,
};

/** Clean System Readiness checklist for Settings > System & Health and Library Care. */
const SYSTEM_READINESS = {
  overall: 'ready',
  checked_at: '2026-12-12T04:00:00Z',
  checks: [
    {
      id: 'music_server',
      title: 'Music Library Connection',
      severity: 'ready',
      summary: 'Connected to your music server and ready to browse and play.',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: false,
      technical_detail: null,
    },
    {
      id: 'library_scanner',
      title: 'Automatic Library Refresh',
      severity: 'ready',
      summary: 'New downloads, updated artwork, and tag edits appear automatically.',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: false,
      technical_detail: null,
    },
    {
      id: 'downloads',
      title: 'Music Downloads',
      severity: 'ready',
      summary: 'Download sources are online and ready to fetch music.',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: false,
      technical_detail: null,
    },
    {
      id: 'library_organizer',
      title: 'Library Tagging & Import',
      severity: 'ready',
      summary: 'Track tagging, album matching, and library imports are ready.',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: false,
      technical_detail: null,
    },
    {
      id: 'audio_analysis',
      title: 'Audio Analysis',
      severity: 'ready',
      summary: 'Ready (2,384 of 2,384 tracks analyzed).',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: false,
      technical_detail: null,
    },
    {
      id: 'storage',
      title: 'Storage & Folder Access',
      severity: 'ready',
      summary: 'Music storage and download folders are writable and healthy.',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: false,
      technical_detail: null,
    },
    {
      id: 'library_paths',
      title: 'Folder Isolation & Path Mapping',
      severity: 'ready',
      summary: 'Library paths align cleanly with your music server.',
      impact: null,
      fix_hint: null,
      action_label: null,
      action_route: null,
      admin_only_fix: true,
      technical_detail: null,
    },
  ],
};

/** Full-tier Play a Mood capabilities & facets. */
const VIBE_CAPABILITIES = {
  tier: 'full_audio',
  analyzed_tracks: 2384,
  full_profile_tracks: 2384,
  total_tracks: 2384,
  indexing_active: false,
  status_note: null,
  available_styles: [
    { label: 'Dream Pop', track_count: 288 },
    { label: 'Indie Rock', track_count: 412 },
    { label: 'Electronic', track_count: 251 },
    { label: 'Shoegaze', track_count: 174 },
    { label: 'Ambient', track_count: 138 },
    { label: 'Post-Rock', track_count: 121 },
    { label: 'Folk', track_count: 163 },
    { label: 'Synth-pop', track_count: 94 },
  ],
  available_decades: [
    { decade: 1980, label: '1980s', start_year: 1980, end_year: 1989, track_count: 184 },
    { decade: 1990, label: '1990s', start_year: 1990, end_year: 1999, track_count: 342 },
    { decade: 2000, label: '2000s', start_year: 2000, end_year: 2009, track_count: 516 },
    { decade: 2010, label: '2010s', start_year: 2010, end_year: 2019, track_count: 728 },
    { decade: 2020, label: '2020s', start_year: 2020, end_year: 2029, track_count: 614 },
  ],
  presets: [
    {
      id: 'late_night_calm',
      title: 'Late Night Calm',
      subtitle: 'Quiet, mellow tracks to wind down with',
      filter: {
        energy_max: 42,
        bpm_max: 108,
        feels: ['chill', 'late_night'],
        styles: [],
        rotation: 'all_library',
      },
    },
    {
      id: 'upbeat_sunny',
      title: 'Upbeat & Sunny',
      subtitle: 'Bright, lively grooves with forward momentum',
      filter: {
        energy_min: 58,
        bpm_min: 104,
        feels: ['upbeat', 'danceable'],
        styles: [],
        rotation: 'all_library',
      },
    },
    {
      id: 'focus_instrumental',
      title: 'Focus Instrumental',
      subtitle: 'Steady, distraction-free soundscapes',
      filter: {
        energy_min: 20,
        energy_max: 65,
        feels: ['instrumental'],
        styles: [],
        rotation: 'all_library',
      },
    },
    {
      id: 'deep_cuts',
      title: 'Deep Cuts',
      subtitle: 'Beloved tracks you have not played in a while',
      filter: {
        feels: [],
        styles: [],
        rotation: 'rediscover',
      },
    },
  ],
};

/** Preview tracks returned by Play a Mood using real mock-navidrome song IDs. */
const VIBE_PREVIEW_TRACKS = [
  {
    song_id: 'song-moth',
    discovery_track_id: null,
    artist: 'Hollow Pines',
    title: 'Moth Lantern',
    album: 'Night Garden',
    duration_s: 252,
    owned: true,
    rating: 5,
    starred: true,
    reason: null,
    culture_bucket: null,
    suffix: 'flac',
    content_type: 'audio/flac',
  },
  {
    song_id: 'song-wisteria',
    discovery_track_id: null,
    artist: 'Hollow Pines',
    title: 'Wisteria',
    album: 'Night Garden',
    duration_s: 303,
    owned: true,
    rating: 5,
    starred: true,
    reason: null,
    culture_bucket: null,
    suffix: 'flac',
    content_type: 'audio/flac',
  },
  {
    song_id: 'song-midnight',
    discovery_track_id: null,
    artist: 'Luma Drift',
    title: 'Solstice Echoes',
    album: 'Solstice Echoes',
    duration_s: 265,
    owned: true,
    rating: 5,
    starred: true,
    reason: null,
    culture_bucket: null,
    suffix: 'flac',
    content_type: 'audio/flac',
  },
  {
    song_id: 'song-antenna',
    discovery_track_id: null,
    artist: 'Vela Norte',
    title: 'Quiet Antenna',
    album: 'Senders',
    duration_s: 238,
    owned: true,
    rating: 5,
    starred: true,
    reason: null,
    culture_bucket: null,
    suffix: 'flac',
    content_type: 'audio/flac',
  },
  {
    song_id: 'song-velvet',
    discovery_track_id: null,
    artist: 'Orchid Telegraph',
    title: 'Velvet Horizon',
    album: 'Velvet Horizon',
    duration_s: 318,
    owned: true,
    rating: 5,
    starred: true,
    reason: null,
    culture_bucket: null,
    suffix: 'flac',
    content_type: 'audio/flac',
  },
  {
    song_id: 'song-lanterns',
    discovery_track_id: null,
    artist: 'Static Harbor',
    title: 'Paper Lanterns',
    album: 'Glass Atlas',
    duration_s: 274,
    owned: true,
    rating: 4,
    starred: true,
    reason: null,
    culture_bucket: null,
    suffix: 'flac',
    content_type: 'audio/flac',
  },
];

/** Library Care health audit report with balanced, realistic maintenance counts. */
const LIBRARY_CARE_AUDIT = {
  audited_at: '2026-12-12T04:00:00Z',
  sample_limit: 50,
  folders_audited: [
    {
      folder_id: 'dev-folder-library',
      name: 'Library',
      exists: true,
      path: '/music/library',
    },
  ],
  summary: {
    total_songs_in_navidrome: 2384,
    total_audio_files_on_disk: 2385,
    untracked_on_disk: 1,
    missing_in_navidrome: 0,
    split_albums: 1,
    missing_mbids: 2,
    missing_cover_art: 3,
    missing_lyrics: 14,
  },
  truncated: false,
  untracked_on_disk: [
    {
      filename: '05 Night Garden (Acoustic Demo).flac',
      relative_path: 'Hollow Pines/Night Garden/05 Night Garden (Acoustic Demo).flac',
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
    },
  ],
  missing_in_navidrome: [],
  split_albums: [
    {
      album: 'Glass Atlas',
      artist: 'Static Harbor',
      folders: ['dev-folder-library', 'dev-folder-shared'],
      folder_names: ['Library', 'Shared'],
      track_count: 9,
    },
  ],
  missing_mbids: [
    {
      song_id: 'song-static-tape',
      title: 'Static Tape Loop',
      artist: 'Orchid Telegraph',
      album: 'Velvet Horizon',
      folder_id: 'dev-folder-library',
    },
    {
      song_id: 'song-oxide',
      title: 'Oxide Glow',
      artist: 'Marrow Choir',
      album: 'Copper Season',
      folder_id: 'dev-folder-library',
    },
  ],
  missing_cover_art: [
    {
      album: 'Northbound Ephemera',
      artist: 'Cinder Vale',
      album_id: 'al-northbound',
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      track_count: 8,
      sample_song_id: 'tri-2',
    },
    {
      album: 'Minuit Analogique',
      artist: 'Clair Obscur',
      album_id: 'al-minuit',
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      track_count: 7,
      sample_song_id: 'tri-3',
    },
    {
      album: 'Velvet Horizon',
      artist: 'Orchid Telegraph',
      album_id: 'al-velvet',
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      track_count: 6,
      sample_song_id: 'song-velvet',
    },
  ],
  missing_lyrics: [
    {
      song_id: 'song-cold-frame',
      title: 'Cold Frame',
      artist: 'Hollow Pines',
      album: 'Night Garden',
      folder_id: 'dev-folder-library',
    },
    {
      song_id: 'song-greenhouse',
      title: 'Greenhouse Radio',
      artist: 'Hollow Pines',
      album: 'Night Garden',
      folder_id: 'dev-folder-library',
    },
    {
      song_id: 'song-telemetry',
      title: 'Night Telemetry',
      artist: 'Vela Norte',
      album: 'Senders',
      folder_id: 'dev-folder-library',
    },
    {
      song_id: 'song-harbor',
      title: 'Low Tide Lights',
      artist: 'Static Harbor',
      album: 'Glass Atlas',
      folder_id: 'dev-folder-library',
    },
  ],
};

const LIBRARY_CARE_BACKFILL_PREVIEW = {
  total_matching: 17,
  previewed_count: 4,
  would_write_artwork: 3,
  would_write_lyrics: 14,
  already_present: 1,
  not_found: 0,
  errors: 0,
  entries: [
    {
      song_id: 'tri-2',
      title: 'Snowline Telemetry',
      artist: 'Cinder Vale',
      album: 'Northbound Ephemera',
      artwork_status: 'would_write',
      lyrics_status: 'would_write',
      synced_lyrics: true,
      note: 'Cover Art Archive 1200x1200 + synced LRC',
    },
    {
      song_id: 'tri-3',
      title: 'Rue des Etoiles',
      artist: 'Clair Obscur',
      album: 'Minuit Analogique',
      artwork_status: 'would_write',
      lyrics_status: 'would_write',
      synced_lyrics: true,
      note: 'Cover Art Archive 1000x1000 + synced LRC',
    },
    {
      song_id: 'song-cold-frame',
      title: 'Cold Frame',
      artist: 'Hollow Pines',
      album: 'Night Garden',
      artwork_status: 'already_present',
      lyrics_status: 'would_write',
      synced_lyrics: true,
      note: 'Synced LRC from LRCLIB',
    },
    {
      song_id: 'song-telemetry',
      title: 'Night Telemetry',
      artist: 'Vela Norte',
      album: 'Senders',
      artwork_status: 'already_present',
      lyrics_status: 'would_write',
      synced_lyrics: true,
      note: 'Synced LRC from LRCLIB',
    },
  ],
};

const LIBRARY_CARE_DUPLICATES = {
  total_groups: 2,
  total_extra_copies: 2,
  groups: [
    {
      group_key: 'hollow pines::moth lantern',
      artist: 'Hollow Pines',
      title: 'Moth Lantern',
      same_recording: true,
      recommended_keep_song_id: 'song-moth',
      copies: [
        {
          song_id: 'song-moth',
          title: 'Moth Lantern',
          artist: 'Hollow Pines',
          album: 'Night Garden',
          album_id: 'al-night-garden',
          format: 'FLAC',
          bitrate_kbps: 1480,
          duration_secs: 252,
          file_size_bytes: 34_820_000,
          starred: true,
          rating: 5,
          play_count: 148,
          is_lossless: true,
          is_own_folder: true,
          folder_id: 'dev-folder-library',
          folder_label: 'Library',
        },
        {
          song_id: 'song-moth-mp3',
          title: 'Moth Lantern',
          artist: 'Hollow Pines',
          album: 'Night Garden (Promo)',
          album_id: 'al-night-garden',
          format: 'MP3',
          bitrate_kbps: 320,
          duration_secs: 252,
          file_size_bytes: 10_080_000,
          starred: false,
          rating: 0,
          play_count: 3,
          is_lossless: false,
          is_own_folder: true,
          folder_id: 'dev-folder-library',
          folder_label: 'Library',
        },
      ],
    },
    {
      group_key: 'vela norte::quiet antenna',
      artist: 'Vela Norte',
      title: 'Quiet Antenna',
      same_recording: true,
      recommended_keep_song_id: 'song-antenna',
      copies: [
        {
          song_id: 'song-antenna',
          title: 'Quiet Antenna',
          artist: 'Vela Norte',
          album: 'Senders',
          album_id: 'al-senders',
          format: 'FLAC',
          bitrate_kbps: 1411,
          duration_secs: 238,
          file_size_bytes: 31_400_000,
          starred: true,
          rating: 5,
          play_count: 131,
          is_lossless: true,
          is_own_folder: true,
          folder_id: 'dev-folder-library',
          folder_label: 'Library',
        },
        {
          song_id: 'song-antenna-aac',
          title: 'Quiet Antenna',
          artist: 'Vela Norte',
          album: 'Senders (Web Single)',
          album_id: 'al-senders',
          format: 'M4A',
          bitrate_kbps: 256,
          duration_secs: 238,
          file_size_bytes: 7_640_000,
          starred: false,
          rating: 0,
          play_count: 1,
          is_lossless: false,
          is_own_folder: true,
          folder_id: 'dev-folder-library',
          folder_label: 'Library',
        },
      ],
    },
  ],
};

const LIBRARY_CARE_LOW_BITRATE = {
  total: 4,
  offset: 0,
  limit: 50,
  items: [
    {
      song_id: 'song-relay',
      title: 'Substation Relay',
      artist: 'Vela Norte',
      album: 'Senders',
      album_id: 'al-senders',
      format: 'MP3',
      bitrate_kbps: 192,
      duration_secs: 211,
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      recording_mbid: 'a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d',
      has_musicbrainz_match: true,
      is_own_folder: true,
      archival_eligible: true,
      active_upgrade_status: null,
    },
    {
      song_id: 'song-oxide',
      title: 'Oxide Glow',
      artist: 'Marrow Choir',
      album: 'Copper Season',
      album_id: 'al-copper-season',
      format: 'MP3',
      bitrate_kbps: 192,
      duration_secs: 198,
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      recording_mbid: 'b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e',
      has_musicbrainz_match: true,
      is_own_folder: true,
      archival_eligible: true,
      active_upgrade_status: 'queued',
    },
    {
      song_id: 'song-breakwater',
      title: 'Breakwater Hymn',
      artist: 'Static Harbor',
      album: 'Glass Atlas',
      album_id: 'al-glass-atlas',
      format: 'M4A',
      bitrate_kbps: 256,
      duration_secs: 289,
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      recording_mbid: 'c3d4e5f6-a7b8-4c9d-0e1f-2a3b4c5d6e7f',
      has_musicbrainz_match: true,
      is_own_folder: true,
      archival_eligible: true,
      active_upgrade_status: null,
    },
    {
      song_id: 'song-static-tape',
      title: 'Static Tape Loop',
      artist: 'Orchid Telegraph',
      album: 'Velvet Horizon',
      album_id: 'al-velvet',
      format: 'MP3',
      bitrate_kbps: 160,
      duration_secs: 184,
      folder_id: 'dev-folder-library',
      folder_name: 'Library',
      recording_mbid: null,
      has_musicbrainz_match: false,
      is_own_folder: true,
      archival_eligible: false,
      active_upgrade_status: null,
    },
  ],
};

/** Changes the JSON object the app answers `route` with by `edit`. */
async function edited(route: Route, edit: (body: Record<string, unknown>) => Record<string, unknown>): Promise<void> {
  const response = await route.fetch();
  expect(response.ok(), `${route.request().url()}: ${response.status()}`).toBeTruthy();
  await route.fulfill({ response, json: edit((await response.json()) as Record<string, unknown>) });
}

function isLoopbackHost(url: URL, appHost: string): boolean {
  return url.host === appHost || url.hostname === '127.0.0.1' || url.hostname === 'localhost';
}

/**
 * Answers the page's requests to external hosts locally. Call before the page
 * loads; the returned list fills with any unexpected external URLs that were
 * blocked so no picture depends on the network.
 */
export async function stageOutside(page: Page): Promise<string[]> {
  const appHost = new URL(baseUrl).host;
  const outside: string[] = [];
  // Routes run newest first, so this one only sees what the others leave.
  await page.route(
    (url) => !isLoopbackHost(url, appHost),
    (route) => {
      outside.push(route.request().url());
      return route.abort('blockedbyclient');
    },
  );

  // The footer compares its version with the one on GitHub: the same, here.
  await page.route('https://raw.githubusercontent.com/**/api/Cargo.toml', (route) =>
    route.fulfill({ contentType: 'text/plain', body: readFileSync(join(dirname(e2eRoot), 'api', 'Cargo.toml'), 'utf8') }),
  );
  return outside;
}

/** Answers app endpoints with rich, deterministic showcase data. Call before page load. */
export async function stageApp(page: Page): Promise<void> {
  // Release notes modal should never cover screenshots.
  await page.route('**/api/changelog/seen', (route) =>
    route.fulfill({ json: { major: 9999, minor: 0, patch: 0 } }),
  );

  // All services, importer, and storage report Ready.
  await page.route('**/api/system/health', (route) =>
    route.fulfill({
      json: {
        downloader_online: true,
        downloader_failure: null,
        downloaders: [
          { id: 'slskd', name: 'Soulseek (slskd)', online: true, failure: null },
          { id: 'archive', name: 'Internet Archive', online: true, failure: null },
        ],
        importer: {
          level: 'Ready',
          issues: [],
          facts: [
            ['Beets', '2.5.1 (ready)'],
            ['Plugins', 'fetchart, lyrics, replaygain, lastgenre'],
          ],
        },
        navidrome_online: true,
        navidrome_failure: null,
        storage: {
          level: 'Ready',
          issues: [],
          facts: [
            ['Library root', '/music/library (writable)'],
            ['Downloads', '/downloads (same mount, hardlinks enabled)'],
          ],
        },
      },
    }),
  );

  await page.route('**/api/auth/me', (route) =>
    edited(route, (me) => ({ ...me, navidrome_status: 'Connected' })),
  );

  await page.route('**/api/navidrome/library-stats', (route) => route.fulfill({ json: LIBRARY_STATS }));

  await page.route('**/api/folders', (route) =>
    route.request().method() === 'GET' ? route.fulfill({ json: FOLDERS }) : route.fallback(),
  );
  await page.route('**/api/folder', (route) =>
    route.request().method() === 'GET' ? route.fulfill({ json: LIBRARY }) : route.fallback(),
  );

  // Endless Playback & Background Audio Analysis
  await page.route('**/api/endless/next', (route) => route.fulfill({ json: ENDLESS_NEXT }));
  await page.route('**/api/system/sonic', (route) => route.fulfill({ json: SONIC_STATUS }));
  await page.route('**/api/system/readiness', (route) => route.fulfill({ json: SYSTEM_READINESS }));

  // Append adaptive Daily Mixes to the real seeded Discover mixes when the local
  // dev stack has not yet built sonic clusters.
  await page.route('**/api/discovery/contextual-mixes*', async (route) => {
    const pathname = new URL(route.request().url()).pathname;
    if (pathname !== '/api/discovery/contextual-mixes') {
      return route.fallback();
    }
    const response = await route.fetch();
    expect(response.ok(), `${route.request().url()}: ${response.status()}`).toBeTruthy();
    const existing = (await response.json()) as Record<string, unknown>[];
    const hasDaily = existing.some(
      (item) => typeof item.slug === 'string' && item.slug.startsWith('taste_island_'),
    );
    if (hasDaily) {
      return route.fulfill({ response, json: existing });
    }
    const dailyMixes = [
      {
        slug: 'taste_island_core_1',
        kind: 'moment',
        i18n_key: 'mix.taste_island.core',
        custom_name: null,
        custom_description: null,
        built_in: true,
        country_code: null,
        local_pct: null,
        owned_pct: 100,
        offline_priority: false,
        exclude_from_core_taste: false,
        steering: null,
        active_from: null,
        active_until: null,
        expires_at: null,
        navidrome_playlist_id: null,
        weather_badge: null,
        track_count: 25,
        target_tracks: 25,
        taste_island: {
          island_index: 1,
          specialty: null,
          anchor_artists: ['Hollow Pines', 'Static Harbor', 'Marrow Choir'],
          top_tags: ['Dream Pop', 'Indie Rock', 'Shoegaze'],
          pool_size: 428,
          avg_bpm: 104,
          avg_energy_pct: 48,
        },
      },
      {
        slug: 'taste_island_core_2',
        kind: 'moment',
        i18n_key: 'mix.taste_island.core',
        custom_name: null,
        custom_description: null,
        built_in: true,
        country_code: null,
        local_pct: null,
        owned_pct: 100,
        offline_priority: false,
        exclude_from_core_taste: false,
        steering: null,
        active_from: null,
        active_until: null,
        expires_at: null,
        navidrome_playlist_id: null,
        weather_badge: null,
        track_count: 25,
        target_tracks: 25,
        taste_island: {
          island_index: 2,
          specialty: null,
          anchor_artists: ['Vela Norte', 'Clair Obscur'],
          top_tags: ['Electronic', 'Synth-pop'],
          pool_size: 312,
          avg_bpm: 118,
          avg_energy_pct: 66,
        },
      },
      {
        slug: 'taste_island_core_3',
        kind: 'moment',
        i18n_key: 'mix.taste_island.core',
        custom_name: null,
        custom_description: null,
        built_in: true,
        country_code: null,
        local_pct: null,
        owned_pct: 100,
        offline_priority: false,
        exclude_from_core_taste: false,
        steering: null,
        active_from: null,
        active_until: null,
        expires_at: null,
        navidrome_playlist_id: null,
        weather_badge: null,
        track_count: 25,
        target_tracks: 25,
        taste_island: {
          island_index: 3,
          specialty: null,
          anchor_artists: ['Luma Drift', 'Orchid Telegraph'],
          top_tags: ['Ambient', 'Post-Rock'],
          pool_size: 264,
          avg_bpm: 88,
          avg_energy_pct: 32,
        },
      },
    ];
    return route.fulfill({ response, json: [...existing, ...dailyMixes] });
  });

  // Play a Mood Vibe Mixer (full audio tier + live match preview)
  await page.route('**/api/vibe/capabilities', (route) => route.fulfill({ json: VIBE_CAPABILITIES }));
  await page.route('**/api/vibe/preview', (route) => {
    const raw = route.request().postDataJSON() as {
      req?: { filter?: Record<string, unknown> };
      filter?: Record<string, unknown>;
    } | null;
    const filter = raw?.req?.filter ?? raw?.filter ?? {};
    const feels = Array.isArray(filter.feels) ? (filter.feels as string[]) : [];
    const hasCustom = feels.length > 0 || filter.energy_max !== undefined || filter.energy_min !== undefined;
    return route.fulfill({
      json: {
        matching_count: hasCustom ? 142 : 2384,
        eligible_total: 2384,
        tier: 'full_audio',
        summary: hasCustom
          ? 'Quiet, late-night atmosphere with mellow energy and steady warmth.'
          : 'Your full library is ready to mix across energy, pace, feel, and era.',
        summary_tags: hasCustom ? ['Calm energy (0-42%)', 'Up to 108 BPM', 'Chill', 'Late Night'] : ['All Library'],
        generated_title: hasCustom ? 'Late Night Calm' : 'Library Mix',
        tracks: VIBE_PREVIEW_TRACKS,
      },
    });
  });

  // Library Care Studio endpoints
  await page.route('**/api/library-care/audit', (route) => route.fulfill({ json: LIBRARY_CARE_AUDIT }));
  await page.route('**/api/library-care/backfill/status', (route) => route.fulfill({ json: null }));
  await page.route('**/api/library-care/backfill/preview', (route) =>
    route.fulfill({ json: LIBRARY_CARE_BACKFILL_PREVIEW }),
  );
  await page.route('**/api/library-care/duplicates*', (route) => route.fulfill({ json: LIBRARY_CARE_DUPLICATES }));
  await page.route('**/api/library-care/low-bitrate', (route) => route.fulfill({ json: LIBRARY_CARE_LOW_BITRATE }));

  // Enrich the Driftwood Codes catalog search with its three fixture tracks so
  // the Unified Search showcase shows both cover art and Acquire & Play rows.
  await page.route('**/api/metadata/search/unified', async (route) => {
    const raw = route.request().postDataJSON() as { input?: { query?: string }; query?: string } | null;
    const q = (raw?.input?.query ?? raw?.query ?? '').trim().toLowerCase();
    if (q !== 'driftwood codes') {
      return route.fallback();
    }
    const response = await route.fetch();
    expect(response.ok(), `${route.request().url()}: ${response.status()}`).toBeTruthy();
    const body = (await response.json()) as Record<string, unknown>;
    const coverUrl = 'https://coverartarchive.org/release/6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e/front-250';
    return route.fulfill({
      response,
      json: {
        ...body,
        provider: 'deezer',
        fallback_used: false,
        tracks: [
          {
            id: 'd4e5f6a7-b8c9-4d0e-1f2a-3b4c5d6e7f8a',
            title: 'Tidal Memory',
            artist: 'Static Harbor',
            artist_id: '1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f',
            album_id: '6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e',
            album_title: 'Driftwood Codes',
            release_date: '2021-11-02',
            duration: '04:18',
            duration_secs: 258,
            mbid: 'd4e5f6a7-b8c9-4d0e-1f2a-3b4c5d6e7f8a',
            release_mbid: '6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e',
            cover_url: coverUrl,
            provider: 'deezer',
          },
          {
            id: 'e5f6a7b8-c9d0-4e1f-2a3b-4c5d6e7f8a9b',
            title: 'Rust and Salt',
            artist: 'Static Harbor',
            artist_id: '1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f',
            album_id: '6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e',
            album_title: 'Driftwood Codes',
            release_date: '2021-11-02',
            duration: '03:54',
            duration_secs: 234,
            mbid: 'e5f6a7b8-c9d0-4e1f-2a3b-4c5d6e7f8a9b',
            release_mbid: '6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e',
            cover_url: coverUrl,
            provider: 'deezer',
          },
          {
            id: 'f6a7b8c9-d0e1-4f2a-3b4c-5d6e7f8a9b0c',
            title: 'Lighthouse Arithmetic',
            artist: 'Static Harbor',
            artist_id: '1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f',
            album_id: '6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e',
            album_title: 'Driftwood Codes',
            release_date: '2021-11-02',
            duration: '05:12',
            duration_secs: 312,
            mbid: 'f6a7b8c9-d0e1-4f2a-3b4c-5d6e7f8a9b0c',
            release_mbid: '6a2b3c4d-0b5f-4c7a-9d2e-3f4a5b6c7d8e',
            cover_url: coverUrl,
            provider: 'deezer',
          },
        ],
      },
    });
  });
}
