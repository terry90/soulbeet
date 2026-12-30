//! The tables of the core export that the catalog is made of, their columns in the order of
//! `admin/sql/CreateTables.sql` of musicbrainz-server.

use crate::copy::Table;

/// The version of that file, which an export names in `SCHEMA_SEQUENCE`.
pub const SCHEMA_SEQUENCE: &str = "31";

const REDIRECT: &[&str] = &["gid", "new_id", "created"];
const LINK: &[&str] = &[
    "id",
    "link",
    "entity0",
    "entity1",
    "edits_pending",
    "last_updated",
    "link_order",
    "entity0_credit",
    "entity1_credit",
];
const KIND: &[&str] = &["id", "name", "parent", "child_order", "description", "gid"];

pub const AREA: Table = Table {
    name: "area",
    columns: &[
        "id",
        "gid",
        "name",
        "type",
        "edits_pending",
        "last_updated",
        "begin_date_year",
        "begin_date_month",
        "begin_date_day",
        "end_date_year",
        "end_date_month",
        "end_date_day",
        "ended",
        "comment",
    ],
};
pub const ISO_3166_1: Table = Table {
    name: "iso_3166_1",
    columns: &["area", "code"],
};
pub const ARTIST_TYPE: Table = Table {
    name: "artist_type",
    columns: KIND,
};
pub const RELEASE_GROUP_PRIMARY_TYPE: Table = Table {
    name: "release_group_primary_type",
    columns: KIND,
};
pub const RELEASE_GROUP_SECONDARY_TYPE: Table = Table {
    name: "release_group_secondary_type",
    columns: KIND,
};
pub const RELEASE_STATUS: Table = Table {
    name: "release_status",
    columns: KIND,
};
pub const MEDIUM_FORMAT: Table = Table {
    name: "medium_format",
    columns: &[
        "id",
        "name",
        "parent",
        "child_order",
        "year",
        "has_discids",
        "description",
        "gid",
    ],
};
pub const ARTIST: Table = Table {
    name: "artist",
    columns: &[
        "id",
        "gid",
        "name",
        "sort_name",
        "begin_date_year",
        "begin_date_month",
        "begin_date_day",
        "end_date_year",
        "end_date_month",
        "end_date_day",
        "type",
        "area",
        "gender",
        "comment",
        "edits_pending",
        "last_updated",
        "ended",
        "begin_area",
        "end_area",
    ],
};
pub const ARTIST_ALIAS: Table = Table {
    name: "artist_alias",
    columns: &[
        "id",
        "artist",
        "name",
        "locale",
        "edits_pending",
        "last_updated",
        "type",
        "sort_name",
        "begin_date_year",
        "begin_date_month",
        "begin_date_day",
        "end_date_year",
        "end_date_month",
        "end_date_day",
        "primary_for_locale",
        "ended",
    ],
};
pub const ARTIST_GID_REDIRECT: Table = Table {
    name: "artist_gid_redirect",
    columns: REDIRECT,
};
pub const ARTIST_CREDIT: Table = Table {
    name: "artist_credit",
    columns: &[
        "id",
        "name",
        "artist_count",
        "ref_count",
        "created",
        "edits_pending",
        "gid",
    ],
};
pub const ARTIST_CREDIT_NAME: Table = Table {
    name: "artist_credit_name",
    columns: &["artist_credit", "position", "artist", "name", "join_phrase"],
};
pub const RELEASE_GROUP: Table = Table {
    name: "release_group",
    columns: &[
        "id",
        "gid",
        "name",
        "artist_credit",
        "type",
        "comment",
        "edits_pending",
        "last_updated",
    ],
};
pub const RELEASE_GROUP_ALIAS: Table = Table {
    name: "release_group_alias",
    columns: &[
        "id",
        "release_group",
        "name",
        "locale",
        "edits_pending",
        "last_updated",
        "type",
        "sort_name",
        "begin_date_year",
        "begin_date_month",
        "begin_date_day",
        "end_date_year",
        "end_date_month",
        "end_date_day",
        "primary_for_locale",
        "ended",
    ],
};
pub const RELEASE_GROUP_GID_REDIRECT: Table = Table {
    name: "release_group_gid_redirect",
    columns: REDIRECT,
};
pub const RELEASE_GROUP_SECONDARY_TYPE_JOIN: Table = Table {
    name: "release_group_secondary_type_join",
    columns: &["release_group", "secondary_type", "created"],
};
pub const RELEASE: Table = Table {
    name: "release",
    columns: &[
        "id",
        "gid",
        "name",
        "artist_credit",
        "release_group",
        "status",
        "packaging",
        "language",
        "script",
        "barcode",
        "comment",
        "edits_pending",
        "quality",
        "last_updated",
    ],
};
pub const RELEASE_COUNTRY: Table = Table {
    name: "release_country",
    columns: &["release", "country", "date_year", "date_month", "date_day"],
};
pub const RELEASE_UNKNOWN_COUNTRY: Table = Table {
    name: "release_unknown_country",
    columns: &["release", "date_year", "date_month", "date_day"],
};
pub const RELEASE_GID_REDIRECT: Table = Table {
    name: "release_gid_redirect",
    columns: REDIRECT,
};
pub const MEDIUM: Table = Table {
    name: "medium",
    columns: &[
        "id",
        "release",
        "position",
        "format",
        "name",
        "edits_pending",
        "last_updated",
        "track_count",
        "gid",
    ],
};
pub const RECORDING: Table = Table {
    name: "recording",
    columns: &[
        "id",
        "gid",
        "name",
        "artist_credit",
        "length",
        "comment",
        "edits_pending",
        "last_updated",
        "video",
    ],
};
pub const RECORDING_ALIAS: Table = Table {
    name: "recording_alias",
    columns: &[
        "id",
        "recording",
        "name",
        "locale",
        "edits_pending",
        "last_updated",
        "type",
        "sort_name",
        "begin_date_year",
        "begin_date_month",
        "begin_date_day",
        "end_date_year",
        "end_date_month",
        "end_date_day",
        "primary_for_locale",
        "ended",
    ],
};
pub const RECORDING_GID_REDIRECT: Table = Table {
    name: "recording_gid_redirect",
    columns: REDIRECT,
};
pub const ISRC: Table = Table {
    name: "isrc",
    columns: &["id", "recording", "isrc", "edits_pending", "created"],
};
pub const TRACK: Table = Table {
    name: "track",
    columns: &[
        "id",
        "gid",
        "recording",
        "medium",
        "position",
        "number",
        "name",
        "artist_credit",
        "length",
        "edits_pending",
        "last_updated",
        "is_data_track",
    ],
};
pub const TRACK_GID_REDIRECT: Table = Table {
    name: "track_gid_redirect",
    columns: REDIRECT,
};
pub const URL: Table = Table {
    name: "url",
    columns: &["id", "gid", "url", "edits_pending", "last_updated"],
};
pub const L_ARTIST_URL: Table = Table {
    name: "l_artist_url",
    columns: LINK,
};
pub const L_RELEASE_URL: Table = Table {
    name: "l_release_url",
    columns: LINK,
};
pub const L_RELEASE_GROUP_URL: Table = Table {
    name: "l_release_group_url",
    columns: LINK,
};
pub const L_RECORDING_URL: Table = Table {
    name: "l_recording_url",
    columns: LINK,
};
