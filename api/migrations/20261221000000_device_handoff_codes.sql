-- Unified single-use device handoff codes for QR device pairing (`qr_pair`)
-- and zero-reconfiguration native OIDC sign-in (`oidc_native`).
-- Raw tokens and manual fallback codes are never stored in plaintext;
-- only hex-encoded SHA-256 digests are persisted.
CREATE TABLE device_handoff_codes (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('qr_pair', 'oidc_native')),
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    credentials_version INTEGER NOT NULL,
    creator_session_jti TEXT,
    token_hash TEXT NOT NULL UNIQUE,
    manual_code_hash TEXT UNIQUE,
    code_challenge TEXT,
    failed_attempts INTEGER NOT NULL DEFAULT 0,
    expires_at INTEGER NOT NULL,
    redeemed_at INTEGER,
    redeemed_device_name TEXT,
    revoked_at INTEGER,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_device_handoff_user_active
    ON device_handoff_codes(user_id, kind, expires_at);

CREATE INDEX idx_device_handoff_expires
    ON device_handoff_codes(expires_at);
