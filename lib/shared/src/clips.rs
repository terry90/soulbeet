//! Previews of songs that are not in the library: half a minute, streamed from another service.
//! "Preview" alone already names the listening of Discover, so in code these are clips.

use std::fmt;

use serde::{Deserialize, Serialize};

mod attempts;
mod rows;

pub use attempts::*;
pub use rows::*;

/// The rows that can be seen now, 25 at most.
pub const MAX_CLIP_KEYS: usize = 25;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipAsk {
    /// Catalog keys.
    pub keys: Vec<String>,
    /// Of the device, ISO 3166-1 alpha-2.
    #[serde(default)]
    pub region: Option<String>,
    /// The settled search when the rows are its results.
    #[serde(default)]
    pub words: Option<String>,
}

/// A key that is not mentioned has no clip.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipAnswer {
    #[serde(default)]
    pub clips: Vec<ClipOf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipOf {
    pub key: String,
    pub state: ClipState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipState {
    Ready {
        address: ClipAddress,
        seconds: u32,
        /// The album it is from, when that is another edition than the row shows.
        #[serde(default)]
        other_edition: Option<String>,
    },
    /// No clip for this row in this view.
    None,
    Later {
        retry_secs: u32,
    },
}

/// Where the device streams a clip from. It is never kept on disk and never written to a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClipAddress(String);

impl ClipAddress {
    pub fn new(address: String) -> Self {
        Self(address)
    }

    /// For the player alone.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ClipAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClipAddress(hidden)")
    }
}

impl fmt::Display for ClipAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("hidden")
    }
}

/// What the administrator chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipSettings {
    pub enabled: bool,
    /// None: the region of each device.
    pub region: Option<ClipRegion>,
}

impl Default for ClipSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            region: None,
        }
    }
}

/// A country where Apple sells music.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClipRegion(&'static (&'static str, &'static str, &'static str));

impl ClipRegion {
    pub fn parse(code: &str) -> Option<Self> {
        let code = code.trim();
        Self::all().find(|region| region.code().eq_ignore_ascii_case(code))
    }

    /// By name.
    pub fn all() -> impl Iterator<Item = Self> {
        REGIONS.iter().map(Self)
    }

    /// ISO 3166-1 alpha-2.
    pub fn code(self) -> &'static str {
        self.0 .0
    }

    /// ISO 3166-1 alpha-3, as Apple names the country of an answer.
    pub fn long_code(self) -> &'static str {
        self.0 .1
    }

    /// As its people write it.
    pub fn name(self) -> &'static str {
        self.0 .2
    }
}

impl fmt::Debug for ClipRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl From<ClipRegion> for String {
    fn from(region: ClipRegion) -> Self {
        region.code().to_string()
    }
}

impl TryFrom<String> for ClipRegion {
    type Error = String;

    fn try_from(code: String) -> Result<Self, String> {
        Self::parse(&code).ok_or_else(|| format!("no region {code:?}"))
    }
}

