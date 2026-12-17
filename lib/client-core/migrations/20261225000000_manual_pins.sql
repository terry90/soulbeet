-- Track whether a pin was created manually (1) or by an auto-cache rule (0).
-- Pre-existing dynamic pins are marked pending (-1) so startup can classify
-- them using the client platform and active cache policy.
ALTER TABLE offline_pins ADD COLUMN is_manual INTEGER NOT NULL DEFAULT 1;
UPDATE offline_pins SET is_manual = -1
WHERE target_kind IN ('starred', 'weekly_radar', 'seasonal_pack', 'drive_mix');
