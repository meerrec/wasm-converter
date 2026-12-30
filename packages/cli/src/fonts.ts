/**
 * Шрифты, которых нет в движке, — из пакета `@meerrec/fonts`.
 *
 * `doc-converter-render` несёт четыре лица Carlito: документ, назвавший другую
 * гарнитуру, без пакетного шрифта меряется и рисуется Carlito, и ширины
 * расходятся молча. В браузере шрифт догружает вызывающий (ADR-0060), а CLI
 * берёт файлы из `@meerrec/fonts` (ADR-0061) и передаёт их экспортёру PDF: он
 * разбирает документ заново и реестра просмотрщика не видит.
 *
 * Загружаются только семейства, названные документом и присутствующие в
 * [`extraFontAsset`]: Carlito уже вшит всеми четырьмя лицами, а неизвестные
 * имена игнорируются. Для каждого найденного семейства берутся все начертания,
 * которые есть в манифесте (у Arimo/Tinos — все четыре, у остальных — regular),
 * с явными `weight`/`style`: без них `pdf-wasm` трактовал бы каждую запись как
 * regular 400 и подменял бы все начертания regular-файлом.
 *
 * Байты кешируются по имени файла на процесс: общий файл двух семейств читается
 * один раз, но каждое семейство получает свою запись для PDF-экспортёра.
 */

import { extraFontAsset, type FontAsset, type FontFace } from '@meerrec/fonts';

import { loadRuntime } from './runtime.js';

/** Запись шрифта в форме `{ family, bytes, weight, style }` для `export_*_pdf_with*`. */
export interface ExtraFont {
  family: string;
  bytes: Uint8Array;
  weight: 400 | 700;
  style: 'normal' | 'italic';
}

const PDF_FACES: readonly FontFace[] = ['regular', 'bold', 'italic', 'bold-italic'];

const FACE_WIRE: Readonly<Record<FontFace, { weight: 400 | 700; style: 'normal' | 'italic' }>> = {
  regular: { weight: 400, style: 'normal' },
  bold: { weight: 700, style: 'normal' },
  italic: { weight: 400, style: 'italic' },
  'bold-italic': { weight: 700, style: 'italic' },
};

const cached = new Map<string, Promise<Uint8Array>>();

/**
 * Прочитать все доступные лица только тех семейств пакета, которые названы в `families`.
 *
 * Сравнение семейств без учёта регистра выполняет `extraFontAsset`. Несовпадения
 * не инициализируют runtime и не читают файлы. Чтения всех совпавших файлов
 * (всех лиц всех найденных семейств) начинаются параллельно; отклонённый Promise
 * удаляется из кэша, чтобы повтор мог перечитать файл. Семейство `Symbol` в
 * манифесте указывает на `opensymbol-regular.ttf`, но в PDF передаётся под именем
 * `Symbol` — так ячейки с `<name val="Symbol"/>` находят эти байты без правок
 * раскладки (перевод кодов символов делает Rust).
 *
 * # Errors
 * Если совпавший файл шрифта не разрешается или не читается: `@meerrec/fonts` —
 * зависимость CLI, и её отсутствие означает битую установку, а не документ
 * без шрифта.
 */
export async function loadExtraFonts(families: readonly string[]): Promise<readonly ExtraFont[]> {
  const requests: Array<{ asset: FontAsset; face: FontFace }> = [];
  const seen = new Set<string>();
  for (const family of families) {
    for (const face of PDF_FACES) {
      const asset = extraFontAsset(family, face);
      if (asset === undefined) continue;
      const key = `${asset.family.toLowerCase()}\u0000${face}`;
      if (seen.has(key)) continue;
      seen.add(key);
      requests.push({ asset, face });
    }
  }
  if (requests.length === 0) return [];

  return Promise.all(
    requests.map(async ({ asset, face }) => ({
      family: asset.family,
      bytes: await loadFontBytes(asset.file),
      weight: FACE_WIRE[face].weight,
      style: FACE_WIRE[face].style,
    })),
  );
}

/** Байты файла с кэшем Promise: параллельные семейства делят одно чтение. */
function loadFontBytes(file: string): Promise<Uint8Array> {
  const existing = cached.get(file);
  if (existing !== undefined) return existing;

  const loading = readFont(file);
  cached.set(file, loading);
  void loading.catch(() => {
    // Не удаляем более новый Promise, если повтор уже начал другое чтение.
    if (cached.get(file) === loading) cached.delete(file);
  });
  return loading;
}

async function readFont(file: string): Promise<Uint8Array> {
  const runtime = await loadRuntime();
  return runtime.loadAssetBytes(`@meerrec/fonts/fonts/${file}`);
}
