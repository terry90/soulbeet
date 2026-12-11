use std::fmt;
use std::str::FromStr;

use sha2::{Digest, Sha256};

/// Maximum finite value representable in IEEE-754 binary16 (`0x7BFF`).
pub const F16_MAX_FINITE: f32 = 65_504.0;

/// Converts a single `f32` to IEEE-754 binary16 (`f16`) bits with round-to-nearest-even.
///
/// Safety clamping for embedding storage:
/// - `NaN` maps to `0.0` (`0x0000`).
/// - `+/-Inf` and finite values exceeding `+/-65504.0` clamp to `+/-65504.0` (`0x7BFF` / `0xFBFF`),
///   never producing binary16 infinity.
pub fn f32_to_f16_bits(val: f32) -> u16 {
    if val.is_nan() {
        return 0;
    }

    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;

    // Infinity (NaN already handled above): clamp to max finite f16.
    if exp == 0xFF {
        return sign | 0x7BFF;
    }

    // Zero or f32 subnormal (|val| < 2^-126): underflows to signed zero.
    if exp == 0 {
        return sign;
    }

    let unbiased = exp - 127;

    // Overflow: clamp to max finite f16 instead of Inf.
    if unbiased > 15 {
        return sign | 0x7BFF;
    }

    // Normal f16 range: unbiased exponent in -14..=15.
    if unbiased >= -14 {
        let mut h_exp = (unbiased + 15) as u32;
        let mut h_mant = mant >> 13;
        let rem = mant & 0x1FFF;
        const HALF: u32 = 0x1000;
        if rem > HALF || (rem == HALF && (h_mant & 1) != 0) {
            h_mant += 1;
            if h_mant == 0x0400 {
                h_mant = 0;
                h_exp += 1;
            }
        }
        if h_exp >= 31 {
            return sign | 0x7BFF;
        }
        return sign | ((h_exp as u16) << 10) | (h_mant as u16);
    }

    // Subnormal f16 range (and values in [-25, -15] that may round up to smallest subnormal).
    if unbiased >= -25 {
        let full_mant = mant | 0x0080_0000; // implicit leading 1 bit
        let shift = (-unbiased - 1) as u32; // in 14..=24
        let mut h_mant = full_mant >> shift;
        let rem_mask = (1u32 << shift) - 1;
        let rem = full_mant & rem_mask;
        let half = 1u32 << (shift - 1);
        if rem > half || (rem == half && (h_mant & 1) != 0) {
            h_mant += 1;
        }
        // Note: if h_mant rounds up to 0x0400, that bit pattern is exp=1, mant=0 (smallest normal).
        return sign | (h_mant as u16);
    }

    // Underflows to signed zero.
    sign
}

/// Converts IEEE-754 binary16 (`f16`) bits back to `f32`, clamping raw non-finite patterns
/// (`NaN` -> `0.0`, `+/-Inf` -> `+/-65504.0`) so decoded vectors remain finite.
pub fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let mant = (bits & 0x03FF) as u32;

    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal f16: value = (-1)^sign * mant * 2^-24.
        let mut m = mant;
        let mut e: i32 = -14;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03FF;
        let f_exp = ((e + 127) as u32) << 23;
        let f_mant = m << 13;
        return f32::from_bits(sign | f_exp | f_mant);
    }

    if exp == 31 {
        if mant == 0 {
            return if sign != 0 {
                -F16_MAX_FINITE
            } else {
                F16_MAX_FINITE
            };
        }
        return 0.0;
    }

    let f_exp = (exp + 112) << 23;
    let f_mant = mant << 13;
    f32::from_bits(sign | f_exp | f_mant)
}

/// Encodes a slice of `f32` values into little-endian IEEE-754 binary16 bytes.
pub fn encode_f16_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 2);
    for &v in values {
        out.extend_from_slice(&f32_to_f16_bits(v).to_le_bytes());
    }
    out
}

