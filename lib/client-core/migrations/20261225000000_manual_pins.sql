-- Automatic collections must still observe Wi-Fi preferences. Before this
-- column existed, only dynamic targets could have been created by a rule.
ALTER TABLE offline_pins ADD COLUMN is_manual INTEGER NOT NULL DEFAULT 1;
UPDATE offline_pins SET is_manual = 0
WHERE target_kind IN ('starred', 'weekly_radar', 'seasonal_pack', 'drive_mix');
