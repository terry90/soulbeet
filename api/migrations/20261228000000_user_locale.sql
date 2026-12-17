-- Per-user UI locale preference (NULL = follow system/browser default) and
-- per-subscription fallback locale for localized Web Push notifications.
ALTER TABLE user_settings ADD COLUMN locale TEXT DEFAULT NULL;
ALTER TABLE push_subscriptions ADD COLUMN locale TEXT DEFAULT NULL;
