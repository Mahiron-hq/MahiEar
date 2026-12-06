# Changelog

## [0.1.1] - 2026-12-06

### Added
- "Вперемешку" mode: every excerpt once in a fully random order, works are not grouped. Address `/prep/random`.
- Order page `/order` with price, terms and contacts; link in the home menu and the footer.
- Personal listen counter in statistics.
- Replay of mistakes per work from the statistics screen.
- Progress transfer: save statistics, unfinished runs and settings to a file and load them on another device.
- Per-page text without JavaScript, structured data for search engines, generated `sitemap.xml` and `llms.txt`.
- `/.well-known/security.txt`.

### Changed
- Auto-advance "after N seconds" now counts from the reveal (3-30 s), shows a countdown on the forward button and is cancelled for an excerpt reached with "Back". Old settings are migrated.
- A run that covers every excerpt counts as a full run in any mode; the result screen says clearly whether the run was counted.
- Leaving on the last excerpt with the title shown offers to finish the run.
- Playback in a run starts 350 ms after the excerpt is opened.

### Security
- Daily per-address and global limits for statistics events; the daily report flags unusual spikes.
- Global limit for client error reports; the site logs to its own journal namespace.
- `url` updated to 2.5.9 (RUSTSEC-2026-0592).
- nginx error log written to a file again; rate-limit rejections are not logged.
- `update.sh`: health check through sudo, web files installed with readable permissions.
