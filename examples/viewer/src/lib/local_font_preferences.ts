import type { SystemFontData } from '@meerrec/core';

/** Метрически совместимые семейства, уже доказанные на LO-оракуле КС-11. */
const PREFERRED_FAMILIES = {
  'Times New Roman': 'Tinos for Powerline',
  Arial: 'Arimo for Powerline',
} as const;

function sameName(left: string, right: string): boolean {
  return left.trim().toLowerCase() === right.trim().toLowerCase();
}

function hasAllFaces(faces: readonly SystemFontData[]): boolean {
  const keys = new Set(faces.map((font) => {
    const style = font.style.toLowerCase();
    const weight = /bold/.test(style) ? 700 : 400;
    const italic = /italic|oblique/.test(style) ? 'italic' : 'normal';
    return `${weight}/${italic}`;
  }));
  return ['400/normal', '700/normal', '400/italic', '700/italic'].every((key) => keys.has(key));
}

/**
 * Реальный Local Font Access с host-only предпочтением метрических замен LO.
 *
 * Core по-прежнему делает exact-match и валидирует TTF. Здесь лишь выбирается
 * полный кандидат и заменяется им оригинальное семейство в каталоге, поэтому
 * порядок `queryLocalFonts` не может вернуть исходные Arial/Times New Roman.
 */
export async function queryPreferredLocalFonts(): Promise<readonly SystemFontData[]> {
  const scope: object = globalThis;
  if (!('queryLocalFonts' in scope) || typeof scope.queryLocalFonts !== 'function') {
    throw new Error('Local Font Access API недоступен');
  }
  const query = scope.queryLocalFonts as () => Promise<readonly SystemFontData[]>;
  let catalog = [...await query()];

  for (const [requested, candidate] of Object.entries(PREFERRED_FAMILIES)) {
    const faces = catalog.filter((font) => sameName(font.family, candidate));
    if (!hasAllFaces(faces)) continue;
    catalog = catalog.filter(
      (font) => !sameName(font.family, requested) && !sameName(font.family, candidate),
    );
    // Не читаем и не копируем байты: blob-кэш и валидация остаются в core.
    catalog.push(...faces.map((face): SystemFontData => ({
      family: requested,
      fullName: face.fullName,
      postscriptName: face.postscriptName,
      style: face.style,
      blob: () => face.blob(),
    })));
  }
  return catalog;
}