/// Decodes little-endian IEEE-754 binary16 bytes into `f32` values.
/// Any trailing odd byte is ignored; non-finite encoded values are clamped to finite bounds.
pub fn decode_f16_le(bytes: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let bits = u16::from_le_bytes([chunk[0], chunk[1]]);
        out.push(f16_bits_to_f32(bits));
    }
    out
}

/// L2-normalizes `vec` in place. Non-finite elements are zeroed first.
///
/// Returns `true` when the vector had a positive finite norm and was normalized,
/// or `false` if the vector was empty or zero-norm (leaving all elements at `0.0`).
pub fn l2_normalize(vec: &mut [f32]) -> bool {
    if vec.is_empty() {
        return false;
    }
    let mut sum_sq = 0.0f64;
    for v in vec.iter_mut() {
        if !v.is_finite() {
            *v = 0.0;
        } else {
            let x = *v as f64;
            sum_sq += x * x;
        }
    }
    let norm = sum_sq.sqrt();
    if !norm.is_finite() || norm <= 1e-12 {
        vec.fill(0.0);
        return false;
    }
    let inv = 1.0 / norm;
    for v in vec.iter_mut() {
        *v = ((*v as f64) * inv) as f32;
    }
    true
}

/// Computes the dot product of two vectors (cosine similarity when both are L2-normalized).
pub fn dot_product(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        if x.is_finite() && y.is_finite() {
            acc += (x as f64) * (y as f64);
        }
    }
    acc as f32
}

/// Fast SIMD-friendly dot product of two finite `f32` slices (cosine similarity when both are
/// L2-normalized). Intended for hot neighbor-graph loops over pre-validated index vectors.
#[inline]
pub fn dot_product_f32(a: &[f32], b: &[f32]) -> f32 {
    let len = a.len().min(b.len());
    let a = &a[..len];
    let b = &b[..len];

    let mut sum0 = 0.0f32;
    let mut sum1 = 0.0f32;
    let mut sum2 = 0.0f32;
    let mut sum3 = 0.0f32;
    let chunks = len / 4;
    for c in 0..chunks {
        let base = c * 4;
        sum0 += a[base] * b[base];
        sum1 += a[base + 1] * b[base + 1];
        sum2 += a[base + 2] * b[base + 2];
        sum3 += a[base + 3] * b[base + 3];
    }
    let mut acc = (sum0 + sum1) + (sum2 + sum3);
    for i in (chunks * 4)..len {
        acc += a[i] * b[i];
    }
    acc
}

/// Camelot wheel mode: inner ring `A` (minor) or outer ring `B` (major).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CamelotMode {
    Minor,
    Major,
}

impl CamelotMode {
    pub const fn letter(self) -> char {
        match self {
            Self::Minor => 'A',
            Self::Major => 'B',
        }
    }
}

/// Harmonic key position on the 12-hour Camelot wheel (`1A`..`12A`, `1B`..`12B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CamelotKey {
    /// Hour on the wheel in `1..=12`.
    pub number: u8,
    pub mode: CamelotMode,
}

impl CamelotKey {
    pub const fn new(number: u8, mode: CamelotMode) -> Option<Self> {
        if number >= 1 && number <= 12 {
            Some(Self { number, mode })
        } else {
            None
        }
    }

    /// Parses Camelot (`"8A"`, `"12B"`), OpenKey (`"1d"`, `"1m"`), or standard musical key
    /// notation (`"Am"`, `"C major"`, `"F# minor"`, `"Bb"`, `"Gb maj"`, `"G#m"`).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        // Normalize Unicode accidentals to ASCII.
        let normalized: String = trimmed
            .chars()
            .map(|c| match c {
                '♯' => '#',
                '♭' => 'b',
                _ => c,
            })
            .collect();
        let s = normalized.trim();

