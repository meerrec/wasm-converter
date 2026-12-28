import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { TransportAdapter } from '../src/execution/transport.js';
import { OffscreenRenderAdapter } from '../src/worker/execution/render_offscreen.js';

vi.mock('@meerrec/wasm', () => ({
  font_bytes: vi.fn(() => new Uint8Array(4)),
  init_painter: vi.fn(() => {}),
  resize_canvas: vi.fn(() => {}),
}));

vi.mock('../src/worker/fonts.js', () => ({
  registerPaintFonts: vi.fn(async () => false),
  resolvePaintFonts: vi.fn(() => {}),
  waitPaintFontsVisible: vi.fn(async () => true),
}));

/**
 * Воркерский рендер-адаптер запрашивает CPU-backed 2D-контекст холста.
 *
 * Регрессия Linux WebKit/WPE: с `{ alpha: true, desynchronized: true }` воркер
 * получал GPU/GL-контекст Skia Ganesh (на llvmpipe), и WebProcess падал с
 * SIGSEGV в `GrGLTexture` / снятии ссылок при повторных открытиях документов.
 * `willReadFrequently: true` держит холст на CPU-поверхности — она же штатна
 * для частых `exportPng`/`getImageData` чтений кадра.
 */
describe('OffscreenRenderAdapter context', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('запрашивает willReadFrequently и не включает desynchronized у холста воркера', async () => {
    const ctx2d = { canvas: null } as unknown as OffscreenCanvasRenderingContext2D;
    const getContext = vi.fn((kind: string) => (kind === '2d' ? ctx2d : null));
    // Двойник OffscreenCanvas: тест проверяет контракт аргументов API браузера.
    const canvas = { getContext } as unknown as OffscreenCanvas;

    const transport = {
      paintLocal: vi.fn(() => ({ cmds: 0, dropped: false, paintMs: 0 })),
    } as unknown as TransportAdapter;

    const adapter = new OffscreenRenderAdapter({
      transport,
      build: () => ({ outcome: 'idle', stats: null }),
      onTick: () => {},
      onAfterResize: () => {},
    });

    await adapter.start(canvas);
    adapter.stop();

    expect(getContext).toHaveBeenCalledTimes(1);
    expect(getContext).toHaveBeenCalledWith('2d', {
      alpha: true,
      willReadFrequently: true,
    });
  });
});