#[rustfmt::skip]
const REGIONS: &[(&str, &str, &str)] = &[
    ("AO", "AGO", "Angola"),
    ("AI", "AIA", "Anguilla"),
    ("AG", "ATG", "Antigua and Barbuda"),
    ("AR", "ARG", "Argentina"),
    ("AU", "AUS", "Australia"),
    ("AZ", "AZE", "Azərbaycan"),
    ("BS", "BHS", "Bahamas"),
    ("BB", "BRB", "Barbados"),
    ("BE", "BEL", "België / Belgique"),
    ("BZ", "BLZ", "Belize"),
    ("BJ", "BEN", "Bénin"),
    ("BM", "BMU", "Bermuda"),
    ("BO", "BOL", "Bolivia"),
    ("BA", "BIH", "Bosna i Hercegovina"),
    ("BW", "BWA", "Botswana"),
    ("BR", "BRA", "Brasil"),
    ("VG", "VGB", "British Virgin Islands"),
    ("CV", "CPV", "Cabo Verde"),
    ("CM", "CMR", "Cameroun"),
    ("CA", "CAN", "Canada"),
    ("KY", "CYM", "Cayman Islands"),
    ("CZ", "CZE", "Česko"),
    ("CL", "CHL", "Chile"),
    ("CO", "COL", "Colombia"),
    ("CG", "COG", "Congo"),
    ("CD", "COD", "Congo (RDC)"),
    ("CR", "CRI", "Costa Rica"),
    ("CI", "CIV", "Côte d’Ivoire"),
    ("ME", "MNE", "Crna Gora"),
    ("DK", "DNK", "Danmark"),
    ("DE", "DEU", "Deutschland"),
    ("DM", "DMA", "Dominica"),
    ("EC", "ECU", "Ecuador"),
    ("EE", "EST", "Eesti"),
    ("SV", "SLV", "El Salvador"),
    ("ES", "ESP", "España"),
    ("SZ", "SWZ", "Eswatini"),
    ("FJ", "FJI", "Fiji"),
    ("FR", "FRA", "France"),
    ("GA", "GAB", "Gabon"),
    ("GM", "GMB", "Gambia"),
    ("GH", "GHA", "Ghana"),
    ("GD", "GRD", "Grenada"),
    ("GT", "GTM", "Guatemala"),
    ("GW", "GNB", "Guiné-Bissau"),
    ("GY", "GUY", "Guyana"),
    ("HN", "HND", "Honduras"),
    ("HR", "HRV", "Hrvatska"),
    ("IN", "IND", "India"),
    ("ID", "IDN", "Indonesia"),
    ("IE", "IRL", "Ireland"),
    ("IS", "ISL", "Ísland"),
    ("IT", "ITA", "Italia"),
    ("JM", "JAM", "Jamaica"),
    ("KE", "KEN", "Kenya"),
    ("XK", "XKS", "Kosovë / Kosovo"),
    ("LV", "LVA", "Latvija"),
    ("LR", "LBR", "Liberia"),
    ("LT", "LTU", "Lietuva"),
    ("LU", "LUX", "Luxembourg"),
    ("MG", "MDG", "Madagascar"),
    ("HU", "HUN", "Magyarország"),
    ("MW", "MWI", "Malawi"),
    ("MY", "MYS", "Malaysia"),
    ("MV", "MDV", "Maldives"),
    ("ML", "MLI", "Mali"),
    ("MT", "MLT", "Malta"),
    ("MU", "MUS", "Mauritius"),
    ("MX", "MEX", "México"),
    ("FM", "FSM", "Micronesia"),
    ("MZ", "MOZ", "Moçambique"),
    ("MD", "MDA", "Moldova"),
    ("MS", "MSR", "Montserrat"),
    ("NA", "NAM", "Namibia"),
    ("NL", "NLD", "Nederland"),
    ("NZ", "NZL", "New Zealand"),
    ("NI", "NIC", "Nicaragua"),
    ("NE", "NER", "Niger"),
    ("NG", "NGA", "Nigeria"),
    ("NO", "NOR", "Norge"),
    ("AT", "AUT", "Österreich"),
    ("UZ", "UZB", "Oʻzbekiston"),
    ("PA", "PAN", "Panamá"),
    ("PG", "PNG", "Papua New Guinea"),
    ("PY", "PRY", "Paraguay"),
    ("PE", "PER", "Perú"),
    ("PH", "PHL", "Philippines"),
    ("PL", "POL", "Polska"),
    ("PT", "PRT", "Portugal"),
    ("DO", "DOM", "República Dominicana"),
    ("RO", "ROU", "România"),
    ("RW", "RWA", "Rwanda"),
    ("CH", "CHE", "Schweiz / Suisse / Svizzera"),
    ("SN", "SEN", "Sénégal"),
    ("SC", "SYC", "Seychelles"),
    ("AL", "ALB", "Shqipëria"),
    ("SL", "SLE", "Sierra Leone"),
    ("SG", "SGP", "Singapore"),
    ("SI", "SVN", "Slovenija"),
    ("SK", "SVK", "Slovensko"),
    ("SB", "SLB", "Solomon Islands"),
    ("ZA", "ZAF", "South Africa"),
    ("RS", "SRB", "Srbija"),
    ("LK", "LKA", "Sri Lanka"),
    ("KN", "KNA", "St. Kitts and Nevis"),
    ("LC", "LCA", "St. Lucia"),
    ("VC", "VCT", "St. Vincent and the Grenadines"),
    ("FI", "FIN", "Suomi"),
    ("SR", "SUR", "Suriname"),
    ("SE", "SWE", "Sverige"),
    ("TZ", "TZA", "Tanzania"),
    ("TD", "TCD", "Tchad"),
    ("TO", "TON", "Tonga"),
    ("TT", "TTO", "Trinidad and Tobago"),
    ("TR", "TUR", "Türkiye"),
    ("TM", "TKM", "Türkmenistan"),
    ("TC", "TCA", "Turks and Caicos Islands"),
    ("UG", "UGA", "Uganda"),
    ("GB", "GBR", "United Kingdom"),
    ("US", "USA", "United States"),
    ("UY", "URY", "Uruguay"),
    ("VU", "VUT", "Vanuatu"),
    ("VE", "VEN", "Venezuela"),
    ("VN", "VNM", "Việt Nam"),
    ("ZM", "ZMB", "Zambia"),
    ("ZW", "ZWE", "Zimbabwe"),
    ("GR", "GRC", "Ελλάδα"),
    ("CY", "CYP", "Κύπρος"),
    ("BY", "BLR", "Беларусь"),
    ("BG", "BGR", "България"),
    ("KG", "KGZ", "Кыргызстан"),
    ("MN", "MNG", "Монгол"),
    ("RU", "RUS", "Россия"),
    ("MK", "MKD", "Северна Македонија"),
    ("TJ", "TJK", "Тоҷикистон"),
    ("UA", "UKR", "Україна"),
    ("KZ", "KAZ", "Қазақстан"),
    ("AM", "ARM", "Հայաստան"),
    ("IL", "ISR", "ישראל"),
    ("JO", "JOR", "الأردن"),
    ("AE", "ARE", "الإمارات العربية المتحدة"),
    ("BH", "BHR", "البحرين"),
    ("DZ", "DZA", "الجزائر"),
    ("IQ", "IRQ", "العراق"),
    ("KW", "KWT", "الكويت"),
    ("MA", "MAR", "المغرب"),
    ("SA", "SAU", "المملكة العربية السعودية"),
    ("YE", "YEM", "اليمن"),
    ("TN", "TUN", "تونس"),
    ("OM", "OMN", "عُمان"),
    ("QA", "QAT", "قطر"),
    ("LB", "LBN", "لبنان"),
    ("LY", "LBY", "ليبيا"),
    ("EG", "EGY", "مصر"),
    ("MR", "MRT", "موريتانيا"),
    ("NP", "NPL", "नेपाल"),
    ("TH", "THA", "ไทย"),
    ("LA", "LAO", "ລາວ"),
    ("BT", "BTN", "འབྲུག"),
    ("MM", "MMR", "မြန်မာ"),
    ("GE", "GEO", "საქართველო"),
    ("KH", "KHM", "កម្ពុជា"),
    ("CN", "CHN", "中国"),
    ("TW", "TWN", "台灣"),
    ("JP", "JPN", "日本"),
    ("MO", "MAC", "澳門"),
    ("HK", "HKG", "香港"),
    ("KR", "KOR", "대한민국"),
];

