-- Raw queue indices keep duplicate tracks distinct. Existing sessions are linear.
ALTER TABLE playback_session ADD COLUMN shuffle_order_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE playback_session ADD COLUMN endless_indices_json TEXT NOT NULL DEFAULT '[]';
