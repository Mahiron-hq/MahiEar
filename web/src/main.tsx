import '@fontsource-variable/inter/wght.css';
import './styles.css';
import { effect } from '@preact/signals';
import { render } from 'preact';
import { engine } from './audio/engine';
import { initAccount, locked, onAccountChange } from './lib/account';
import { applyPendingIfSafe, initCatalog, offlineIds } from './lib/catalogLoader';
import { initQueue, setQueueActive } from './lib/events';
import { installGlobalHandlers, reportError } from './lib/log';
import type { Manifest } from './lib/manifest';
import { syncOffline } from './lib/offline';
import { dropRun, loadRun, rebase, RUN_KINDS, saveRun, stillValid } from './lib/runs';
import { initPlayLock } from './lib/playLock';
import { initQuizList, migrateLegacyKeys, quizMeta } from './lib/quizzes';
import { isQuizRoute, titleFor } from './lib/routes';
import { setWritable, storageProblem } from './lib/storage';
import { initStats, pruneStats } from './lib/stats';
import { initTabs, passive } from './lib/tabs';
import { initPlaylist, resetPlaylist } from './playlist';
import { onBackground, run } from './prep';
import { installHistory, onCatalogReady, openInitialRoute } from './router';
import { initServiceWorker } from './pwa';
import { cat, catalogState, initSettings, notice, screen, settings, toast } from './state';
import { App } from './ui/App';
import { focusScreen, trackInputMode } from './ui/focus';

(window as Window & { __mahiear?: boolean }).__mahiear = true;
installGlobalHandlers();
trackInputMode();

try {
  migrateLegacyKeys(localStorage);
} catch (e) {
  reportError(e, 'storage.migrate');
}

if (initSettings() === 'reset')
  notice('Настройки сброшены', 'Сохранённые настройки оказались повреждены, поэтому восстановлены значения по умолчанию.');
initPlaylist();

function onQuizSwitch(): void {
  engine.stop();
  run.value = null;
  if (initStats() === 'reset')
    notice('Статистика сброшена', 'Сохранённая статистика оказалась повреждена и была очищена. Настройки сохранены.');
  resetPlaylist();
}

function checkRuns(next: Manifest): void {
  const c = cat.value;
  if (!c) return;
  for (const kind of RUN_KINDS) {
    const l = loadRun(kind);
    if (l.status === 'corrupt') {
      dropRun(kind);
      notice(
        'Прогон не удалось восстановить',
        'Сохранённые данные прогона повреждены. Начните новый прогон: статистика и настройки сохранены.',
      );
    } else if (l.status === 'ok') {
      if (!stillValid(l.value, c)) {
        dropRun(kind);
        if (!l.value.finished)
          notice(
            'Набор отрывков изменился',
            'Незавершённый прогон больше не совпадает с набором. Начните новый: статистика по сохранившимся отрывкам осталась.',
          );
      } else if (l.value.set !== next.version) saveRun(rebase(l.value, c));
    }
  }
}

function onCatalog(prev: Manifest | null, next: Manifest): void {
  checkRuns(next);
  if (prev) {
    pruneStats(new Set(next.tracks.map((t) => t.id)));
    resetPlaylist();
    if (prev.version !== next.version) toast('Набор отрывков обновлён');
  }
  onCatalogReady();
}

effect(() => {
  const p = storageProblem.value;
  if (p === 'unavailable')
    toast('Браузер не разрешает сохранять данные: прогресс и статистика не сохранятся после закрытия страницы', 8000);
  else if (p === 'full') toast('Память браузера заполнена: изменения больше не сохраняются', 8000);
});

let lastOffline: boolean | null = null;
effect(() => {
  const on = settings.value.offline;
  const c = cat.value;
  if (!c || lastOffline === null) {
    lastOffline = on;
    return;
  }
  if (on !== lastOffline) {
    lastOffline = on;
    void syncOffline(offlineIds(), on);
  }
});

effect(() => {
  const s = screen.value.name;
  if (s === 'chooser' || s === 'home' || s === 'settings' || s === 'stats' || s === 'selective') applyPendingIfSafe();
  if (s !== 'prep') focusScreen();
});

document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'hidden') {
    if (!settings.value.background && engine.playing) engine.pause();
    onBackground();
  } else onBackground();
});

effect(() => {
  const s = screen.value;
  document.title =
    isQuizRoute(s) && catalogState.value === 'missing' ? titleFor({ name: 'notfound' }) : titleFor(s, quizMeta.value?.title ?? null);
});

installHistory();

const root = document.getElementById('app');
if (root) {
  root.textContent = '';
  render(<App />, root);
}

void initTabs(() => {
  engine.stop();
  setWritable(false);
  setQueueActive(false);
  run.value = null;
}).then(() => {
  if (passive.value) {
    setWritable(false);
    setQueueActive(false);
  }
});

initQueue();
initQuizList();
onAccountChange(() => {
  if (locked.value && engine.owner.value) engine.stop();
  if (cat.value) void syncOffline(offlineIds(), settings.value.offline);
});
initAccount();
initPlayLock();
try {
  initCatalog(onCatalog, onQuizSwitch);
  openInitialRoute();
} catch (e) {
  reportError(e, 'catalog.init');
}
initServiceWorker();
