-- User-level switch to enable or disable Seasonal Mixes (UI cards, sidebar pin,
-- Navidrome smart playlists, and seasonal pack generation). Defaults to enabled (1)
-- so existing users keep current behavior unless they opt out in Settings > Library.
ALTER TABLE user_settings ADD COLUMN discovery_seasonal_enabled INTEGER NOT NULL DEFAULT 1;
