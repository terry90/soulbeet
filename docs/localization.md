# Localization

Soulbeet ships with a single-source-of-truth localization pipeline shared across Web (SSR + WASM), Desktop, API (OAuth consent and Web Push), `client-core`, and Android (`:app` and `:android-media`).

This guide explains the architecture, supported languages, how to add a new language, plural and markup rules, layout overflow guards, copy guidelines, and Google Play release notes.

## Architecture Overview

```text
locales/
  locales.json         # Locale manifest (code, native name, tier, dir, plural_rule)
  _meta/*.json         # Slot metadata, max_chars budgets, context, protected_terms, Android targets
  en/*.json            # Canonical English catalogs (source of truth)
  fr/*.json            # French catalogs
  de/*.json            # German catalogs
  es/*.json            # Spanish catalogs
  ru/*.json            # Russian catalogs
       |
       +--> lib/i18n (soulbeet-i18n, compile-time codegen via build.rs)
       |      - Locale enum (with debug/feature-gated Locale::Pseudo)
       |      - Static PlainKey lookup table + typed Translator methods
       |      - CLDR plural rules + locale-aware formatters (lib/i18n/src/format.rs)
       |      - Dioxus hooks (lib/i18n/src/dioxus_hooks.rs) & context (ui/src/locale_context.rs)
       |
       +--> tools/i18n-sync (pure-Rust generator, verified in CI with --check)
              - android/app/src/main/res/values*/strings.xml          ("android": "app")
              - android/android-media/src/main/res/values*/strings.xml ("android": "media")
              - android/app/src/main/res/xml/locales_config.xml
```

### Key Design Properties

