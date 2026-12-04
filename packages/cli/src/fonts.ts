/**
 * Шрифты, которых нет в движке, — из пакета `@meerrec/fonts`.
 *
 * `doc-converter-render` несёт только подрезанные Carlito: документ, назвавший
 * другую гарнитуру, меряется и рисуется ими, и ширины расходятся молча. В
 * браузере шрифт догружает вызывающий (ADR-0060), а CLI берёт файлы из
 * `@meerrec/fonts` (ADR-0061) и передаёт их экспортёру PDF: он разбирает
 * документ заново и реестра просмотрщика не видит.
 *
 * Загружаются только семейства, названные документом и присутствующие в
 * [`extraFontAsset`]: Carlito уже вшит, а неизвестные имена игнорируются.
 * Байты кешируются по имени файла на процесс: общий файл двух семейств читается
 * один раз, но каждое семейство получает свою запись для PDF-экспортёра.
 */

import { extraFontAsset, type FontAsset } from '@meerrec/fonts';

import { loadRuntime } from './runtime.js';

/** Пара «семейство, байты» в форме, которую ждёт `export_docx_pdf_with`. */
export interface ExtraFont {
  family: string;
  bytes: Uint8Array;
}

const cached = new Map<string, Promise<Uint8Array>>();

/**
 * Прочитать только те шрифты пакета, которые названы в `families`.
 *
 * Сравнение семейств без учёта регистра выполняет `extraFontAsset`. Несовпадения
 * не инициализируют runtime и не читают файлы. Чтения совпавших файлов идут
 * параллельно; отклонённый Promise удаляется из кэша, чтобы повтор мог
 * перечитать файл.
 *
 * # Errors
 * Если совпавший файл шрифта не разрешается или не читается: `@meerrec/fonts` —
 * зависимость CLI, и её отсутствие означает битую установку, а не документ
 * без шрифта.
 */
export async function loadExtraFonts(families: readonly string[]): Promise<readonly ExtraFont[]> {
  const assets: FontAsset[] = [];
  const seen = new Set<string>();
  for (const family of families) {
    const asset = extraFontAsset(family);
    if (asset === undefined) continue;
    const key = asset.family.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    assets.push(asset);
  }
  if (assets.length === 0) return [];

  return Promise.all(
    assets.map(async (asset) => ({
      family: asset.family,
      bytes: await loadFontBytes(asset.file),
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