        // 1. Numeric prefixes: Camelot ("8A", "08b") or OpenKey ("1d", "12m").
        if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.len() < 2 {
                return None;
            }
            let suffix = compact.chars().last()?;
            let num_str = &compact[..compact.len() - suffix.len_utf8()];
            let num: u8 = num_str.parse().ok()?;
            if !(1..=12).contains(&num) {
                return None;
            }
            return match suffix.to_ascii_lowercase() {
                'a' => Some(Self {
                    number: num,
                    mode: CamelotMode::Minor,
                }),
                'b' => Some(Self {
                    number: num,
                    mode: CamelotMode::Major,
                }),
                'm' => Some(Self {
                    // OpenKey 1m (A minor) -> Camelot 8A
                    number: ((num + 6) % 12) + 1,
                    mode: CamelotMode::Minor,
                }),
                'd' => Some(Self {
                    // OpenKey 1d (C major) -> Camelot 8B
                    number: ((num + 6) % 12) + 1,
                    mode: CamelotMode::Major,
                }),
                _ => None,
            };
        }

        // 2. Standard musical key notation: root [accidental] [mode].
        let mut chars = s.chars().peekable();
        let root_char = chars.next()?.to_ascii_uppercase();
        let base_pc: i8 = match root_char {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };

        let mut accidental: i8 = 0;
        if let Some(&next) = chars.peek() {
            match next {
                '#' => {
                    accidental = 1;
                    chars.next();
                }
                'b' => {
                    accidental = -1;
                    chars.next();
                }
                _ => {}
            }
        }

        let rest_raw: String = chars.collect();
        let rest_trimmed = rest_raw.trim();
        let mode = if rest_trimmed.is_empty() || rest_trimmed == "M" {
            CamelotMode::Major
        } else {
            match rest_trimmed.to_ascii_lowercase().as_str() {
                "maj" | "major" | "dur" => CamelotMode::Major,
                "m" | "min" | "minor" | "-" | "moll" => CamelotMode::Minor,
                _ => return None,
            }
        };

        let pc = (base_pc + accidental).rem_euclid(12) as u8;
        let number = match mode {
            // Pitch class (C=0..B=11) -> Camelot hour for Minor (A)
            CamelotMode::Minor => match pc {
                8 => 1,  // Abm / G#m
                3 => 2,  // Ebm / D#m
                10 => 3, // Bbm / A#m
                5 => 4,  // Fm
                0 => 5,  // Cm
                7 => 6,  // Gm
                2 => 7,  // Dm
                9 => 8,  // Am
                4 => 9,  // Em
                11 => 10, // Bm
                6 => 11, // F#m / Gbm
                1 => 12, // C#m / Dbm
                _ => unreachable!(),
            },
            // Pitch class (C=0..B=11) -> Camelot hour for Major (B)
            CamelotMode::Major => match pc {
                11 => 1, // B / Cb
                6 => 2,  // F# / Gb
                1 => 3,  // Db / C#
                8 => 4,  // Ab / G#
                3 => 5,  // Eb / D#
                10 => 6, // Bb / A#
                5 => 7,  // F
                0 => 8,  // C
                7 => 9,  // G
                2 => 10, // D
                9 => 11, // A
                4 => 12, // E / Fb
                _ => unreachable!(),
            },
        };

        Some(Self { number, mode })
    }

    pub fn to_camelot_string(self) -> String {
        format!("{}{}", self.number, self.mode.letter())
    }

    /// Formats this harmonic key into standard human musical notation (e.g. `"A minor"`, `"C major"`).
    pub const fn to_musical_key_name(self) -> &'static str {
        match (self.mode, self.number) {
            (CamelotMode::Minor, 1) => "Ab minor",
            (CamelotMode::Minor, 2) => "Eb minor",
            (CamelotMode::Minor, 3) => "Bb minor",
            (CamelotMode::Minor, 4) => "F minor",
            (CamelotMode::Minor, 5) => "C minor",
            (CamelotMode::Minor, 6) => "G minor",
            (CamelotMode::Minor, 7) => "D minor",
            (CamelotMode::Minor, 8) => "A minor",
            (CamelotMode::Minor, 9) => "E minor",
            (CamelotMode::Minor, 10) => "B minor",
            (CamelotMode::Minor, 11) => "F# minor",
            (CamelotMode::Minor, 12) => "C# minor",
            (CamelotMode::Major, 1) => "B major",
            (CamelotMode::Major, 2) => "F# major",
            (CamelotMode::Major, 3) => "Db major",
            (CamelotMode::Major, 4) => "Ab major",
            (CamelotMode::Major, 5) => "Eb major",
            (CamelotMode::Major, 6) => "Bb major",
            (CamelotMode::Major, 7) => "F major",
            (CamelotMode::Major, 8) => "C major",
            (CamelotMode::Major, 9) => "G major",
            (CamelotMode::Major, 10) => "D major",
            (CamelotMode::Major, 11) => "A major",
            (CamelotMode::Major, 12) => "E major",
            _ => "Unknown",
        }
    }

    /// Harmonic mixing compatibility score in `[0.0, 1.0]`:
    /// - `1.0`: identical key (`8A <-> 8A`)
    /// - `0.9`: relative major/minor (`8A <-> 8B`) or adjacent wheel step (`8A <-> 7A` / `9A`)
    /// - `0.5`: two wheel steps in the same mode (`8A <-> 6A` / `10A`) or diagonal one step + mode switch (`8A <-> 7B` / `9B`)
    /// - `0.0`: distant keys
    pub fn compatibility(self, other: Self) -> f32 {
        let diff = (self.number as i8 - other.number as i8).abs();
        let steps = diff.min(12 - diff);
        let same_mode = self.mode == other.mode;

        match (steps, same_mode) {
            (0, true) => 1.0,
            (0, false) | (1, true) => 0.9,
            (2, true) | (1, false) => 0.5,
            _ => 0.0,
        }
    }
}

