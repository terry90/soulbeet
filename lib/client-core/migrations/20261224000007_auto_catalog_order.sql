-- Keep artist and album browsing in the same order as the letters on the car display.
CREATE INDEX idx_artists_auto_name ON artists(name COLLATE auto_name, id);
CREATE INDEX idx_albums_auto_name ON albums(name COLLATE auto_name, id);
