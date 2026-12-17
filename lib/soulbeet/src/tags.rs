//! Fresh tags for downloads and selective edits for existing library files.

use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag, TagExt};
use std::io::Seek;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The tags of the track a file was fetched for, from the metadata the search was for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WantedTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track_no: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_no: Option<u32>,
    pub disc_total: Option<u32>,
    pub date: Option<String>,
    /// The MusicBrainz ids of the wanted track, with how well the file matched it.
    pub musicbrainz: Option<MusicBrainzIds>,
    pub comment: Option<String>,
}

/// The ids of the wanted recording and release, and the match facts that decide whether the
/// file carries them: the importer trusts these ids, so a loose match must not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MusicBrainzIds {
    pub recording: String,
    pub release: String,
    /// The file's title score against the wanted title.
    pub title_score: f64,
    /// The file's album score against the wanted album.
    pub album_score: f64,
    /// How far the file's length is from the wanted one, when both are known.
    pub length_diff_s: Option<u32>,
}

impl MusicBrainzIds {
    /// Title and album scores of 0.8 or more, and a known length within 3 s.
    fn close_match(&self) -> bool {
        self.title_score >= 0.8
            && self.album_score >= 0.8
            && self.length_diff_s.is_some_and(|d| d <= 3)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TagError {
    /// The file has another name too, a landed file most likely: tags are written only on a
    /// partial file before it lands.
    #[error("{path} has more than one link, so its tags are not written")]
    Linked { path: String },
    /// Refuses to follow a symbolic link when writing tags.
    #[error("{path} is a symbolic link, so its tags are not written")]
    Symlink { path: String },
    #[error("could not read {path}: {source}")]
    Stat {
        path: String,
        source: std::io::Error,
    },
    #[error("could not read the tags of {path}: {source}")]
    Read {
        path: String,
        source: lofty::error::FileParseError,
    },
    #[error("could not write the tags of {path}: {source}")]
    Write {
        path: String,
        source: lofty::error::FileEncodingError,
    },
}

/// Existing embedded tags read from an audio file before stamping album overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExistingTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_no: Option<u32>,
    pub disc_total: Option<u32>,
    pub date: Option<String>,
}

/// Reads minimal existing tags from `path` so album as-is stamping can preserve
/// per-track titles, artists, track numbers, disc numbers, and dates when present.
pub fn read_tags(path: &Path) -> Result<ExistingTags, TagError> {
    let shown = || path.display().to_string();
    let file = lofty::read_from_path(path).map_err(|source| TagError::Read {
        path: shown(),
        source,
    })?;
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return Ok(ExistingTags::default());
    };
    let clean = |key: ItemKey| {
        tag.get_string(key)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let raw_track = clean(ItemKey::TrackNumber);
    let track_no = raw_track.as_deref().and_then(|raw| {
        raw.split('/')
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&n| n > 0)
    });
    let track_total_from_pair = raw_track.as_deref().and_then(|raw| {
        raw.split_once('/')
            .and_then(|(_, total)| total.trim().parse::<u32>().ok())
            .filter(|&n| n > 0)
    });
    let track_total = clean(ItemKey::TrackTotal)
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .or(track_total_from_pair);
    let raw_disc = clean(ItemKey::DiscNumber);
    let disc_no = raw_disc.as_deref().and_then(|raw| {
        raw.split('/')
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&n| n > 0)
    });
    let disc_total_from_pair = raw_disc.as_deref().and_then(|raw| {
        raw.split_once('/')
            .and_then(|(_, total)| total.trim().parse::<u32>().ok())
            .filter(|&n| n > 0)
    });
    let disc_total = clean(ItemKey::DiscTotal)
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .or(disc_total_from_pair);
    Ok(ExistingTags {
        title: clean(ItemKey::TrackTitle),
        artist: clean(ItemKey::TrackArtist),
        album: clean(ItemKey::AlbumTitle),
        album_artist: clean(ItemKey::AlbumArtist),
        track_no,
        track_total,
        disc_no,
        disc_total,
        date: clean(ItemKey::RecordingDate).or_else(|| clean(ItemKey::Year)),
    })
}

