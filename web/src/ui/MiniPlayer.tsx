import { Pause, Play, X } from 'lucide-preact';
import { useEffect, useRef } from 'preact/hooks';
import { engine } from '../audio/engine';
import * as pl from '../playlist';
import { cat, screen } from '../state';
import { openRoute } from '../router';
import { ICON, IconButton } from './common';

const HIDDEN_ON = new Set(['playlist', 'prep', 'finish']);

export function miniPlayerVisible(): boolean {
  const id = pl.current.value;
  return (
    engine.owner.value === 'playlist' &&
    engine.status.value !== 'idle' &&
    !!id &&
    !!cat.value?.byId.has(id) &&
    !HIDDEN_ON.has(screen.value.name)
  );
}

export function playlistSound(): 'playing' | 'paused' | null {
  if (engine.owner.value !== 'playlist' || !pl.current.value) return null;
  const s = engine.status.value;
  if (s === 'idle') return null;
  return s === 'playing' || s === 'loading' ? 'playing' : 'paused';
}

export function PlayingBars() {
  const s = playlistSound();
  if (!s) return null;
  return (
    <span class={`eq${s === 'paused' ? ' is-paused' : ''}`} role="img" aria-label={s === 'paused' ? 'Пауза' : 'Сейчас играет'}>
      <i />
      <i />
      <i />
    </span>
  );
}

export function MiniPlayer() {
  const fill = useRef<HTMLDivElement>(null);
  const visible = miniPlayerVisible();

  useEffect(() => {
    if (!visible) return;
    let raf = 0;
    const frame = () => {
      const d = engine.duration.value;
      const p = d > 0 ? Math.min(1, Math.max(0, engine.position / d)) : 0;
      if (fill.current) fill.current.style.transform = `scaleX(${p})`;
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
    return () => cancelAnimationFrame(raf);
  }, [visible]);

  if (!visible) return null;
  const t = cat.value!.byId.get(pl.current.value!)!;
  const rest = [t.part, t.section].filter(Boolean).join(' · ');
  const status = engine.status.value;
  const playing = status === 'playing' || status === 'loading';

  return (
    <div class="mini-player" role="region" aria-label="Сейчас играет">
      <button type="button" class="mini-open" onClick={() => openRoute({ name: 'playlist', track: t.id })}>
        <span class="mini-work">{t.work}</span>
        <span class="mini-rest">{rest || t.composer}</span>
      </button>
      <IconButton label={playing ? 'Пауза' : 'Играть'} class="mini-btn" onClick={() => pl.toggle()}>
        {playing ? <Pause {...ICON} size={20} /> : <Play {...ICON} size={20} />}
      </IconButton>
      <IconButton label="Остановить" class="mini-btn" onClick={() => engine.stop('playlist')}>
        <X {...ICON} size={20} />
      </IconButton>
      <div class="mini-progress" aria-hidden="true">
        <div class="mini-fill" ref={fill} />
      </div>
    </div>
  );
}
