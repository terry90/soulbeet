-- One device may enroll each session once. Only a digest of its secret
-- survives a restart. Sign-out and password changes end it atomically.
CREATE TABLE session_renewals (
    jti TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    credentials_version INTEGER NOT NULL,
    secret_hash TEXT NOT NULL UNIQUE
);
CREATE INDEX session_renewals_user ON session_renewals(user_id);

CREATE TRIGGER session_renewals_end_on_sign_out
AFTER INSERT ON revoked_sessions
BEGIN
    DELETE FROM session_renewals WHERE jti = NEW.jti;
END;

CREATE TRIGGER session_renewals_end_on_credential_change
AFTER UPDATE OF credentials_version ON users
WHEN NEW.credentials_version <> OLD.credentials_version
BEGIN
    DELETE FROM session_renewals WHERE user_id = NEW.id;
END;
