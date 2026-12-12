CREATE TABLE user_notifications (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    dedup_key TEXT,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    read_at INTEGER,
    dismissed_at INTEGER
);

CREATE INDEX idx_user_notifications_user_active
    ON user_notifications (user_id, dismissed_at, created_at DESC);

CREATE INDEX idx_user_notifications_user_unread
    ON user_notifications (user_id, dismissed_at, read_at, created_at DESC);

CREATE UNIQUE INDEX idx_user_notifications_dedup
    ON user_notifications (user_id, dedup_key)
    WHERE dedup_key IS NOT NULL;

CREATE TABLE push_subscriptions (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    platform TEXT NOT NULL CHECK (platform IN ('web', 'android_unifiedpush')),
    endpoint TEXT NOT NULL UNIQUE,
    p256dh TEXT NOT NULL,
    auth TEXT NOT NULL,
    user_agent TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    last_used_at INTEGER,
    failure_count INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_push_subscriptions_user ON push_subscriptions (user_id);
