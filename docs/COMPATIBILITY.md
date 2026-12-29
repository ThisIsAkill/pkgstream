# Game compatibility

Streaming a `.pkg` with pkgstream does not change how the game runs once it
starts — the game executes natively on the PS5. So a game that crashes under
pkgstream crashes for a reason in the game or the current runtime, not because
it is streamed. This list records what has actually been tried, so you can tell
"my setup is broken" (use `pkgstream doctor`) from "this title does not work
yet".

`pkgstream play` reads this file and warns before launching a title marked
`broken`.

## Status key

- **works** — boots and is playable over streaming.
- **broken** — reliably fails (crash, hang, black/pink screen). See notes.
- **partial** — boots but with a known problem (slow, graphical, etc.).
- **untested** — not tried yet.

## Titles

| Title ID | Name | Status | Notes |
|----------|------|--------|-------|
| PPSA34579 | Phantom Blade Zero | works | Streams and plays. No per-game setup needed. |
| PPSA12544 | Hollow Knight: Silksong | broken | Pink screen then SIGSEGV in game code (fault addr 0x10), reader reports 0 failed reads. Crashes the same on the un-backported updated package, so it is not a streaming or fakelib-in-package problem. Leading theory: console-side graphics libs (libSceAgc/libSceAgcDriver/libScePsml) on FW 14.42 — Phantom Blade Zero, which works, bundles no graphics libs. See PLAN.txt for the test plan. |

## Adding an entry

Add one row per title with its 9-character title ID (`pkgstream status` and the
`.pkg` name both show it). Keep notes factual: what was observed, which build,
and whether a crash was in game code (streaming-independent) or in the
streaming path (reader errors, failed reads).