- **Single source of truth (`locales/`):** Translations are split into domain JSON files (`android.json`, `discover.json`, `errors.json`, `ios.json`, `library.json`, `nav.json`, `notifications.json`, `player.json`, `settings.json`). Keys must be globally unique across all files inside a locale directory.
- **Zero runtime JSON parsing in Rust (`lib/i18n`):** `lib/i18n/build.rs` validates every catalog at compile time and generates `generated.rs` containing `Locale`, `PlainKey`, and `Translator`. Plain keys resolve through a static lookup table (`Translator::get(PlainKey)`), while interpolated, plural, and rich-text keys generate typed methods with compile-time argument checking.
- **Disjoint Android XML resources (`tools/i18n-sync`):** Keys tagged in `locales/_meta/*.json` with `"android": "app"` are emitted only to `:app`, and keys tagged with `"android": "media"` are emitted only to `:android-media`. `i18n-sync` converts `{name}` placeholders into positional Android specifiers (`%1$s`, `%1$d`) anchored to the canonical English parameter order, escapes XML/Android special characters (`&`, `<`, `>`, `'`, `"`, `\`, `\n`, `\t`, leading `@`/`?`, and literal `%` in formatted strings), and generates `locales_config.xml` for Android 13+ per-app language settings.
- **iPhone string tables (`ios/App/Sources/`):** The iPhone app has translations for signing in (`Session/<language>.lproj/`), for the first page of Settings, General, My Library, Discovery, Account and the pages behind them (`Screens/<language>.lproj/`), for sharing a player (`Devices/<language>.lproj/`) and for alerts about shared music (`Activity/<language>.lproj/`). The rest is English. No tool writes these files: copy a changed text from `locales/` by hand. `SignInWordTests`, `SettingsWordTests` and `ShareAlertsTests` fail when a text, a plural form or a permission prompt differs from the catalogs. Use the names iOS has for its own settings, such as “Réglages” in French.

## Supported Launch Languages & Tiered Locale Policy

Soulbeet launches with five `"complete"` locales declared in `locales/locales.json`:

| Code | Native Name | English Name | Tier | Direction | Plural Rule | Play Store Locale |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `en` | English | English | `complete` | `ltr` | `en` | `en-US` |
| `fr` | Français | French | `complete` | `ltr` | `fr` | `fr-FR` |
| `de` | Deutsch | German | `complete` | `ltr` | `de` | `de-DE` |
| `es` | Español | Spanish | `complete` | `ltr` | `es` | `es-ES` |
| `ru` | Русский | Russian | `complete` | `ltr` | `slavic_ru` | `ru-RU` |

### Tiered Locale Policy (`complete` vs `community`)

Each entry in `locales/locales.json` declares a `tier`:

- **`"tier": "complete"`**: Enforces 100% compile-time key parity against `locales/en/`. Missing keys, orphan keys not present in `en`, mismatched placeholders, mismatched rich-text tag counts, missing required CLDR plural categories, `max_chars` overflows, or dropped `protected_terms` fail compilation or `cargo test -p soulbeet-i18n`. `tools/i18n-sync` also fails if any Android-tagged key is missing.
- **`"tier": "community"`**: Designed for incremental, screen-by-screen community PRs. Missing keys automatically fall back to `locales/en/` at compile time (emitting a `cargo:warning` in Rust builds) and are omitted from generated Android `values-<lang>/strings.xml` files so Android falls back cleanly to `values/strings.xml`. Translated keys are still strictly validated for JSON syntax, placeholder parity, rich-text tag parity, plural rules, and no orphan keys. Once a community locale reaches 100% key coverage and passes overflow checks, promote its tier to `"complete"`.

## Add a New Language in 5 Minutes

The example below adds Italian (`it`). For regional variants, use standard BCP-47 tags such as `pt-BR` (which `i18n-sync` automatically maps to `values-pt-rBR`).

1. **Copy the English catalog as a starting point:**
   ```bash
   cp -r locales/en locales/it
   ```
   For an incremental `"community"` PR, you may start with only the JSON files you want to translate and remove untranslated keys so they fall back to English.

2. **Register the locale in `locales/locales.json`:**
   ```json
   {
     "code": "it",
     "native_name": "Italiano",
     "english_name": "Italian",
     "tier": "community",
     "dir": "ltr",
     "plural_rule": "en"
   }
   ```
   Use `"tier": "complete"` once every key is translated and fits its `max_chars` budget.

3. **Translate the JSON files under `locales/it/`:**
   Check the matching entry in `locales/_meta/*.json` for UI slot context, `max_chars` limits, and `protected_terms`. Follow the [Idiomatic Music-App Copy Policy](#idiomatic-music-app-copy-policy--glossary) below.

4. **Add locale formatters and Android picker entries:**
   - **Rust formatters (`lib/i18n/src/format.rs`):** Add match arms for the new `Locale` variant (thousands separator, byte units, compact duration units, short month names, short ISO date order, and relative minutes/hours/days). Rust's exhaustive `match` will also point you to any other locale-aware formatting sites (such as `ui/src/components/studio/i18n.rs`).
   - **Android context (`android/android-media/src/main/kotlin/org/soulbeet/media/LocalizedContext.kt`):** Add `"it"` to `SUPPORTED_LOCALES`.
   - **Android language picker (`android/app/src/main/kotlin/org/soulbeet/app/ui/screens/SettingsSheet.kt`):** Add `"it" to "Italiano"` to `languageOptions`.
   - **iPhone language picker (`ios/App/Sources/AppLanguage.swift`):** Add `("it", "Italiano")` to `choices`.
   - Web and Desktop language pickers read `Locale::selectable()` automatically and require no manual picker edits.

5. **Run catalog validation and regenerate Android XMLs:**
   ```bash
   cargo test -p soulbeet-i18n
   cargo run -p i18n-sync
   ./scripts/check-i18n-hygiene.sh
   ```

6. **Run multi-viewport and Android layout overflow checks:**
   ```bash
   # Web / Desktop (requires ./scripts/dev-seeded.sh up)
   cd e2e && SOULBEET_E2E_LOCALE=it npm run check:cropping

   # Android Compose Robolectric overflow tests
   cd android && ./gradlew :android-media:testDebugUnitTest :app:testDebugUnitTest --no-daemon
   ```

## CLDR Plural Rules, Placeholders, and Rich Text

### Supported CLDR Plural Rules

Plural entries are JSON objects keyed by CLDR cardinal categories. `lib/i18n/build.rs` validates that every plural entry includes all required categories for its locale's `plural_rule`:

| `plural_rule` | Example Languages | Required JSON Keys | Selection Rule (`count: u64`) |
| :--- | :--- | :--- | :--- |
| `en`, `de`, `es` | English, German, Spanish, Italian | `one`, `other` | `1` -> `one`; `0` and `2+` -> `other` |
| `fr` | French | `one`, `other` | **`0` and `1` -> `one`** (e.g. `0 titre`, `1 titre`); `2+` -> `other` (`2 titres`) |
| `slavic_pl` | Polish | `one`, `few`, `many`, `other` | `1` -> `one`; ends in `2..4` excluding `12..14` -> `few`; all other integers -> `many` |
| `slavic_ru` | Russian, Ukrainian | `one`, `few`, `many`, `other` | ends in `1` excluding `11` -> `one` (`1`, `21`); ends in `2..4` excluding `12..14` -> `few` (`2..4`, `22`); `0`, `5..20`, `25..30`, etc. -> `many` |
| `arabic` | Arabic | `zero`, `one`, `two`, `few`, `many`, `other` | `0` -> `zero`; `1` -> `one`; `2` -> `two`; `mod 100` in `3..10` -> `few`; `mod 100` in `11..99` -> `many`; else `other` |
| `other_only` | Japanese, Chinese, Korean | `other` | All counts -> `other` |

Note on French (`fr`): unlike English, French uses singular for zero (`0 titre`, not `0 titres`). Always write the `one` form so it reads naturally with both `0` and `1`.

Note on Slavic rules (`slavic_pl`, `slavic_ru`): although integer counts resolve to `one`, `few`, or `many`, the `other` key is still required in JSON for CLDR completeness and Android `<plurals>` compatibility.

### Placeholders (`{name}`)

- Placeholders use single curly braces: `{count}`, `{artist}`, `{playlist}`.
- Keep placeholder names identical to `locales/en/`. Never translate `{count}` or `{artist}`.
- You may freely reorder placeholders to match target-language grammar. Both Rust (`render_template`) and Android (`i18n-sync`, which assigns positional `%1$s` / `%2$s` indices from English) preserve argument binding regardless of order.
- Escape literal braces as `{{` and `}}`.
- In plural objects, `{count}` is passed as an integer (`u64` in Rust, `%1$d` in Android `<plurals>`).

### Rich-Text Inline Markup (`<strong>`, `<code>`, `<link>`)

Only three inline tags are permitted inside translation strings:

- `<strong>...</strong>`
- `<code>...</code>`
- `<link>...</link>`

Rules enforced at compile time by `lib/i18n/build.rs`:

- No raw HTML attributes, arbitrary HTML tags, nested tags, or unclosed tags.
- Every translation must preserve the exact tag counts present in the English entry so callers iterating over `Vec<RichSegment>` attach styling and link handlers safely without injecting raw HTML.

## Overflow Prevention and Testing

Translated strings (especially German, French, and Russian) are often 20% to 40% longer than English. Soulbeet prevents clipped tabs, overflowing buttons, and wrapped pills with four layers of defense:

1. **Character budgets (`locales/_meta/*.json`):**
   Every constrained UI slot defines a `slot` and `max_chars` budget (for example, `mobile_tab` <= 13 chars, `compact_pill` <= 18 chars, `nav_action` <= 20 chars). `cargo test -p soulbeet-i18n` checks every `"complete"` locale against `max_chars` (measuring visible characters with inline markup stripped).
2. **Pseudo-localization (`Locale::Pseudo`):**
   Compiled only in debug builds (`cfg(debug_assertions)`) or with `--features pseudo-locale` (never included in release builds). It accents ASCII characters, expands string length by ~35% to 40%, and wraps strings in brackets (`[...]`) so any clipped label immediately loses its closing bracket.
   - Activate in Web/Desktop dev builds by appending `?lang=pseudo` (or `?lang=en-x-pseudo`) to the URL, or selecting Pseudo in the dev language switcher. Pseudo-localization stays client-local and is never saved to user settings.
3. **Playwright multi-locale truncation guard (`e2e/scripts/check-text-cropping.ts`):**
   Audits all primary routes across desktop (`1280x800`), tablet (`768x1024`), and compact mobile (`390x844`, `360x640`, plus `375x812` with `--all-viewports`) viewports against a running seeded dev stack (`./scripts/dev-seeded.sh up` on `http://127.0.0.1:9766`):
   ```bash
   cd e2e
   SOULBEET_E2E_LOCALE=de npm run check:cropping
   SOULBEET_E2E_LOCALE=fr npm run check:cropping
   SOULBEET_E2E_LOCALE=ru npm run check:cropping
   SOULBEET_E2E_LOCALE=pseudo npm run check:cropping -- --all-viewports
   ```
4. **Android Robolectric Compose overflow tests (`LocalizationOverflowComposeTest`):**
   `android/app/src/test/kotlin/org/soulbeet/app/ui/LocalizationOverflowComposeTest.kt` renders key Compose surfaces (navigation tabs, Now Playing utility strip, Endless feel selector, Discovery curation rows, segmented chips) at `360dp x 640dp` and both `1.0f` and `1.3f` font scales across all supported locales:
   ```bash
   cd android
   ./gradlew :app:testDebugUnitTest --tests "org.soulbeet.app.ui.LocalizationOverflowComposeTest" --no-daemon
   ```

## Idiomatic Music-App Copy Policy & Glossary

Write natural, native music-app copy (matching the tone of Spotify, Apple Music, Deezer, or Yandex Music) rather than literal word-for-word translations.

### Copy Guidelines

- Prefer short, scannable verbs and nouns for tabs, pills, and action buttons so they stay comfortably inside `max_chars`.
- Keep widely adopted music-app loanwords where native listeners use them naturally:
  - **`Playlist` / `Playlists`**: Keep `Playlists` in French, German, and Spanish (`Плейлисты` in Russian).
  - **`Mix` / `Mixes`**: Keep natural forms (`Mix Soulbeet` in French, `Soulbeet-Mixe` in German, `Mix de Soulbeet` in Spanish, `Миксы Soulbeet` in Russian).
  - **`Radio`**: Keep `Radio` in French, German, and Spanish (`Радио` in Russian).
  - **`Lossless`**: Keep `Lossless` for compact quality badges across all launch languages (and use local equivalents only in longer explanatory prose when helpful).
  - **`Apps`**: Keep `Apps` where space is tight in Western European locales (`Приложения` in Russian).
- Avoid em dashes (`U+2014`) in UI copy; use commas, colons, middle dots (`·`), or shorter sentences instead.

### Protected Brand & Technical Terms vs Translatable Nouns

Protected terms listed in `locales/_meta/*.json` (`"protected_terms"`) are enforced by `cargo test -p soulbeet-i18n` and must never be translated:

| Category | Keep Untranslated (Protected) | Translate Idiomatically (Examples) |
| :--- | :--- | :--- |
| **Product & Integrations** | `Soulbeet`, `Navidrome`, `beets`, `ListenBrainz`, `MusicBrainz`, `Discogs`, `Deezer`, `Soulseek`, `slskd`, `YouTube Music`, `NetEase`, `Internet Archive`, `Android Auto`, `Pocket ID`, `Authelia`, `Authentik`, `Keycloak` | `Library` (FR `Bibliothèque`, DE `Mediathek`, ES `Biblioteca`, RU `Медиатека`), `Discover` (FR `Découvrir`, DE `Entdecken`, ES `Explorar`, RU `Обзор`), `Activity` (FR `Activité`, DE `Aktivität`, ES `Actividad`, RU `События`), `Settings` (FR `Paramètres`, DE `Einstellungen`, ES `Ajustes`, RU `Настройки`) |
| **Audio & Playback** | `FLAC`, `MP3`, `Opus`, `AAC`, `Lossless` (badge), `ReplayGain`, `BPM`, `Camelot` | `Track` (FR `titre`, DE `Titel`, ES `canción`, RU `трек`), `Endless` (FR `Lecture continue`, DE `Endlos-Modus`, ES `Modo continuo`, RU `Автоподбор`), `Queue`, `Sleep Timer`, `Crossfade`, `Shuffle`, `Repeat`, `Lyrics` |
| **Protocols & Auth** | `OAuth`, `OIDC`, `MCP`, `PWA`, `QR`, `URL`, `HTTP`/`HTTPS`, `API`, `WebSocket` | `Sign in`, `Sign out`, `Connected devices`, `Share`, `Downloads`, `Offline` |

## Google Play Store Multi-Locale Release Notes

Both `.github/workflows/release.yml` and `.github/workflows/publish-google-play.yml` generate Play Store "What's new" files via `scripts/prepare_play_whatsnew.py` and pass `whatsNewDirectory: play-whatsnew` to `r0adkll/upload-google-play`.

### How It Works

1. `scripts/prepare_play_whatsnew.py` starts with the matching section of `CHANGELOG.md` for English. A core version such as `1.0.0` covers its prereleases too. Keep one changelog heading per core version. Updating that section leaves it marked as read for listeners who have already seen it. GitHub generates its release description separately.
2. For Android-specific notes, add files under `.github/play-whatsnew/<core-version>/` or `.github/play-whatsnew/<exact-tag>/`. An exact tag takes precedence for that language. Keep each file within 500 characters.
   - `whatsnew-en-US` (optional custom override for `CHANGELOG.md`)
   - `whatsnew-fr-FR`
   - `whatsnew-de-DE`
   - `whatsnew-es-ES`
   - `whatsnew-ru-RU`
3. The `1.0.0` folder supplies all five languages, including English, for the entire 1.0.0 series. Review the files before each beta or release. A new core version starts with the changelog unless it has its own files.

### Local Validation

Validate any checked-in Play Store release note files (filename format and 500-character limit) or preview the generated directory locally:

```bash
python3 scripts/prepare_play_whatsnew.py --check-source
python3 scripts/prepare_play_whatsnew.py --tag v1.0.0 --out-dir "$HOME/.cache/soulbeet/play-whatsnew-preview"
python3 scripts/test_release.py
```

## Quick Pre-PR Checklist

Run the bundled hygiene check before opening a localization PR:

```bash
./scripts/check-i18n-hygiene.sh
```

This runs `cargo test -p soulbeet-i18n --locked`, `cargo run -p i18n-sync --locked -- --check`, checks `locales/` manifest/typography hygiene, and runs `scripts/test_release.py`.