/// The country in the languages of a device, `fr-CH` or `pt_BR.UTF-8`, the preferred one first. One
/// that comes with another language than the first says little about where the listener lives.
pub fn region_of_languages<'a>(languages: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut spoken = None;
    languages.into_iter().find_map(|tag| {
        let tag = tag.split(['.', '@']).next()?;
        let mut parts = tag.split(['-', '_']);
        let language = parts.next()?.to_ascii_lowercase();
        if *spoken.get_or_insert_with(|| language.clone()) != language {
            return None;
        }
        parts.find_map(ClipRegion::parse).map(|region| region.code().to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_only_seen_by_the_device() {
        let address = ClipAddress::new("https://example.invalid/clip.m4a".to_string());
        let state = ClipState::Ready {
            address: address.clone(),
            seconds: 30,
            other_edition: Some("Nevermind (Deluxe Edition)".to_string()),
        };
        assert!(!format!("{state:?} {address}").contains("example"));
        let sent = serde_json::to_string(&state).unwrap();
        assert!(sent.contains("https://example.invalid/clip.m4a"));
        assert_eq!(serde_json::from_str::<ClipState>(&sent).unwrap(), state);
    }

    #[test]
    fn a_server_and_an_app_of_two_ages_understand_each_other() {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum StateBefore {
            Ready { address: ClipAddress, seconds: u32 },
        }

        let address = ClipAddress::new("https://example.invalid/clip.m4a".to_string());
        let state = |other_edition| ClipState::Ready {
            address: address.clone(),
            seconds: 30,
            other_edition,
        };
        let old = r#"{"ready":{"address":"https://example.invalid/clip.m4a","seconds":30}}"#;
        assert_eq!(serde_json::from_str::<ClipState>(old).unwrap(), state(None));

        for other_edition in [None, Some("Nevermind (Deluxe Edition)".to_string())] {
            let new = serde_json::to_string(&state(other_edition)).unwrap();
            let StateBefore::Ready {
                address: read,
                seconds,
            } = serde_json::from_str(&new).unwrap();
            assert_eq!((read, seconds), (address.clone(), 30));
        }
    }

    #[test]
    fn an_ask_without_region_or_words_is_read() {
        let ask: ClipAsk = serde_json::from_str(r#"{"keys":["a"]}"#).unwrap();
        assert_eq!(ask.keys, ["a"]);
        assert_eq!((ask.region, ask.words), (None, None));
    }

    #[test]
    fn a_region_is_known_by_its_code_alone() {
        assert_eq!(ClipRegion::parse("fr").unwrap().long_code(), "FRA");
        assert_eq!(ClipRegion::parse(" US ").unwrap().name(), "United States");
        for code in ["", "F", "FRA", "ZZ", "KP"] {
            assert_eq!(ClipRegion::parse(code), None, "{code:?}");
        }
        let mut codes: Vec<_> = ClipRegion::all().map(ClipRegion::code).collect();
        let all = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all);
    }

    #[test]
    fn a_device_lives_where_its_first_language_is_spoken() {
        for (languages, region) in [
            (vec!["fr-CH", "en-US"], Some("CH")),
            (vec!["fr", "en-US", "fr-FR"], Some("FR")),
            (vec!["fr", "en-US"], None),
            (vec!["zh-Hant-TW"], Some("TW")),
            (vec!["pt_BR.UTF-8"], Some("BR")),
            (vec!["de_AT@euro"], Some("AT")),
            (vec!["C.UTF-8"], None),
            (vec!["en-150"], None),
            (vec![], None),
        ] {
            assert_eq!(region_of_languages(languages.clone()).as_deref(), region, "{languages:?}");
        }
    }

    #[test]
    fn a_region_travels_as_its_code() {
        let settings = ClipSettings {
            enabled: true,
            region: ClipRegion::parse("JP"),
        };
        let sent = serde_json::to_string(&settings).unwrap();
        assert_eq!(sent, r#"{"enabled":true,"region":"JP"}"#);
        assert_eq!(
            serde_json::from_str::<ClipSettings>(&sent).unwrap(),
            settings
        );
        assert!(serde_json::from_str::<ClipSettings>(r#"{"enabled":true,"region":"ZZ"}"#).is_err());
    }
}