/// Replaces every tag of the file at `path` with `tags`: Vorbis comments for FLAC and Ogg Opus,
/// ID3v2.4 for MP3. The MusicBrainz ids go in only on a close match. Symbolic links and files
/// with more than one link are refused, and writes go through a synced sibling temp file and
/// atomic rename for crash safety and zero in-place TOCTOU.
pub fn write_tags(path: &Path, tags: &WantedTags) -> Result<(), TagError> {
    write_tags_checked(path, tags, |_| true).map(|_| ())
}

/// Check the opened source and the destination before replacing it. The
/// returned metadata belongs to the output file, even if its path is reused.
pub fn write_tags_checked(
    path: &Path,
    tags: &WantedTags,
    check: impl Fn(&std::fs::Metadata) -> bool,
) -> Result<std::fs::Metadata, TagError> {
    save_tags(path, tags, false, check)
}

/// Updates only the supplied fields of an existing track. Empty strings and
/// absent values leave the original fields, pictures and secondary tags intact.
pub fn merge_tags(path: &Path, tags: &WantedTags) -> Result<(), TagError> {
    merge_tags_checked(path, tags, |_| true).map(|_| ())
}

/// Like `write_tags_checked`, preserving fields the user did not edit.
pub fn merge_tags_checked(
    path: &Path,
    tags: &WantedTags,
    check: impl Fn(&std::fs::Metadata) -> bool,
) -> Result<std::fs::Metadata, TagError> {
    save_tags(path, tags, true, check)
}

