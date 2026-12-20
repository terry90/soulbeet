ALTER TABLE user_settings ADD COLUMN scrobble_discovery_previews INTEGER NOT NULL DEFAULT 0
    CHECK (scrobble_discovery_previews IN (0, 1));
ALTER TABLE user_settings ADD COLUMN scrobble_discovery_generation INTEGER NOT NULL DEFAULT 0
    CHECK (typeof(scrobble_discovery_generation) = 'integer' AND scrobble_discovery_generation >= 0);

-- Accounts without a row used application defaults, including 10 songs per mix.
INSERT INTO user_settings (
    user_id, last_search_type, discovery_track_count, discovery_lifetime_days, discovery_playlist_name
)
SELECT id, 'album', '{"Conservative":10,"Balanced":10,"Adventurous":10}',
       '{"Conservative":7,"Balanced":7,"Adventurous":7}',
       '{"Conservative":"Comfort Zone","Balanced":"Fresh Picks","Adventurous":"Deep Cuts"}'
FROM users
WHERE NOT EXISTS (SELECT 1 FROM user_settings WHERE user_id = users.id);
