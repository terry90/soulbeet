# Working on Soulbeet

Soulbeet is a self-hosted music player, downloader and library manager. The Rust server uses Axum and SQLite. Web and desktop use Dioxus 0.7. Android and Android Auto use Kotlin with a Rust core shared with desktop.

Start with the listener's workflow. Trace a similar action through the affected clients, server and storage. Identify what must stay unchanged and where a change could lose data or repeat expensive work.

Run commands from the repository root. See [Development](docs/development.md) for setup and [Clients](docs/clients.md) for platform behavior. Start the web app with `dx serve --platform web`.

## Product Philosophy (Mandatory)

**Delightful UX, powerful app.**

Soulbeet should feel effortless to someone who simply loves music,
while giving demanding users deep control over their experience.
The application absorbs complexity so the listener doesn't have to.

This principle applies to every feature, interaction, setting, screen,
and platform (Web, Desktop, Android).

### Design for simplicity

- Minimize the cognitive effort required to accomplish anything.
- Make the primary action immediately obvious.
- Prefer intelligent defaults and automatic behavior over asking
  users to make decisions they are unlikely to understand or care about.
- Reveal complexity progressively, when it becomes relevant.
- Keep everyday workflows short, predictable, and enjoyable.
- Use familiar language and consistent names throughout the application.
- Avoid unnecessary controls, explanatory paragraphs, badges,
  confirmations, and visual noise.
- Healthy systems should stay quiet. Surface problems when they
  require attention, with a clear way to resolve them.
- Make interactions feel responsive, intentional, and satisfying
  through immediate feedback, thoughtful transitions, and continuity.

### Preserve power

- Maintain opinionated defaults that deliver an excellent experience
  without configuration.
- Give power users meaningful control through Advanced settings
  and contextual actions.
- Express preferences in terms of outcomes users understand.
  Keep implementation details internal.
- Advanced settings must follow the same standards of clarity,
  usability, accessibility, and visual polish as the rest of the app.
- Clearly communicate whether preferences apply to the current
  device or the entire account.
- Preserve existing user preferences when simplifying interfaces.
- Never hide consequential behavior involving privacy, data sharing,
  permanent deletion, or unexpected resource consumption.

### Where functionality belongs

| Type of functionality | Where it belongs |
|---|---|
| Frequent, everyday action | Directly accessible |
| Action relevant to a specific context | Contextual controls |
| Common personal preference | Regular settings |
| Specialized behavior or fine-tuning | Advanced settings |
| Server-wide configuration | Administration |
| Implementation detail | Internal code |
| Troubleshooting information | Expandable diagnostics |

A configurable value in the code does not automatically justify
a user-facing setting. Every exposed choice must serve a real need.

### Mandatory design review

Before implementing or modifying any user-facing feature, ask:

1. What is the user actually trying to accomplish?
2. Can we accomplish it with fewer interactions or decisions?
3. Can Soulbeet make a sensible decision automatically?
4. Does this information need to be visible right now?
5. Would someone unfamiliar with the underlying technology understand it?
6. Should this belong in the main interface, a contextual action,
   regular settings, Advanced settings, or nowhere in the UI?
7. Can we simplify existing functionality while introducing this feature?
8. Does the result feel delightful to use?

Actively challenge unnecessary complexity, including existing complexity
in the area being changed. Raise opportunities to simplify beyond the
requested scope for discussion.

Adding functionality should not automatically increase the perceived
complexity of the application.

## Where to make a change

| Task | Start here |
| --- | --- |
| Web routes and screens | `web/src/main.rs`, `web/src/views/` |
| Shared Dioxus components and contexts | `ui/src/` |
| Desktop player | `desktop/src/` |
| Android and Android Auto | `android/app/`, `android/android-media/` |
| Offline library, sync and cache for desktop and Android | `lib/client-core/` |
| Request and response types shared across builds | `lib/shared/` |
| Translations and generated resources | `locales/`, `lib/i18n/`, `tools/i18n-sync/` |
| Server functions and MCP tools | `api/src/server_fns/`, `api/src/mcp/` and their shared logic in `api/src/core/` |
| SQLx models, authentication and runtime configuration | `api/src/models/`, `api/src/auth.rs`, `api/src/models/app_config.rs` |
| Downloads and imports | `api/src/core/acquire/`, `api/src/server_fns/download/`, `api/src/import_queue/` |
| Recommendations and mixes | `lib/soulbeet/src/engine/`, [Discovery](docs/discovery.md) |
| Browser and MCP integration tests | `e2e/`, [Playwright workflow](.github/workflows/e2e.yml) |

## Implementation rules

