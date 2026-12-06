import { fullTitle } from '../lib/manifest';
import { times } from '../lib/format';
import { mostMissed, stats } from '../lib/stats';
import { cat, navigate } from '../state';
import { Button, TopBar } from './common';
import { Footer } from './Footer';
import { startSelective } from './Home';

export function Stats() {
  const c = cat.value;
  const s = stats.value;
  const ids = c ? c.manifest.tracks.map((t) => t.id) : [];
  const missed = mostMissed(ids);
  const missedSet = new Set(missed);
  const byWork = (c?.manifest.blocks ?? [])
    .map((b) => ({ composer: b.composer, work: b.work, ids: b.tracks.filter((id) => missedSet.has(id)) }))
    .filter((b) => b.ids.length > 0);
  const answered = ids.filter((id) => s.tracks[id] && (s.tracks[id]!.knew > 0 || s.tracks[id]!.didnt > 0)).length;

  return (
    <div class="screen stats">
      <TopBar title="Статистика" onBack={() => navigate({ name: 'home' })} />
      <dl class="tally">
        <div class="tally-item">
          <dt>Полных прогонов</dt>
          <dd class="tabular">{s.completedRuns}</dd>
        </div>
        <div class="tally-item">
          <dt>Прослушиваний</dt>
          <dd class="tabular">{s.listens}</dd>
        </div>
      </dl>
      <p class="muted small">
        Статистика хранится только на этом устройстве. Прослушивание засчитывается после 5 секунд звучания отрывка.
      </p>

      <section class="finish-list">
        <h2 class="section-title">Чаще всего не узнаёте</h2>
        <p class="muted small">
          Ответы есть по {answered} из {ids.length} отрывков.
        </p>
        {missed.length === 0 ? (
          <p class="muted">Ошибок пока нет. Отмечайте «Знал» и «Не знал» после показа названия.</p>
        ) : (
          <ol class="missed">
            {missed.slice(0, 50).map((id) => {
              const t = s.tracks[id]!;
              const track = c?.byId.get(id);
              return (
                <li key={id} class="missed-row">
                  <span class="missed-title">{track ? fullTitle(track) : id}</span>
                  <span class="missed-meta tabular">
                    не знал {times(t.didnt)} · знал {times(t.knew)}
                    {t.last === 'didnt' ? ' · последний ответ: не знал' : t.last === 'knew' ? ' · последний ответ: знал' : ''}
                  </span>
                </li>
              );
            })}
          </ol>
        )}
      </section>
      {byWork.length > 0 && (
        <section class="finish-list">
          <h2 class="section-title">Ошибки по произведениям</h2>
          <ul class="work-misses">
            {byWork.map((b) => (
              <li key={`${b.composer}\u0000${b.work}`} class="work-miss">
                <span class="work-miss-text">
                  <span class="missed-title">
                    {b.composer} · {b.work}
                  </span>
                  <span class="missed-meta tabular">отрывков с ошибками: {b.ids.length}</span>
                </span>
                <Button size="sm" onClick={() => void startSelective(b.ids, `Ошибки: ${b.work}`)}>
                  Повторить
                </Button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {missed.length > 0 && (
        <div class="dock dock-simple">
          <Button variant="primary" size="lg" class="wide" onClick={() => void startSelective(missed, 'Частые ошибки')}>
            Прогон по этим отрывкам
          </Button>
        </div>
      )}
      <Footer />
    </div>
  );
}
