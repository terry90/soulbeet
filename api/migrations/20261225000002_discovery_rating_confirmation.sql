-- A lost reply (or restart between the two writes) must not turn a quality
-- rating into an external instruction to remove or promote a discovery track.
ALTER TABLE discovery_tracks ADD COLUMN rating_unconfirmed INTEGER NOT NULL DEFAULT 0;
