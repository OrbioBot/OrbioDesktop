# Development

This file is for building, testing and releasing Orbiobot Desktop. End-user
documentation lives in `README.md`.

## Layout

```
contracts/                  Sync protocol schemas and notes
fixtures/                   Shared Fansly and OnlyFans response fixtures
crates/orbiobot-platform/   Platform parsers, OnlyFans signing and sync types
crates/orbiobot-client/     Signed device API client and Ed25519 identity
crates/orbiobot-desktop/    GPUI application, tray and keychain adapter
crates/orbiobot-mock-platform/  Local Fansly/OnlyFans simulator
```

## Commands

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p orbiobot-desktop
cargo run -p orbiobot-desktop -- --demo
cargo run -p orbiobot-mock-platform -- --port 8099
```

Demo mode (`--demo` or `ORBIOBOT_DEMO=1`) uses simulated data and never touches
the network or the OS keychain.

## Local end-to-end testing

```bash
# terminal 1: dashboard
cd ../dashboard && ./bin/orbiobot

# terminal 2: platform simulator
cargo run -p orbiobot-mock-platform -- --port 8099

# terminal 3: app against local services
ORBIOBOT_API_BASE=http://127.0.0.1:8090/api/v1 \
ORBIOBOT_FANSLY_BASE=http://127.0.0.1:8099 \
ORBIOBOT_ONLYFANS_BASE=http://127.0.0.1:8099 \
cargo run -p orbiobot-desktop
```

Use these values in the app:

- Fansly claim link: `https://fansly.com/managementsession/claim/mock`
- OnlyFans cURL: `curl 'https://onlyfans.com/api2/v2/users/me' -H 'cookie: mock' -H 'user-id: 12345'`

`POST /__mock/expire` makes the platform endpoints return 401 until
`POST /__mock/reset` is called. The base URL overrides are debug-only.

## Packaging assets

- Windows: `crates/orbiobot-desktop/assets/icon.ico` and `icon.rc`, embedded by
  `build.rs` through `embed-resource`. The icon keeps resource id `1` because
  GPUI's Windows backend loads the window icon by that id.
- macOS: `crates/orbiobot-desktop/assets/Info.plist` and `icon.icns`.
- Tray: `icon-tray.png` (normal), `icon-warn.png`, `icon-alert.png`,
  `icon-muted.png`.
- Release workflow: `.github/workflows/release.yml` builds Linux x86_64,
  Windows x86_64 and macOS arm64 zips on version tags.

## Rules

- Do not store platform credentials in plain text.
- Do not log session cookies or tokens.
- Signed device requests are the only way to write device data.
- Public responses must not include account email or other PII.
- Keep platform normalization aligned with the Go bot. The fixtures are the
  cross-language contract.