- Gate server-only imports and helpers in `api/`, `ui/` and `web/` with `#[cfg(feature = "server")]`. In `web/`, use `#[cfg(feature = "web")]` for browser-only code. Keep `lib/shared` lightweight and WASM-compatible.
- Server function signatures are the API contract. Keep them and their types available to both builds. Check callers on every affected platform. Put logic shared by HTTP and MCP handlers in `api/src/core/`.
- Use Dioxus HTTP macros such as `#[get]` and `#[post]` with `auth: AuthSession` for signed-in users or `AdminSession` for admin-only operations. Re-export handlers from `api/src/server_fns/mod.rs`. Wrap authenticated UI calls in `auth.call(...)` so a 401 clears the session.
- Call hooks unconditionally at the top level. Release signal reads before writing. Reuse shared components and contexts.
- Keep provider-specific behavior behind the traits in `lib/soulbeet/src/traits.rs`. Follow the [download backend contract](docs/download-backends.md). Check registration and `reload_providers()` in `api/src/services.rs`. Verify third-party behavior against upstream source.
- Each music folder has its own [beets database](docs/beets.md#library-databases). Route library file deletions through `api/src/core/delete_guard/`. Preserve [checks for other listeners and pending work](docs/mcp.md#what-every-deletion-checks).
- Keep self-hosted installs working at different addresses. Reuse `api/src/base_url.rs` for the public origin. Keep credentials and signed URLs out of logs, fixtures and screenshots.
- Fix the underlying cause. Install required dependencies. Never add a fallback or silently substitute another tool, font or implementation to work around a missing prerequisite.

## Interface changes

- **Write for listeners.** Use warm, familiar music language everywhere, including prototypes, tooltips and empty states. Think “Daily Mixes” or “Your Sound”. Keep technical jargon, internal names like “Sonic”, algorithms and raw scores out of the interface.
- **Localize new copy.** Start in `locales/en/`. Update `locales/_meta/` and all complete locales. Follow the [localization guide](docs/localization.md) for placeholders, plurals and length limits. Regenerate Android resources with `cargo run -p i18n-sync`, commit the generated changes and run `bash scripts/check-i18n-hygiene.sh`.

### Tailwind CSS

When adding, changing or removing classes in `web/src/`, `ui/src/`, `desktop/src/` or `web/assets/input.css`, regenerate and commit `web/assets/tailwind.css` **before testing, taking screenshots or opening a PR**.

```sh
npm ci && npx @tailwindcss/cli -i ./web/assets/input.css -o ./web/assets/tailwind.css
```

## Database and persisted data upgrades

- Keep committed migrations in `api/migrations/` and `lib/client-core/migrations/` byte-for-byte unchanged, including comments. A preview build may already have applied them. Append a migration with a unique, higher version.
- On a checksum mismatch, identify the build that wrote it, restore the original migration and retest with the old history intact. Only discard databases you created as disposable fixtures.
- For any change to persisted data, including preferences, caches, queues, offline downloads and credentials, test an in-place upgrade from a populated previous build, a second restart and a fresh install. Verify the affected data and behavior. Add a regression test that reads the old format.
- Run `bash scripts/check-upgrades.sh` before shipping. Pass the last distributed preview commit as an extra baseline when relevant. See [Testing upgrades](docs/development.md#testing-upgrades).
- For Android persistence changes, install over the previous APK on an emulator without clearing storage. Check Library, playback state and refresh after restart.

## Verification before delivery

- For bugs, reproduce the reported sequence on the affected build when available. Add a regression test that fails on the old behavior and runs in CI.
- Exercise relevant first-use, warm, repeated, reversed, interrupted and restart paths. Measure requests, bytes, database writes and jobs where they occur. Check that repeated actions do not duplicate work or affect unrelated items.

Start with focused tests. Choose checks for each area touched. For changes shared by the server and browser, check both builds. The [test workflow](.github/workflows/test.yml) includes platform dependencies and lint commands.

| Change | Check |
| --- | --- |
| Server and shared libraries | `cargo test --workspace --exclude desktop --features server,dioxus/server --lib --locked` |
| Web routes | `cargo test -p web --features server,dioxus/server --bins --locked` |
| Browser build | `cargo check -p web --target wasm32-unknown-unknown --no-default-features --features web --locked` |
| Providers and discovery | `cargo test -p soulbeet --lib --locked` |
| Native client core | `cargo test -p client-core --locked` |
| Desktop | `cargo test -p desktop --locked` |
| Android | Regenerate [Rust bindings](android/core-bindings/README.md) with `./scripts/build-android-core.sh`, then `cd android && ./gradlew :android-media:testDebugUnitTest :app:testDebugUnitTest` |

- For web UI checks, `./scripts/dev-seeded.sh up --local-only --build` starts an [isolated demo](docs/development.md#seeded-local-dev-build) with automatic admin login. Stop it with `./scripts/dev-seeded.sh down`.
- For every UI change, show **Before** and **After** screenshots side by side in **both the PR description and the final reply**. Capture the same view at the same size with the same sample data. Check long translations, large text and narrow screens.
  - Embed the images directly in the PR description and verify they render on GitHub. If later commits change the UI, refresh the comparison in place and preserve the rest of the description.
- For Android playback, run the [seek checks](docs/development.md#verifying-android-seeks) on downloaded tracks, warm streams and first transcodes before and after the last byte. Count requests for the current and next song. Reuse buffered bytes without restarting a transfer. Verify missing ranges, actual playback, duration, queue and resume state.
- Run required device checks on the candidate build before distribution. Keep the procedure reproducible. Fix and retest regressions. Report evidence and unverified paths, distinguishing local results from observations on the user's device.

## Documentation and pull requests

- Update affected guides, release notes and metadata with behavior changes. Keep private plans, prompts, reviews and handoffs out of the repository.
- The web app reads [CHANGELOG.md](CHANGELOG.md) after login. Keep each release to 3 to 5 highlights. After any edit to that file, run `cargo test --locked -p shared --lib changelog::tests` before building or pushing.
- Use descriptive branch names without a `feat/` prefix and one-line commit messages. Open PRs ready for review. If the branch already has a PR, update it. Never force-push an open PR. Merging requires separate authorization.
