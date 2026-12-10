-- Sonic v2 semantic head probabilities and sparse Discogs-400 / MTG MoodTheme tag scores.

ALTER TABLE track_audio_features ADD COLUMN embedding_norm REAL;
ALTER TABLE track_audio_features ADD COLUMN discogs_tags_json TEXT;
ALTER TABLE track_audio_features ADD COLUMN moodtheme_tags_json TEXT;
ALTER TABLE track_audio_features ADD COLUMN p_instrumental REAL;
ALTER TABLE track_audio_features ADD COLUMN p_danceable REAL;
ALTER TABLE track_audio_features ADD COLUMN p_acoustic REAL;
ALTER TABLE track_audio_features ADD COLUMN p_aggressive REAL;
ALTER TABLE track_audio_features ADD COLUMN p_relaxed REAL;
ALTER TABLE track_audio_features ADD COLUMN p_happy REAL;
ALTER TABLE track_audio_features ADD COLUMN p_sad REAL;
ALTER TABLE track_audio_features ADD COLUMN p_party REAL;
ALTER TABLE track_audio_features ADD COLUMN p_engagement REAL;
ALTER TABLE track_audio_features ADD COLUMN p_approachability REAL;
