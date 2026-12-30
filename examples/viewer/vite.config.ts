import { readdir, readFile } from 'node:fs/promises';
import type { IncomingMessage, ServerResponse } from 'node:http';
import path from 'node:path';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';

const DOCX_ROOT = path.resolve(import.meta.dirname, '../../test-fixtures/docx');
const XLSX_ROOT = path.resolve(import.meta.dirname, '../../test-fixtures/xlsx');
const PPTX_ROOT = path.resolve(import.meta.dirname, '../../test-fixtures/pptx');
const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';
const XLSX_MIME = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
const PPTX_MIME = 'application/vnd.openxmlformats-officedocument.presentationml.presentation';

/**
 * Рекурсивно обходит каталог фикстур и возвращает имена файлов с расширением
 * `ext` — пути от корня фикстур, с категорией (`simple/one_paragraph.docx`):
 * документы и презентации лежат по подкаталогам, а не в один уровень, как
 * книги XLSX. Отбор и порядок одинаковы у dev-сервера и сборки.
 */
async function walkFixtureNames(dir: string, prefix = '', ext: string): Promise<string[]> {
  const entries = await readdir(dir, { withFileTypes: true });
  const names: string[] = [];
  for (const entry of entries) {
    const relative = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      names.push(...(await walkFixtureNames(path.join(dir, entry.name), relative, ext)));
    } else if (entry.name.endsWith(ext)) {
      names.push(relative);
    }
  }
  return names.sort();
}

/** Имена фикстур DOCX — рекурсивный обход DOCX_ROOT с фильтром `.docx`. */
async function docxFixtureNames(): Promise<string[]> {
  return walkFixtureNames(DOCX_ROOT, '', '.docx');
}

/**
 * Имена фикстур XLSX: книги лежат одним уровнем, поэтому каталог обходится
 * плоско. Отбор и порядок одинаковы у dev-сервера и сборки.
 */
async function xlsxFixtureNames(): Promise<string[]> {
  const names = await readdir(XLSX_ROOT);
  return names.filter((n) => n.endsWith('.xlsx')).sort();
}

/** Имена фикстур PPTX — рекурсивный обход PPTX_ROOT с фильтром `.pptx`. */
async function pptxFixtureNames(): Promise<string[]> {
  return walkFixtureNames(PPTX_ROOT, '', '.pptx');
}

/** Корень фикстур: каталог на диске, MIME его файлов и отбор имён. */
interface FixtureRoot {
  readonly dir: string;
  readonly mime: string;
  readonly names: () => Promise<string[]>;
}

const ROOTS: Record<string, FixtureRoot> = {
  docx: { dir: DOCX_ROOT, mime: DOCX_MIME, names: () => docxFixtureNames() },
  xlsx: { dir: XLSX_ROOT, mime: XLSX_MIME, names: xlsxFixtureNames },
  pptx: { dir: PPTX_ROOT, mime: PPTX_MIME, names: () => pptxFixtureNames() },
};

/** Путь к фикстуре по имени из запроса; `null` — имени нельзя доверять. */
function fixturePath(root: string, name: string): string | null {
  // Имя приходит из URL: `..` в нём вывел бы за пределы каталога фикстур.
  if (name.includes('..') || name.startsWith('/')) return null;
  const full = path.resolve(root, name);
  return full.startsWith(`${root}${path.sep}`) ? full : null;
}

/**
 * Отдаёт фикстуры трёх примеров: `/fixtures/docx/<категория>/<имя>.docx`,
 * `/fixtures/pptx/<категория>/<имя>.pptx` и `/fixtures/xlsx/<имя>.xlsx`.
 *
 * Складывать сотни документов, презентаций и книг в `public/` незачем: они и
 * так лежат в репозитории, и примеру нужен только доступ на чтение во время
 * разработки.
 */
function fixtures(): Plugin {
  return {
    name: 'doc-converter-fixtures',
    configureServer(server) {
      server.middlewares.use('/fixtures', (req, res, next) => {
        const name = decodeURIComponent((req.url ?? '').split('?')[0] ?? '').replace(/^\/+/, '');
        const slash = name.indexOf('/');
        const kind = slash < 0 ? '' : name.slice(0, slash);
        const relative = slash < 0 ? '' : name.slice(slash + 1);
        // Неизвестный корень — не наша фикстура: пусть запрос обработает дальше.
        const root = Object.hasOwn(ROOTS, kind) ? ROOTS[kind] : undefined;
        if (!root) {
          next();
          return;
        }
        if (relative === 'index.json') {
          void root.names().then((names) => {
            res.setHeader('Content-Type', 'application/json');
            res.end(JSON.stringify(names));
          });
          return;
        }
        // Расширение чужого корня (`/fixtures/xlsx/…docx`) — тоже неизвестный
        // случай: имени такого файла в корне нет, отдаём запрос дальше.
        const full = relative.endsWith(`.${kind}`) ? fixturePath(root.dir, relative) : null;
        if (!full) {
          next();
          return;
        }
        readFile(full)
          .then((body) => {
            res.setHeader('Content-Type', root.mime);
            res.end(body);
          })
          .catch(next);
      });
    },
    // В dev фикстуры отдаёт middleware выше, а в собранном виде их иначе не
    // было бы вовсе: на Pages пример открывает документы тем же путём `/fixtures/`.
    async generateBundle() {
      const entries = Object.entries(ROOTS);
      for (const [kind, root] of entries) {
        const names = await root.names();
        for (const name of names) {
          this.emitFile({
            type: 'asset',
            fileName: `fixtures/${kind}/${name}`,
            source: await readFile(path.join(root.dir, name)),
          });
        }
        this.emitFile({
          type: 'asset',
          fileName: `fixtures/${kind}/index.json`,
          source: JSON.stringify(names),
        });
      }
    },
  };
}

