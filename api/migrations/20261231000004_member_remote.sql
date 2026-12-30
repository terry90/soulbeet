ALTER TABLE users ADD COLUMN member_remote_revision INTEGER NOT NULL DEFAULT 0;

CREATE TABLE member_remote_grants (
    grant_id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL CHECK (length(device_id) BETWEEN 1 AND 128),
    device_name TEXT NOT NULL,
    member_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    CHECK (member_id <> owner_id),
    UNIQUE (owner_id, device_id, member_id)
);
CREATE INDEX member_remote_grants_member ON member_remote_grants(member_id);

-- A stale edit must still fail after the last grant disappears, including by cascade.
CREATE TRIGGER member_remote_added AFTER INSERT ON member_remote_grants
BEGIN
    UPDATE users SET member_remote_revision = member_remote_revision + 1 WHERE id = NEW.owner_id;
END;

CREATE TRIGGER member_remote_removed AFTER DELETE ON member_remote_grants
BEGIN
    UPDATE users SET member_remote_revision = member_remote_revision + 1 WHERE id = OLD.owner_id;
END;