fn save_tags(
    path: &Path,
    tags: &WantedTags,
    merge: bool,
    check: impl Fn(&std::fs::Metadata) -> bool,
) -> Result<std::fs::Metadata, TagError> {
    let shown = || path.display().to_string();
    let meta = std::fs::symlink_metadata(path).map_err(|source| TagError::Stat {
        path: shown(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        return Err(TagError::Symlink { path: shown() });
    }
    if !meta.is_file() {
        return Err(TagError::Stat {
            path: shown(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path is not a regular file",
            ),
        });
    }
    if meta.nlink() > 1 {
        return Err(TagError::Linked { path: shown() });
    }
    let read = |source| TagError::Read {
        path: shown(),
        source,
    };
    let write = |source| TagError::Write {
        path: shown(),
        source,
    };
    let stat = |source| TagError::Stat {
        path: shown(),
        source,
    };

    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let tmp = parent.join(format!(".soulbeet-tag-{}.tmp", uuid::Uuid::new_v4()));

    let unchanged = |current: &std::fs::Metadata| {
        if current.dev() != meta.dev()
            || current.ino() != meta.ino()
            || current.nlink() != 1
            || !check(current)
        {
            return Err(stat(std::io::Error::other("File changed before tagging")));
        }
        Ok(())
    };
    let res = (|| -> Result<std::fs::Metadata, TagError> {
        let mut tmp_file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(stat)?;
        {
            let mut src = std::fs::File::open(path).map_err(stat)?;
            unchanged(&src.metadata().map_err(stat)?)?;
            std::io::copy(&mut src, &mut tmp_file).map_err(stat)?;
        }

        let file = Probe::open(&tmp)
            .map_err(read)?
            .guess_file_type()
            .map_err(|source| TagError::Read {
                path: shown(),
                source: source.into(),
            })?
            .read()
            .map_err(read)?;
        let options = WriteOptions::default();
        let primary = file.primary_tag_type();
        let mut tag = if merge {
            // Some files only have a secondary tag (e.g. ID3v1). Seed the
            // new primary tag from it so readers still see the other fields.
            let mut tag = file
                .primary_tag()
                .or_else(|| file.first_tag())
                .cloned()
                .unwrap_or_else(|| Tag::new(primary));
            if tag.tag_type() != primary {
                tag.re_map(primary);
            }
            tag
        } else {
            for old in file.tags() {
                tmp_file.rewind().map_err(stat)?;
                old.tag_type()
                    .remove_from(&mut tmp_file, options)
                    .map_err(write)?;
            }
            Tag::new(primary)
        };
        let ids = tags.musicbrainz.as_ref().filter(|m| m.close_match());
        let texts = [
            (ItemKey::TrackTitle, Some(tags.title.clone())),
            (ItemKey::TrackArtist, Some(tags.artist.clone())),
            (ItemKey::AlbumTitle, Some(tags.album.clone())),
            (ItemKey::AlbumArtist, Some(tags.album_artist.clone())),
            (ItemKey::TrackNumber, tags.track_no.map(|n| n.to_string())),
            (ItemKey::TrackTotal, tags.track_total.map(|n| n.to_string())),
            (ItemKey::DiscNumber, tags.disc_no.map(|n| n.to_string())),
            (ItemKey::DiscTotal, tags.disc_total.map(|n| n.to_string())),
            (ItemKey::RecordingDate, tags.date.clone()),
            (
                ItemKey::MusicBrainzRecordingId,
                ids.map(|m| m.recording.clone()),
            ),
            (
                ItemKey::MusicBrainzReleaseId,
                ids.map(|m| m.release.clone()),
            ),
            (ItemKey::Comment, tags.comment.clone()),
        ];
        for (key, text) in texts {
            if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                tag.insert_text(key, text);
            }
        }
        tmp_file.rewind().map_err(stat)?;
        tag.save_to(&mut tmp_file, options).map_err(write)?;

        tmp_file.set_permissions(meta.permissions()).map_err(stat)?;
        tmp_file.sync_all().map_err(stat)?;
        let output = tmp_file.metadata().map_err(stat)?;
        drop(tmp_file);

        unchanged(&std::fs::symlink_metadata(path).map_err(stat)?)?;
        std::fs::rename(&tmp, path).map_err(stat)?;
        Ok(output)
    })();

    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::file::{AudioFile, FileType};
    use lofty::tag::TagType;

    /// CRC-8 (poly 0x07) of a FLAC frame header.
    fn crc8(bytes: &[u8]) -> u8 {
        let mut crc = 0u8;
        for &b in bytes {
            crc ^= b;
            for _ in 0..8 {
                crc = if crc & 0x80 != 0 {
                    (crc << 1) ^ 0x07
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    /// CRC-16 (poly 0x8005) of a FLAC frame.
    fn crc16(bytes: &[u8]) -> u16 {
        let mut crc = 0u16;
        for &b in bytes {
            crc ^= u16::from(b) << 8;
            for _ in 0..8 {
                crc = if crc & 0x8000 != 0 {
                    (crc << 1) ^ 0x8005
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    /// A mono 16-bit 44.1 kHz FLAC of `frames` frames of 4096 silent samples.
    fn flac_of_silence(frames: u64) -> Vec<u8> {
        let samples = frames * 4096;
        let mut out = b"fLaC".to_vec();
        // The last metadata block, STREAMINFO, 34 bytes.
        out.extend([0x80, 0, 0, 34]);
        out.extend(4096u16.to_be_bytes());
        out.extend(4096u16.to_be_bytes());
        out.extend([0; 6]);
        let packed: u64 = (44_100u64 << 44) | (15 << 36) | samples;
        out.extend(packed.to_be_bytes());
        out.extend([0; 16]);
        for n in 0..frames {
            // Fixed blocks of 4096 samples at 44.1 kHz, mono, 16 bits, frame number `n` < 128.
            let mut frame = vec![0xFF, 0xF8, 0xC9, 0x08, n as u8];
            frame.push(crc8(&frame));
            // A CONSTANT subframe of value 0.
            frame.extend([0x00, 0x00, 0x00]);
            frame.extend(crc16(&frame).to_be_bytes());
            out.extend(frame);
        }
        out
    }

    /// `frames` silent MPEG-1 Layer III frames, 128 kbit/s at 44.1 kHz.
    fn mp3_of_silence(frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..frames {
            let mut frame = vec![0u8; 417];
            frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
            out.extend(frame);
        }
        out
    }

    /// The CRC of an Ogg page (poly 0x04c11db7, not reflected).
    fn ogg_crc(bytes: &[u8]) -> u32 {
        let mut crc = 0u32;
        for &b in bytes {
            crc ^= u32::from(b) << 24;
            for _ in 0..8 {
                crc = if crc & 0x8000_0000 != 0 {
                    (crc << 1) ^ 0x04c1_1db7
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    /// One Ogg page of stream 1 holding `packets`, each under 255 bytes.
    fn ogg_page(kind: u8, granule: u64, sequence: u32, packets: &[&[u8]]) -> Vec<u8> {
        let mut page = b"OggS".to_vec();
        page.extend([0, kind]);
        page.extend(granule.to_le_bytes());
        page.extend(1u32.to_le_bytes());
        page.extend(sequence.to_le_bytes());
        page.extend([0; 4]);
        page.push(packets.len() as u8);
        for packet in packets {
            page.push(packet.len() as u8);
        }
        for packet in packets {
            page.extend(*packet);
        }
        let crc = ogg_crc(&page);
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        page
    }

    /// A mono Ogg Opus of `packets` silent 20 ms packets.
    fn opus_of_silence(packets: usize) -> Vec<u8> {
        let mut head = b"OpusHead".to_vec();
        head.push(1);
        head.push(1);
        head.extend(312u16.to_le_bytes());
        head.extend(48_000u32.to_le_bytes());
        head.extend([0, 0, 0]);
        let mut tags = b"OpusTags".to_vec();
        tags.extend(4u32.to_le_bytes());
        tags.extend(b"test");
        tags.extend(0u32.to_le_bytes());
        // A CELT fullband 20 ms frame with no data: silence.
        let audio: Vec<&[u8]> = vec![&[0xF8]; packets];
        let granule = 312 + 960 * packets as u64;
        let mut out = ogg_page(0x02, 0, 0, &[&head]);
        out.extend(ogg_page(0x00, 0, 1, &[&tags]));
        out.extend(ogg_page(0x04, granule, 2, &audio));
        out
    }

    fn wanted() -> WantedTags {
        WantedTags {
            title: "Wake Up".into(),
            artist: "Kowloon".into(),
            album: "Come Over".into(),
            album_artist: "Kowloon".into(),
            track_no: Some(7),
            track_total: Some(11),
            disc_no: None,
            disc_total: None,
            date: Some("2026-03-13".into()),
            musicbrainz: Some(MusicBrainzIds {
                recording: "5c0e0f5c-8c35-4b1d-9d0a-1f6f2a8b9c01".into(),
                release: "2b4e4a77-0e57-4d3e-8b4f-5d2f7c9e3a10".into(),
                title_score: 1.0,
                album_score: 1.0,
                length_diff_s: Some(1),
            }),
            comment: Some("Lossy: test".into()),
        }
    }

    /// The tags read back: the file's only tag, of its primary type.
    fn read_back(path: &Path) -> (FileType, Tag) {
        let file = lofty::read_from_path(path).unwrap();
        let types: Vec<TagType> = file.tags().iter().map(|t| t.tag_type()).collect();
        assert_eq!(types.len(), 1, "{types:?}");
        let tag = file.primary_tag().expect("a primary tag").clone();
        (file.file_type(), tag)
    }

    fn text(tag: &Tag, key: ItemKey) -> Option<&str> {
        tag.get_string(key)
    }

    #[test]
    fn tags_are_written_and_read_back_on_flac_mp3_and_opus() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes, kind, tag_type) in [
            (
                "a.flac",
                flac_of_silence(3),
                FileType::Flac,
                TagType::VorbisComments,
            ),
            ("a.mp3", mp3_of_silence(40), FileType::Mpeg, TagType::Id3v2),
            (
                "a.opus",
                opus_of_silence(50),
                FileType::Opus,
                TagType::VorbisComments,
            ),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            // Tags the fetched file came with, which the importer must not see.
            let mut old = Tag::new(tag_type);
            old.insert_text(ItemKey::TrackTitle, "Not this".into());
            old.insert_text(ItemKey::EncoderSoftware, "Lavf56.4.101".into());
            old.save_to_path(&path, WriteOptions::default()).unwrap();

            write_tags(&path, &wanted()).unwrap();

            let (file_type, tag) = read_back(&path);
            assert_eq!((file_type, tag.tag_type()), (kind, tag_type), "{name}");
            for (key, value) in [
                (ItemKey::TrackTitle, "Wake Up"),
                (ItemKey::TrackArtist, "Kowloon"),
                (ItemKey::AlbumTitle, "Come Over"),
                (ItemKey::AlbumArtist, "Kowloon"),
                (ItemKey::TrackNumber, "7"),
                (ItemKey::TrackTotal, "11"),
                (ItemKey::RecordingDate, "2026-03-13"),
                (
                    ItemKey::MusicBrainzRecordingId,
                    "5c0e0f5c-8c35-4b1d-9d0a-1f6f2a8b9c01",
                ),
                (
                    ItemKey::MusicBrainzReleaseId,
                    "2b4e4a77-0e57-4d3e-8b4f-5d2f7c9e3a10",
                ),
                (ItemKey::Comment, "Lossy: test"),
            ] {
                assert_eq!(text(&tag, key), Some(value), "{name} {key:?}");
            }
            // An Ogg file keeps its vendor string, which reads as the encoder.
            assert_ne!(
                text(&tag, ItemKey::EncoderSoftware),
                Some("Lavf56.4.101"),
                "{name}"
            );
            let file = lofty::read_from_path(&path).unwrap();
            assert!(!file.properties().duration().is_zero(), "{name}");
        }
    }

    #[test]
    fn merging_artist_and_title_preserves_library_metadata_and_cover_art() {
        use lofty::picture::{Picture, PictureType};

        // A 1x1 PNG, including image dimensions for FLAC PICTURE blocks.
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 4, 0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15,
            0, 1, 5, 1, 1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        let mut reader = png;
        let mut cover = Picture::from_reader(&mut reader).unwrap();
        cover.set_pic_type(PictureType::CoverFront);
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes, lyrics) in [
            ("a.mp3", mp3_of_silence(40), ItemKey::UnsyncLyrics),
            ("a.flac", flac_of_silence(3), ItemKey::Lyrics),
            ("a.opus", opus_of_silence(50), ItemKey::Lyrics),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let mut original = wanted();
            original.disc_no = Some(2);
            original.disc_total = Some(3);
            write_tags(&path, &original).unwrap();
            let (_, mut tag) = read_back(&path);
            tag.insert_text(ItemKey::Genre, "Ambient".into());
            tag.insert_text(lyrics, "Across the sky".into());
            tag.push_picture(cover.clone());
            tag.save_to_path(&path, WriteOptions::default()).unwrap();

            merge_tags(
                &path,
                &WantedTags {
                    artist: "Updated artist".into(),
                    title: "Updated title".into(),
                    ..Default::default()
                },
            )
            .unwrap();

            let (_, tag) = read_back(&path);
            for (key, value) in [
                (ItemKey::TrackTitle, "Updated title"),
                (ItemKey::TrackArtist, "Updated artist"),
                (ItemKey::Genre, "Ambient"),
                (lyrics, "Across the sky"),
                (ItemKey::RecordingDate, "2026-03-13"),
                (ItemKey::AlbumTitle, "Come Over"),
                (ItemKey::AlbumArtist, "Kowloon"),
                (ItemKey::Comment, "Lossy: test"),
                (ItemKey::TrackNumber, "7"),
                (ItemKey::TrackTotal, "11"),
                (ItemKey::DiscNumber, "2"),
                (ItemKey::DiscTotal, "3"),
                (
                    ItemKey::MusicBrainzRecordingId,
                    "5c0e0f5c-8c35-4b1d-9d0a-1f6f2a8b9c01",
                ),
            ] {
                assert_eq!(text(&tag, key), Some(value), "{name} {key:?}");
            }
            assert_eq!(tag.pictures().len(), 1, "{name}");
            assert_eq!(tag.pictures()[0].data(), png, "{name}");
            assert_eq!(tag.pictures()[0].pic_type(), PictureType::CoverFront);
        }
    }

    #[test]
    fn musicbrainz_ids_go_only_on_a_close_match() {
        let dir = tempfile::tempdir().unwrap();
        for (title_score, album_score, length_diff_s, written) in [
            (0.8, 0.8, Some(3), true),
            (1.0, 0.95, Some(0), true),
            (0.79, 1.0, Some(0), false),
            (1.0, 0.79, Some(0), false),
            (1.0, 1.0, Some(4), false),
            (1.0, 1.0, None, false),
        ] {
            let path = dir.path().join("a.flac");
            std::fs::write(&path, flac_of_silence(1)).unwrap();
            let mut tags = wanted();
            let ids = tags.musicbrainz.as_mut().unwrap();
            (ids.title_score, ids.album_score, ids.length_diff_s) =
                (title_score, album_score, length_diff_s);

            write_tags(&path, &tags).unwrap();

            let (_, tag) = read_back(&path);
            let case = format!("{title_score} {album_score} {length_diff_s:?}");
            assert_eq!(text(&tag, ItemKey::TrackTitle), Some("Wake Up"), "{case}");
            for (key, id) in [
                (
                    ItemKey::MusicBrainzRecordingId,
                    "5c0e0f5c-8c35-4b1d-9d0a-1f6f2a8b9c01",
                ),
                (
                    ItemKey::MusicBrainzReleaseId,
                    "2b4e4a77-0e57-4d3e-8b4f-5d2f7c9e3a10",
                ),
            ] {
                assert_eq!(text(&tag, key), written.then_some(id), "{case} {key:?}");
            }
        }
    }

    #[test]
    fn a_file_with_another_link_keeps_its_tags() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("t1");
        std::fs::write(&part, flac_of_silence(1)).unwrap();
        let mut old = Tag::new(TagType::VorbisComments);
        old.insert_text(ItemKey::TrackTitle, "As landed".into());
        old.save_to_path(&part, WriteOptions::default()).unwrap();
        let landed = dir.path().join("01.flac");
        std::fs::hard_link(&part, &landed).unwrap();
        let before = std::fs::read(&landed).unwrap();

        let e = write_tags(&part, &wanted()).unwrap_err();

        assert!(matches!(e, TagError::Linked { .. }), "{e}");
        assert_eq!(std::fs::read(&landed).unwrap(), before);
    }

    #[test]
    fn a_file_that_is_no_audio_fails_to_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.flac");
        std::fs::write(&path, b"<html>not found</html>").unwrap();
        let e = write_tags(&path, &wanted()).unwrap_err();
        assert!(matches!(e, TagError::Read { .. }), "{e}");
    }

    #[test]
    fn disc_number_and_total_round_trip_on_flac_and_mp3() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("d2.flac", flac_of_silence(1)),
            ("d2.mp3", mp3_of_silence(40)),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let mut tags = wanted();
            tags.disc_no = Some(2);
            tags.disc_total = Some(3);
            write_tags(&path, &tags).unwrap();

            let read = read_tags(&path).unwrap();
            assert_eq!(read.disc_no, Some(2), "{name}");
            assert_eq!(read.disc_total, Some(3), "{name}");
        }
    }

    #[test]
    fn write_tags_refuses_symlink_without_touching_target() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.flac");
        let link = dir.path().join("sym.flac");
        std::fs::write(&target, flac_of_silence(1)).unwrap();
        let before = std::fs::read(&target).unwrap();
        let ino_before = std::fs::symlink_metadata(&target).unwrap().ino();
        symlink(&target, &link).unwrap();

        let err = write_tags(&link, &wanted()).unwrap_err();
        assert!(matches!(err, TagError::Symlink { .. }), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), before);
        assert_eq!(std::fs::symlink_metadata(&target).unwrap().ino(), ino_before);
    }

    #[test]
    fn checked_tag_writes_reject_a_replacement_during_the_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.flac");
        let original = dir.path().join("original.flac");
        let bytes = flac_of_silence(1);
        std::fs::write(&path, &bytes).unwrap();
        let result = write_tags_checked(&path, &wanted(), |_| {
            // The input is open, but the path now names another recording.
            std::fs::rename(&path, &original).unwrap();
            std::fs::write(&path, b"replacement").unwrap();
            true
        });
        assert!(matches!(result, Err(TagError::Stat { .. })));
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        assert_eq!(std::fs::read(&original).unwrap(), bytes);
    }

    #[test]
    fn write_tags_writes_atomically_via_sibling_temp_preserving_permissions_and_cleaning_up() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.flac");
        std::fs::write(&path, flac_of_silence(2)).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let ino_before = std::fs::symlink_metadata(&path).unwrap().ino();

        write_tags(&path, &wanted()).unwrap();

        let meta_after = std::fs::symlink_metadata(&path).unwrap();
        assert_ne!(
            meta_after.ino(),
            ino_before,
            "atomic sibling temp rename must replace inode instead of mutating in place"
        );
        assert_eq!(meta_after.permissions().mode() & 0o777, 0o640);
        let (_, tag) = read_back(&path);
        assert_eq!(text(&tag, ItemKey::TrackTitle), Some("Wake Up"));

        // Verify no leftover .soulbeet-tag-*.tmp files after success or failure.
        let bad = dir.path().join("bad.flac");
        std::fs::write(&bad, b"not audio").unwrap();
        let _ = write_tags(&bad, &wanted()).unwrap_err();
        assert_eq!(std::fs::read(&bad).unwrap(), b"not audio");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".soulbeet-tag-"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
    }
}