/**
 * Отдаёт `/sw.js` в dev и `vite preview` теми же байтами, что и на Pages
 * (`scripts/pages/sw.js`), но только для локальных серверов: файл не кладётся
 * в `public/`, а значит не попадает в `dist/` и не ломает раскладку публикации
 * (workflow Pages сам кладёт воркер в корень `.pages/sw.js`, а не в `/viewer/`).
 * `configurePreviewServer` нужен отдельно: `vite preview` раздаёт собранный
 * `dist/`, где `sw.js` нет, и без него резерв в preview не работал бы.
 *
 * Читаем файл на каждый запрос: он маленький, а правки `sw.js` сразу видны
 * браузеру без перезапуска Vite и без закэшированной копии.
 */
function localIsolationSw(): Plugin {
  const swFile = path.resolve(import.meta.dirname, '../../scripts/pages/sw.js');
  let routes: Record<string, true> = { '/sw.js': true };

  // Регистрируемся как pre-hook (без возврата функции из configureServer /
  // configurePreviewServer): SPA fallback Vite живёт среди внутренних
  // middleware после pre-hook и иначе отдал бы на `/sw.js` index.html с
  // `Content-Type: text/html`, на чём регистрация воркера падает.
  const middleware = (
    req: IncomingMessage,
    res: ServerResponse,
    next: (err?: unknown) => void,
  ): void => {
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      next();
      return;
    }
    const pathname = new URL(req.url ?? '/', 'http://localhost').pathname;
    if (!Object.hasOwn(routes, pathname)) {
      next();
      return;
    }
    readFile(swFile)
      .then((content) => {
        // Ответ, завершённый в pre-hook, идёт мимо внутреннего middleware
        // заголовков Vite, поэтому COOP/COEP/CORP ставим здесь сами: сам
        // скрипт воркера тоже запрашивается под COEP изолированной страницы.
        res.statusCode = 200;
        res.setHeader('Content-Type', 'text/javascript; charset=utf-8');
        res.setHeader('Cache-Control', 'no-cache');
        // Заголовок лишь ограничивает максимально допустимую область воркера
        // сверху; дефолтную область самого скрипта он не меняет (`isolation.ts`
        // вызывает `register()` без `scope`).
        res.setHeader('Service-Worker-Allowed', '/');
        res.setHeader('Cross-Origin-Opener-Policy', 'same-origin');
        res.setHeader('Cross-Origin-Embedder-Policy', 'require-corp');
        res.setHeader('Cross-Origin-Resource-Policy', 'same-origin');
        if (req.method === 'HEAD') {
          res.end();
        } else {
          res.end(content);
        }
      })
      // Явный 500 через `next(err)`, а не `next()`: падение в SPA fallback
      // отдало бы `index.html` с `text/html` и тихо сломало бы регистрацию.
      .catch(next);
  };

  return {
    name: 'doc-converter-local-isolation-sw',
    configResolved(config) {
      // Путь регистрации считаем той же формулой, что `siteRootUrl` в
      // `src/lib/viewer_urls.ts`: `../` от `BASE_URL`, то есть уровень выше базы.
      // При базе `/repo/viewer/` (Pages) это `/repo/sw.js`, а не `/repo/viewer/sw.js`.
      // `/sw.js` оставляем явно: это путь при локальной базе `/` (и `/wasm-converter/`).
      const swPath = new URL('../sw.js', new URL(config.base, 'http://localhost')).pathname;
      routes = { '/sw.js': true, [swPath]: true };
    },
    configureServer(server) {
      server.middlewares.use(middleware);
    },
    configurePreviewServer(server) {
      server.middlewares.use(middleware);
    },
  };
}

export default defineConfig({
  // Pages отдаёт проект по `/wasm-converter/`, значение базы приходит из
  // workflow; локально и в тестах база остаётся корнем.
  base: process.env.VITE_BASE ?? '/',
  plugins: [react(), fixtures(), localIsolationSw()],
  optimizeDeps: {
    // Редактор подтягивает jszip и xmldom из ленивых чанков страниц и воркера:
    // без явного списка Vite обнаруживает их при первом открытии документа,
    // пересобирает бандл зависимостей и перезагружает страницу посреди open().
    include: ['jszip', '@xmldom/xmldom'],
  },
  server: {
    // SharedArrayBuffer доступен только в cross-origin isolated окружении.
    headers: {
      'Cross-Origin-Opener-Policy': 'same-origin',
      'Cross-Origin-Embedder-Policy': 'require-corp',
      // WebKit требует CORP и на same-origin подресурсы воркера: без него
      // импорт `/@fs/.../vite/dist/client/env.mjs` блокируется COEP.
      'Cross-Origin-Resource-Policy': 'same-origin',
    },
  },
  preview: {
    headers: {
      'Cross-Origin-Opener-Policy': 'same-origin',
      'Cross-Origin-Embedder-Policy': 'require-corp',
      // WebKit требует CORP и на same-origin подресурсы воркера: без него
      // импорт `/@fs/.../vite/dist/client/env.mjs` блокируется COEP.
      'Cross-Origin-Resource-Policy': 'same-origin',
    },
  },
  worker: {
    format: 'es',
  },
});