impl fmt::Display for CamelotKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.number, self.mode.letter())
    }
}

impl FromStr for CamelotKey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| format!("invalid musical/Camelot key: {s}"))
    }
}

/// Computes symmetric tempo compatibility in `[0.0, 1.0]` between two BPM values.
///
/// Supports direct tempo matching within +-12% and half/double-time matching (`0.5x` / `2.0x`)
/// within +-8%. Non-positive or non-finite values return `0.0`.
pub fn bpm_compatibility(a: f32, b: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
        return 0.0;
    }
    let ratio = (a as f64).max(b as f64) / (a as f64).min(b as f64);

    const EPS: f64 = 1e-6;
    let direct_diff = ratio - 1.0;
    let direct = if direct_diff <= 0.12 + EPS {
        1.0 - 0.8 * (direct_diff / 0.12).min(1.0)
    } else {
        0.0
    };

    let half_double_diff = (ratio - 2.0).abs() / 2.0;
    let half_double = if half_double_diff <= 0.08 + EPS {
        0.85 * (1.0 - 0.8 * (half_double_diff / 0.08).min(1.0))
    } else {
        0.0
    };

    (direct.max(half_double).clamp(0.0, 1.0)) as f32
}

/// Stable content key for a library track file, computed as lowercase SHA-256 hex of
/// `"{library_id}:{relative_path}"`.
pub fn file_key(library_id: i64, relative_path: &str) -> String {
    use std::fmt::Write;
    let digest = Sha256::digest(format!("{library_id}:{relative_path}").as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f16_roundtrip_handles_normals_subnormals_zero_and_clamping() {
        // Exact powers of two and common small embedding values.
        let normals = [
            0.0f32,
            1.0,
            -1.0,
            0.5,
            -0.25,
            0.1234,
            -0.8765,
            6.1035156e-5, // smallest positive normal f16 (2^-14)
            65_504.0,     // largest finite f16
            -65_504.0,
        ];
        let encoded = encode_f16_le(&normals);
        assert_eq!(encoded.len(), normals.len() * 2);
        let decoded = decode_f16_le(&encoded);
        for (&orig, &dec) in normals.iter().zip(decoded.iter()) {
            let tol = (orig.abs() * 1e-3).max(1e-6);
            assert!(
                (orig - dec).abs() <= tol,
                "orig={orig}, decoded={dec}, diff={}",
                (orig - dec).abs()
            );
        }

        // Subnormal f16 values: smallest positive subnormal is 2^-24 (~5.9604645e-8).
        let min_subnormal = 2.0f32.powi(-24);
        let mid_subnormal = 2.0f32.powi(-18);
        let sub_bits_min = f32_to_f16_bits(min_subnormal);
        assert_eq!(sub_bits_min, 0x0001);
        assert_eq!(f16_bits_to_f32(sub_bits_min), min_subnormal);

        let sub_bits_mid = f32_to_f16_bits(mid_subnormal);
        assert_eq!(sub_bits_mid, 0x0040);
        assert_eq!(f16_bits_to_f32(sub_bits_mid), mid_subnormal);

        let neg_sub = -3.0 * min_subnormal;
        let neg_sub_bits = f32_to_f16_bits(neg_sub);
        assert_eq!(neg_sub_bits, 0x8003);
        assert_eq!(f16_bits_to_f32(neg_sub_bits), neg_sub);

        // Zero and negative zero.
        assert_eq!(f32_to_f16_bits(0.0), 0x0000);
        assert_eq!(f32_to_f16_bits(-0.0), 0x8000);
        assert_eq!(f16_bits_to_f32(0x0000), 0.0);
        assert_eq!(f16_bits_to_f32(0x8000), 0.0);

        // NaN, +/-Inf, and overflow clamping.
        assert_eq!(f32_to_f16_bits(f32::NAN), 0x0000);
        assert_eq!(f32_to_f16_bits(f32::INFINITY), 0x7BFF);
        assert_eq!(f32_to_f16_bits(f32::NEG_INFINITY), 0xFBFF);
        assert_eq!(f32_to_f16_bits(100_000.0), 0x7BFF);
        assert_eq!(f32_to_f16_bits(-100_000.0), 0xFBFF);

        // Raw non-finite f16 bit patterns decode safely to clamped finite values.
        assert_eq!(f16_bits_to_f32(0x7C00), F16_MAX_FINITE);
        assert_eq!(f16_bits_to_f32(0xFC00), -F16_MAX_FINITE);
        assert_eq!(f16_bits_to_f32(0x7E00), 0.0);
    }

    #[test]
    fn l2_normalize_and_dot_product_handle_unit_zero_and_non_finite_vectors() {
        let mut v = vec![3.0f32, 4.0];
        assert!(l2_normalize(&mut v));
        assert!((v[0] - 0.6).abs() < 1e-6);
        assert!((v[1] - 0.8).abs() < 1e-6);
        assert!((dot_product(&v, &v) - 1.0).abs() < 1e-6);
        assert!((dot_product_f32(&v, &v) - 1.0).abs() < 1e-6);

        let long_a: Vec<f32> = (0..13).map(|i| (i as f32) * 0.1).collect();
        let long_b: Vec<f32> = (0..13).map(|i| ((13 - i) as f32) * 0.1).collect();
        assert!((dot_product_f32(&long_a, &long_b) - dot_product(&long_a, &long_b)).abs() < 1e-5);

        let mut zero = vec![0.0, 0.0, 0.0];
        assert!(!l2_normalize(&mut zero));

        let mut corrupted = vec![f32::NAN, 3.0, f32::INFINITY, 4.0];
        assert!(l2_normalize(&mut corrupted));
        assert_eq!(corrupted[0], 0.0);
        assert_eq!(corrupted[2], 0.0);
        assert!((corrupted[1] - 0.6).abs() < 1e-6);
        assert!((corrupted[3] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn camelot_key_parses_camelot_openkey_and_musical_names() {
        assert_eq!(CamelotKey::parse("8A").unwrap().to_camelot_string(), "8A");
        assert_eq!(CamelotKey::parse("08a").unwrap().to_camelot_string(), "8A");
        assert_eq!(CamelotKey::parse("12B").unwrap().to_camelot_string(), "12B");

        // OpenKey
        assert_eq!(CamelotKey::parse("1d").unwrap().to_camelot_string(), "8B"); // C major
        assert_eq!(CamelotKey::parse("1m").unwrap().to_camelot_string(), "8A"); // A minor
        assert_eq!(CamelotKey::parse("6d").unwrap().to_camelot_string(), "1B"); // B major
        assert_eq!(CamelotKey::parse("12m").unwrap().to_camelot_string(), "7A"); // D minor

        // Standard musical notation
        assert_eq!(CamelotKey::parse("Am").unwrap().to_camelot_string(), "8A");
        assert_eq!(
            CamelotKey::parse("C major").unwrap().to_camelot_string(),
            "8B"
        );
        assert_eq!(
            CamelotKey::parse("F# minor").unwrap().to_camelot_string(),
            "11A"
        );
        assert_eq!(CamelotKey::parse("Bb").unwrap().to_camelot_string(), "6B");
        assert_eq!(
            CamelotKey::parse("Gb maj").unwrap().to_camelot_string(),
            "2B"
        );
        assert_eq!(
            CamelotKey::parse("G♯m").unwrap().to_camelot_string(),
            "1A"
        );
        assert_eq!(
            CamelotKey::parse("E♭ minor").unwrap().to_camelot_string(),
            "2A"
        );

        assert_eq!(CamelotKey::parse(""), None);
        assert_eq!(CamelotKey::parse("13A"), None);
        assert_eq!(CamelotKey::parse("H minor"), None);
    }

    #[test]
    fn camelot_compatibility_matches_wheel_distances() {
        let k8a = CamelotKey::parse("8A").unwrap();
        let k8b = CamelotKey::parse("8B").unwrap();
        let k7a = CamelotKey::parse("7A").unwrap();
        let k9a = CamelotKey::parse("9A").unwrap();
        let k10a = CamelotKey::parse("10A").unwrap();
        let k1a = CamelotKey::parse("1A").unwrap();
        let k12a = CamelotKey::parse("12A").unwrap();

        assert_eq!(k8a.compatibility(k8a), 1.0);
        assert_eq!(k8a.compatibility(k8b), 0.9);
        assert_eq!(k8a.compatibility(k7a), 0.9);
        assert_eq!(k8a.compatibility(k9a), 0.9);
        assert_eq!(k8a.compatibility(k10a), 0.5);
        assert_eq!(k1a.compatibility(k12a), 0.9); // wrap-around 1 <-> 12
        assert_eq!(k8a.compatibility(k1a), 0.0);
    }

    #[test]
    fn bpm_compatibility_supports_direct_and_half_double_time() {
        assert_eq!(bpm_compatibility(120.0, 120.0), 1.0);
        assert_eq!(bpm_compatibility(120.0, 126.0), bpm_compatibility(126.0, 120.0));
        assert!(bpm_compatibility(100.0, 110.0) > 0.25);
        assert!(bpm_compatibility(100.0, 112.0) > 0.0);
        assert_eq!(bpm_compatibility(100.0, 115.0), 0.0);

        // Half / double time
        assert!((bpm_compatibility(140.0, 70.0) - 0.85).abs() < 1e-6);
        assert!(bpm_compatibility(140.0, 74.0) > 0.0);
        assert_eq!(bpm_compatibility(140.0, 85.0), 0.0);

        // Invalid BPMs
        assert_eq!(bpm_compatibility(0.0, 120.0), 0.0);
        assert_eq!(bpm_compatibility(-120.0, 120.0), 0.0);
        assert_eq!(bpm_compatibility(f32::NAN, 120.0), 0.0);
    }

    #[test]
    fn file_key_hashes_library_id_and_relative_path() {
        let k1 = file_key(1, "Daft Punk/Discovery/01 One More Time.flac");
        let k2 = file_key(1, "Daft Punk/Discovery/01 One More Time.flac");
        let k3 = file_key(2, "Daft Punk/Discovery/01 One More Time.flac");
        assert_eq!(k1.len(), 64);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
        assert!(k1.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
