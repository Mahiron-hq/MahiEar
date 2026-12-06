# Changelog

## [0.3.1] - 2026-12-06

### Fixed
- Telegram login no longer gets lost when the page reloads or is opened again while the login is being confirmed in the bot (phones often reload a tab after switching to Telegram). The page picks up the started login and finishes it by itself; in another tab too.

## [0.3.0] - 2026-12-06

### Added
- Closed quizzes with Telegram login. A quiz marked `"access": "telegram"` in `quizzes.json` shows its title, excerpt count and PDF list to everyone, but its excerpts play only for people who were given access.
- Login through the bot @MahiEar_access_bot: the site gives a one-time link, the bot asks to confirm the login, the page continues by itself. No passwords; the site gets only the Telegram id, name and username.
- A short login code on the site for the case when the chat with the bot is already open (Telegram on a computer does not start the bot from the link again): send it to the bot as a message.
- Access requests from the site or the bot; the admin approves or declines them with buttons in the bot.
- Admin commands in the bot: `/grant @name [@name2 ...] [code]`, `/revoke`, `/requests`, `/users`, `/user`. Access can be given in advance to a username that has not opened the bot yet.
- User commands: `/status`, `/logout` (all devices), `/forget` (deletes all login and access data), `/help`.
- The admin (`MAHIEAR_ADMIN_CHAT_ID`) opens every closed quiz without a grant. In the bot the admin gets an own greeting with the number of waiting requests, the closed quizzes and buttons for requests and the access list.
- Up to three devices per Telegram account; a new login ends the oldest one. Devices are listed in the settings, with logout per device and on all devices.
- Closed quizzes play on one device of an account at a time.
- Requests, grants and logins in the daily report of a closed quiz.
- Setting `MAHIEAR_ACCESS_BOT_TOKEN` (needs `MAHIEAR_ADMIN_CHAT_ID`).

### Changed
- Excerpts of closed quizzes are checked on every request and are kept offline only while there is access.
- "Удалить все данные MahiEar" also ends the login on this device.
- The data page describes what the server keeps for a Telegram login.

### Security
- Login cookies are `__Host-` cookies (HttpOnly, Secure, SameSite=Lax); the server stores only hashes of session tokens and login codes.
- Login codes live 5 minutes, work once and only for the browser that asked for them.
- Account requests from other sites are refused; login, polling and playback checks are rate limited.

## [0.2.0] - 2026-12-06

### Added
- Several quizzes on one site. `/` lists the quizzes; each quiz lives under its own address, for example `/weber-schubert/playlist`. A finished quiz is marked "Подготовка завершена".
- Quiz list `library/quizzes.json` (code, title, visibility public/unlisted/hidden, finished, report daily/weekly). Without it the site serves the old quiz alone from the library root.
- Excerpt list per quiz as a PDF download (`/<quiz>/list.pdf`, button in the playlist). Inter fonts (SIL OFL 1.1) are embedded.
- API `/api/quizzes` and `/api/quizzes/<code>/manifest`.

### Changed
- Old addresses (`/prep...`, `/select`, `/playlist...`, `/stats`) move permanently to the old quiz.
- Statistics, runs and server counters are kept per quiz; existing data is moved to the old quiz. Settings stay shared.
- Reports per quiz: daily, or weekly on Monday for quizzes marked `weekly`.
- Progress files use format 2; files of format 1 are loaded into the old quiz.
- The order link is shown on `/` and in the footer only.
- The order page says that a written contract is made for every order.
- Tab titles name the quiz.
- "Сбросить статистику" in the settings clears the statistics of every quiz.
- The excerpt list PDF is a menu item of the quiz home.
- Playlist music that keeps playing outside the playlist shows a mini player above the footer and a playing mark next to "Плейлист" and the quiz on `/`.
- Home screens on desktop start higher.
- README links to the site.

### Fixed
- "Выборочная подготовка" opened by a direct link showed nothing selected.

### Security
- Excerpt files open only inside the site: a link opened directly in the address bar, a frame or "save link as" gets 403, also through the offline cache.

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
