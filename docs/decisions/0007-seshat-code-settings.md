# 0007 — seshat-code's settings live in the session database

- Status: accepted (2026-11-14)
- Applies to: `apps/seshat-code`, `crates/seshat-store`, `crates/seshat-cli`
- Follows: 0004 (seshat-code is the first app), 0005 (its design system)

## Context

`seshat-rs code` would not open without `--provider` or `SESHAT_PROVIDER`: everything about the model came from flags,
the environment or `~/.seshat-rs/config.toml`, and a window that cannot choose any of it is not an app. After hitting
that wall, the owner asked for settings in the database — the same store as the conversations — rather than more flags.

Two constraints shaped the answer. The API key must not be stored: the CLI already refuses `--api-key` ("a flag would
show in the process list"), reads `SESHAT_API_KEY` only, and `Config` keeps `api_key_env`, the *name* of a variable.
And the store is a session store: `SqliteStore` owns one connection behind a mutex, runs every operation on the blocking
pool, and knows nothing of the app's types.

## Decision

- A `settings` table in the same `sessions.db`, one row keyed `settings`, holding text the store does not read
  (`SqliteStore::settings_json` and `save_settings_json`).
- `seshat_code::Settings` is the only definition of that text: provider, model, base URL, `auto`, max turns, and the
  appearance steps. Plain data, no GPUI, so a host reads it without the `window` feature. Reading is tolerant: a missing
  field takes its default, an unknown appearance step takes the default step, and only text that is not JSON at all is
  refused (the caller then seeds).
- The window edits a `viewmodel::SettingsDraft` and saves it through a callback, so `ui` names neither the store nor a
  provider. The rule for a usable configuration (a provider, and a model unless it is `scripted`) is the CLI's rule, in
  one place: `Settings::problem`.
- The API key is not a setting. It stays in the environment, and the panel says so.
- The appearance steps are stored, applied at start-up from the store, and applied at once when saved.
- The first launch records what it started with, so the panel never disagrees with the run that opened it.

## Consequences

- The schema moves to version 4; an older database gets the table at open (`CREATE TABLE IF NOT EXISTS`).
- `seshat-code` now depends on `serde` (it already had `serde_json`).
- `appearance` and `tokens` sit at the crate root, re-exported by `ui::theme`: the settings need them without the
  window feature.
- The launch path is unchanged for now: `seshat-rs code` still needs a provider on the command line; the stored settings
  are shown and edited, and seed the next run. Starting from the store alone needs `parse` to read it before it
  resolves the provider — step 12.3c.2.
- A keychain, or a `0600` file next to the database, is the option if a key ever has to be typed into the window; that
  is its own decision.
