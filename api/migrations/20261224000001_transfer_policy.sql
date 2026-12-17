-- A pick can be a reordered subset of the search. Keep the actual slot durations,
-- verification level and replacement rule together with the monitor request.
ALTER TABLE jobs ADD COLUMN transfer_policy TEXT;
