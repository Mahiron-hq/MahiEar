<div align="center">

<a href="web/public/icon.svg"><img src="web/public/icon.svg" width="96" alt="MahiEar icon"></a>

# MahiEar

---

<p align="center">
<b>Web app for preparing for music quizzes: random clips, progress tracking, works offline</b><br>
<b>Веб-приложение для подготовки к музыкальным викторинам: случайные отрывки, учёт прогресса, работа без интернета</b>
</p>

<p align="center">
<a href="https://github.com/Mahiron-hq/MahiEar/releases/latest"><img src="https://img.shields.io/github/v/release/Mahiron-hq/MahiEar?style=flat-square" alt="Release"></a>
<a href="https://github.com/Mahiron-hq/MahiEar/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Mahiron-hq/MahiEar/ci.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-CC%20BY--NC--SA%204.0-green?style=flat-square" alt="License"></a>
<a href="https://ear.mahiron.online"><img src="https://img.shields.io/badge/platform-Web%20%7C%20PWA-555?style=flat-square" alt="Platform"></a>
<a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Rust-stable-orange?style=flat-square" alt="Rust"></a>
</p>

<p align="center">
<a href="https://github.com/Mahiron-hq/MahiEar/releases/latest"><img src="https://img.shields.io/badge/Download-latest-blue?style=for-the-badge" alt="Download"></a>
<a href="https://ear.mahiron.online"><img src="https://img.shields.io/badge/Open-ear.mahiron.online-2ea44f?style=for-the-badge" alt="Open ear.mahiron.online"></a>
</p>

<p align="center">
<b><a href="#english">English</a></b> · <b><a href="#русский">Русский</a></b>
</p>

</div>

---

## English

Web app for preparing for music quizzes: clips play in random order and you learn to recognize them. Progress is saved, and the app works offline. The site itself is in Russian. Changes: [CHANGELOG.md](CHANGELOG.md).

### Contents

- [How to use](#how-to-use)
- [Privacy](#privacy)

### How to use

1. Open [ear.mahiron.online](https://ear.mahiron.online) and choose a quiz.
2. Start the preparation: clips play one by one in random order, the title is shown after a delay, and you mark each clip as known or not.
3. Other modes are in the quiz menu: selective preparation (only chosen composers and works), a shuffled run, a playlist of all clips with titles, a PDF list of clips for printing, statistics and settings.
4. To use the site without internet, turn on offline mode in the settings: the clips are saved on the device.

Some quizzes are closed: they open after signing in with Telegram and getting access.

### Privacy

MahiEar works without registration. Settings, progress and statistics are kept only in your browser on this device. The server receives only anonymous counters (how many times each clip was played and how many full runs were finished) and descriptions of technical errors without visitor details. Without a Telegram sign-in there are no accounts or cookies, and there are no ads, analytics or visit logs at all. Signing in with Telegram is needed only for closed quizzes; then the server keeps your Telegram id, name and username, your access and up to three sign-ins, and the `/forget` command in the bot deletes them. The full list is on the [data page](https://ear.mahiron.online/data) of the site.

---

## Русский

Веб-приложение для подготовки к музыкальным викторинам: отрывки звучат в случайном порядке, а вы учитесь их узнавать. Прогресс сохраняется, приложение работает без интернета. История изменений: [CHANGELOG.md](CHANGELOG.md).

### Содержание

- [Как пользоваться](#как-пользоваться)
- [Конфиденциальность](#конфиденциальность)

### Как пользоваться

1. Откройте [ear.mahiron.online](https://ear.mahiron.online) и выберите викторину.
2. Начните подготовку: отрывки звучат по одному в случайном порядке, название появляется после задержки, а вы отмечаете, знали отрывок или нет.
3. Остальные режимы в меню викторины: выборочная подготовка (только выбранные композиторы и произведения), прогон вперемешку, плейлист всех отрывков с названиями, список отрывков в PDF для печати, статистика и настройки.
4. Чтобы пользоваться сайтом без интернета, включите офлайн-режим в настройках: отрывки сохранятся на устройстве.

Некоторые викторины закрыты: они открываются после входа через Telegram и получения доступа.

### Конфиденциальность

MahiEar работает без регистрации. Настройки, прогресс и статистика хранятся только в вашем браузере на этом устройстве. На сервер попадают лишь обезличенные счётчики (сколько раз прозвучал каждый отрывок и сколько завершено полных прогонов) и описания технических ошибок без сведений о посетителе. Без входа через Telegram нет учётных записей и cookies, а рекламы, аналитики и журнала посещений нет вообще. Вход через Telegram нужен только для закрытых викторин: тогда сервер хранит ваш Telegram id, имя и имя пользователя, выданные доступы и до трёх входов, а команда `/forget` в боте их удаляет. Полный список на [странице о данных](https://ear.mahiron.online/data).

---

## License / Лицензия

- Code / Код: [CC BY-NC-SA 4.0](LICENSE)

---

<div align="center">
<sub>Copyright © 2026 Lev Burmistrov (Mahiron-hq)</sub>
<br>
<sub>Mahiron.HQ@protonmail.com | <a href="https://t.me/mahiron_hq">t.me/mahiron_hq</a></sub>
</div>
