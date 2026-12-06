import { engine } from '../audio/engine';
import { offline } from '../lib/offline';
import { quizList } from '../lib/quizzes';
import { collect, parseImport, replaceAll } from '../lib/transfer';
import { ADVANCE_MAX, ADVANCE_MIN, DELAY_MAX, DELAY_MIN, type AutoAdvance } from '../lib/settings';
import { resetStats } from '../lib/stats';
import { onSettingsChanged } from '../prep';
import { navigate, resetSettings, settings, toast, updateSettings } from '../state';
import { AccountSection } from './Access';
import { Button, Stepper, Switch, TopBar } from './common';
import { confirmAsk } from './confirm';
import { Footer, Link } from './Footer';

const MODES: { value: AutoAdvance; label: string }[] = [
  { value: 'off', label: 'Выключен' },
  { value: 'end', label: 'В конце отрывка' },
  { value: 'after', label: 'Через N с после названия' },
];

function offlineHint(): string {
  const o = offline.value;
  switch (o.state) {
    case 'done':
      return 'Доступно офлайн';
    case 'downloading':
      return `Загружено ${o.done} из ${o.total}`;
    case 'waiting':
      return `Загружено ${o.done} из ${o.total}, загрузка продолжится при появлении сети`;
    case 'quota':
      return 'Недостаточно места на устройстве';
    case 'unsupported':
      return 'Браузер не поддерживает хранение отрывков';
    default:
      return 'Все отрывки хранятся на устройстве и доступны без интернета';
  }
}

function exportProgress(): void {
  try {
    const file = new Blob([JSON.stringify(collect(localStorage), null, 1)], { type: 'application/json' });
    const url = URL.createObjectURL(file);
    const a = document.createElement('a');
    a.href = url;
    a.download = `mahiear-progress-${new Date().toISOString().slice(0, 10)}.json`;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 10_000);
  } catch {
    toast('Не удалось сохранить файл: браузер не даёт доступ к данным сайта');
  }
}

async function importProgress(file: File): Promise<void> {
  let text: string;
  try {
    text = await file.text();
  } catch {
    toast('Не удалось прочитать файл');
    return;
  }
  const parsed = parseImport(text);
  if (!parsed.ok) {
    toast(parsed.reason);
    return;
  }
  const ok = await confirmAsk(
    'Заменить прогресс?',
    'Настройки, статистика и незавершённые прогоны на этом устройстве будут заменены данными из файла.',
    'Заменить',
  );
  if (!ok) return;
  try {
    engine.stop();
    replaceAll(localStorage, parsed.data);
  } catch {
    toast('Не удалось записать данные: память браузера недоступна или заполнена');
    return;
  }
  location.reload();
}

export function SettingsScreen() {
  const s = settings.value;
  const apply = (patch: Parameters<typeof updateSettings>[0]) => {
    updateSettings(patch);
    onSettingsChanged();
  };

  return (
    <div class="screen settings">
      <TopBar title="Настройки" onBack={() => navigate({ name: 'home' })} />

      <section class="group">
        <h2 class="section-title">Подготовка</h2>
        <div class="row column">
          <span class="row-label">Задержка показа названия</span>
          <span class="row-hint">От {DELAY_MIN} до {DELAY_MAX} секунд звучания</span>
          <Stepper
            label="Задержка показа названия"
            value={s.revealDelay}
            min={DELAY_MIN}
            max={DELAY_MAX}
            unit="с"
            onChange={(v) => apply({ revealDelay: v })}
          />
        </div>

        <fieldset class="row column">
          <legend class="row-label">Автопереход</legend>
          <div class="segmented" role="radiogroup" aria-label="Автопереход">
            {MODES.map((m) => (
              <label class={`segment ${s.autoAdvance === m.value ? 'is-on' : ''}`} key={m.value}>
                <input
                  type="radio"
                  name="auto"
                  value={m.value}
                  checked={s.autoAdvance === m.value}
                  onChange={() => apply({ autoAdvance: m.value })}
                />
                {m.label}
              </label>
            ))}
          </div>
          {s.autoAdvance === 'end' && (
            <p class="row-hint">После показа названия отрывок доиграет до конца, и начнётся следующий.</p>
          )}
          {s.autoAdvance === 'after' && (
            <div class="sub-setting">
              <span class="row-hint">
                Отсчёт начинается, когда показано название, и идёт, только пока звучит музыка. Короткий отрывок за это время
                начнётся заново. Если вернуться к отрывку кнопкой «Назад», автопереход для него не сработает.
              </span>
              <Stepper
                label="Через сколько секунд после названия переходить"
                value={s.advanceAfter}
                min={ADVANCE_MIN}
                max={ADVANCE_MAX}
                unit="с"
                onChange={(v) => apply({ advanceAfter: v })}
              />
            </div>
          )}
        </fieldset>
      </section>

      <section class="group">
        <h2 class="section-title">Звук</h2>
        <Switch
          label="Выравнивание громкости"
          hint="Все отрывки звучат одинаково громко"
          checked={s.normalize}
          onChange={(v) => apply({ normalize: v })}
        />
        <Switch
          label="Воспроизведение в фоне"
          hint="Звук не останавливается при сворачивании и блокировке экрана"
          checked={s.background}
          onChange={(v) => apply({ background: v })}
        />
        <Switch label="Офлайн-режим" hint={offlineHint()} checked={s.offline} onChange={(v) => apply({ offline: v })} />
      </section>

      <AccountSection show={!!quizList.value?.some((q) => q.restricted)} />

      <section class="group">
        <h2 class="section-title">Данные</h2>
        <div class="row-actions">
          <Button
            onClick={() => {
              resetSettings();
              onSettingsChanged();
              toast('Настройки сброшены');
            }}
          >
            Сбросить настройки
          </Button>
          <Button
            onClick={async () => {
              const ok = await confirmAsk(
                'Сбросить статистику?',
                'Счётчики прогонов и прослушиваний и ответы «Знал» и «Не знал» во всех викторинах будут удалены с этого устройства.',
                'Сбросить',
              );
              if (ok) {
                resetStats();
                toast('Статистика сброшена');
              }
            }}
          >
            Сбросить статистику
          </Button>
        </div>
        <div class="row column">
          <span class="row-label">Перенос прогресса</span>
          <span class="row-hint">Файл со статистикой, незавершёнными прогонами и настройками. Его можно открыть на другом устройстве.</span>
          <div class="row-actions">
            <Button onClick={exportProgress}>Сохранить в файл</Button>
            <label class="btn btn-secondary btn-md file-btn">
              Загрузить из файла
              <input
                type="file"
                accept="application/json,.json"
                class="sr-only"
                onChange={(e) => {
                  const input = e.currentTarget;
                  const f = input.files?.[0];
                  input.value = '';
                  if (f) void importProgress(f);
                }}
              />
            </label>
          </div>
        </div>
        <p class="row-hint privacy">
          Что сайт хранит на устройстве и на сервере и как это удалить: <Link to={{ name: 'data' }}>О данных</Link>.
        </p>
      </section>
      <Footer />
    </div>
  );
}
