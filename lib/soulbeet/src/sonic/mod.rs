pub mod discogs400;
pub mod features;
pub mod index;
pub mod islands;
pub mod moodtheme;
pub mod worker;

pub use discogs400::{discogs_display_label, discogs_parent_genre};
pub use moodtheme::{moodtheme_display_label, moodtheme_raw_label};
pub use features::{
    bpm_compatibility, decode_f16_le, dot_product, dot_product_f32, encode_f16_le,
    f16_bits_to_f32, f32_to_f16_bits, file_key, l2_normalize, CamelotKey, CamelotMode,
    F16_MAX_FINITE,
};
pub use index::{
    SonicIndex, SonicSemanticMeta, SonicSnapshot, SonicTrackEntry, SonicTrackMeta, UpsertOutcome,
    DEFAULT_TOP_NEIGHBORS_K,
};
pub use islands::{
    build_taste_islands, build_user_taste_centroid, rerank_candidates_by_sonic, ComputedIsland,
    IslandTrackInput, RerankCandidate, TasteIslandsResult,
};
pub use worker::{
    probe_sonic_runtime, probe_sonic_runtime_with, SonicAnalysisResult, SonicRuntimeInfo,
    SonicWorkerError, SonicWorkerProcess, DEFAULT_SONIC_DIR, DEFAULT_SONIC_MODEL_FILE,
    DEFAULT_SONIC_MODEL_NAME, DEFAULT_TRACK_TIMEOUT,
};
