# Working on Soulbeet

Soulbeet is a self-hosted music player, downloader and library manager. The Rust server uses Axum and SQLite. Web and desktop use Dioxus 0.7. Android and Android Auto use Kotlin. The iPhone app uses SwiftUI. All three native clients share the Rust core.

Start with the listener's workflow. Trace a similar action through the affected clients, server and storage. Identify what must stay unchanged and where a change could lose data or repeat expensive work.

Run commands from the repository root. See [Development](docs/development.md) for setup and [Clients](docs/clients.md) for platform behavior. Start the web app with `dx serve --platform web`.

## Product Philosophy (Mandatory)

**Delightful UX, powerful app.**

Soulbeet should feel effortless to someone who simply loves music,
while giving demanding users deep control over their experience.
The application absorbs complexity so the listener doesn't have to.

This principle applies to every feature, interaction, setting, screen,
and platform (Web, Desktop, Android, iPhone).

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

### Consistency across clients

- When a UI element changes, check every client that offers the same interaction. Apply the change to all eligible clients in the same work. Keep the appearance, wording and behavior consistent while respecting platform conventions.
- Reuse shared components and logic. Keep separate implementations only when sharing would add more complexity than it removes. For example, web and desktop can share a Dioxus component while Android uses Compose and iPhone uses SwiftUI with the same behavior.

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
| iPhone app, tests and Swift bindings | `ios/App/`, `ios/SoulbeetCore/`, [iPhone builds](ios/README.md#build-from-source) |
| Offline library, sync and cache for native clients | `lib/client-core/` |
| Request and response types shared across builds | `lib/shared/` |
| Translations and generated resources | `locales/`, `lib/i18n/`, `tools/i18n-sync/` |
| Local music catalog: file format and builder | `lib/soulbeet/src/local_catalog/`, `tools/catalog-builder/` |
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
- Fix the underlying cause. Install required dependencies. Never hide a missing prerequisite behind a fallback or substitute.

## Interface changes

- **Write for listeners.** Use familiar music language like “Daily Mixes” and “Your Sound”. Keep technical jargon, internal names, algorithms and raw scores out of all UI copy, including prototypes.
- **Localize new copy.** Follow the [localization guide](docs/localization.md). Update the English catalog, metadata and all complete locales. Regenerate and commit Android resources, then run `bash scripts/check-i18n-hygiene.sh`.
- **Space by shared lines.** Give each surface one outer margin and use it on every side. Let covers, text and buttons start and end on the same lines. Keep equal gaps between sibling controls, on the 4 px grid. Align what people see: the top of the capitals and the edge of the icon, not the invisible hit area around it. Use even icon sizes in even buttons so icons sit in the middle. Hit areas stay at least as large as before.
- **Measure spacing in the running app.** Compare before and after at real size and enlarged, in every state and with long translations. Nothing may shift when a state changes. Below 768 px the root font is 14 px, so `w-11` is 38.5 px and `gap-2` is 7 px. Set exact pixels where a size, gap or touch target matters.
- After changing Tailwind classes in web, shared UI or desktop code, or editing `web/assets/input.css`, [regenerate and commit `web/assets/tailwind.css`](docs/development.md#running-the-server-and-web-ui-from-source) **before testing, taking screenshots or opening a PR**.

## Database and persisted data upgrades

- Keep committed migrations in `api/migrations/` and `lib/client-core/migrations/` byte-for-byte unchanged, even for preview builds. Append a migration with a unique, higher version. Never clear user data to fix an upgrade.
- For any persisted data change, add a regression test that reads the old format. Verify a populated in-place upgrade, a second restart and a fresh install on each affected platform.
- Follow [Testing upgrades](docs/development.md#testing-upgrades) and run `bash scripts/check-upgrades.sh` before shipping. Include the last distributed preview when relevant.

## Verification before delivery

- Start with focused tests. Follow the [development guide](docs/development.md#choosing-checks) for each affected platform. Check both server and browser builds when they share the changed code.
- **Reproduce each bug, review finding or suspected regression before fixing it.** Run the failing sequence on the affected build or revision. Record the steps, expected behavior and actual result. If you cannot reproduce it, flag it as unconfirmed, report what you tried and hold off on the fix.
- Add a regression test that runs in CI. Confirm it fails for the expected reason before implementing the fix. Then verify that the test and the original sequence both pass.
- Verify the actual workflow under realistic conditions. Test relevant interruptions, retries, restarts, cache states and network changes. Measure resource use and confirm that repeated actions do not duplicate work or affect unrelated items.
- For every UI change, show **Before** and **After** screenshots side by side in **both the PR description and the final reply**. Capture the same view at the same size with the same sample data. Check long translations, large text and narrow screens.
  - Embed the images directly in the PR description and verify they render on GitHub. If later commits change the UI, refresh the comparison in place and preserve the rest of the description.
- Run required device checks on the candidate build before distribution. Fix and retest regressions. Report evidence and unverified paths, distinguishing local results from observations on the user's device.

## Documentation and pull requests

- Update affected guides, release notes and metadata with behavior changes. Keep project-wide rules here and feature-specific test procedures in [Development](docs/development.md). Keep private plans, prompts, reviews and handoffs out of the repository.
- The web app reads [CHANGELOG.md](CHANGELOG.md) after login. Keep each release to 3 to 5 highlights. After any edit to that file, run `cargo test --locked -p shared --lib changelog::tests` before building or pushing.
- Use descriptive branch names without a `feat/` prefix and one-line commit messages. Open PRs ready for review. If the branch already has a PR, update it. Never force-push an open PR. Merging requires separate authorization.
- When opening or updating a PR, list in the description the name and version of each AI model used for the changes (e.g. `Opus 5.6` or `Astra 6.3`).
