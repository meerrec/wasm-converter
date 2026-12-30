// Сквозная проверка локальной кросс-origin изоляции:
// A — штатные заголовки Vite на localhost изолируют страницу без service worker;
// B — при срезанных COOP/COEP страница поднимает резервный `/sw.js` и перезагружается
// уже изолированной (см. `localIsolationSw` в `vite.config.ts` и `src/lib/isolation.ts`).

import { createServer, request as httpRequest } from 'node:http';
import type { Server } from 'node:http';
import { createConnection } from 'node:net';
import type { Duplex } from 'node:stream';
import { expect, test } from '@playwright/test';
import { boot } from './helpers/boot.js';
import { waitForViewer } from './helpers/bridge.js';

interface WorkerReadyEvent {
  type: string | null;
  transport: string | null;
  backend: string | null;
  crossOriginIsolated: boolean | null;
}

declare global {
  interface Window {
    __workerReady?: WorkerReadyEvent[];
  }
}

/**
 * Записывает ответы `ready` всех `Worker` страницы.
 *
 * `addInitScript` исполняется до скриптов страницы на КАЖДОЙ навигации, включая
 * `window.location.reload()` внутри `ensureCrossOriginIsolation`: без него воркер
 * успел бы ответить `ready` до того, как тест смог бы повесить слушатель.
 */
function captureWorkerReady(): void {
  window.__workerReady = [];
  const OriginalWorker = window.Worker;
  window.Worker = new Proxy(OriginalWorker, {
    construct(target, args) {
      const worker = Reflect.construct(target, args) as Worker;
      worker.addEventListener('message', (event: MessageEvent<unknown>) => {
        const data: unknown = event.data;
        if (typeof data !== 'object' || data === null) return;
        const record = data as Record<string, unknown>;
        if (record.type !== 'ready') return;
        window.__workerReady?.push({
          type: 'ready',
          transport: typeof record.transport === 'string' ? record.transport : null,
          backend: typeof record.backend === 'string' ? record.backend : null,
          crossOriginIsolated:
            typeof record.crossOriginIsolated === 'boolean' ? record.crossOriginIsolated : null,
        });
      });
      return worker;
    },
  });
}

/** Статический список срезаемых заголовков — ключи ищутся в нижнем регистре. */
const STRIPPED_HEADERS: Record<string, true> = {
  'cross-origin-opener-policy': true,
  'cross-origin-embedder-policy': true,
  'cross-origin-resource-policy': true,
};

test('на localhost даёт SharedArrayBuffer с транспортом sab без сервис-воркера', async ({ page }) => {
  await page.addInitScript(captureWorkerReady);
  // `boot` вешает сбор `pageerror` и console.error до своего `page.goto('/#/xlsx')`.
  const errors = await boot(page, '/xlsx');

  const state = await page.evaluate(async () => {
    const bridge = window.docConverter;
    return {
      crossOriginIsolated: window.crossOriginIsolated,
      sabType: typeof SharedArrayBuffer,
      sabByteLength: typeof SharedArrayBuffer === 'function' ? new SharedArrayBuffer(128).byteLength : 0,
      swCount: (await navigator.serviceWorker.getRegistrations()).length,
      transport: bridge?.kind === 'xlsx' ? bridge.viewer.transport : null,
      renderMode: bridge?.kind === 'xlsx' ? bridge.viewer.renderMode : null,
      sabWorkerReady: (window.__workerReady ?? []).some(
        (event) =>
          event.type === 'ready' &&
          event.transport === 'sab' &&
          event.backend === 'worker' &&
          event.crossOriginIsolated === true,
      ),
    };
  });

  expect(state.crossOriginIsolated).toBe(true);
  expect(state.sabType).toBe('function');
  expect(state.sabByteLength).toBe(128);
  // Изоляция получена от HTTP-заголовков Vite, поэтому фолбэк-воркер не нужен.
  expect(state.swCount).toBe(0);
  expect(state.transport).toBe('sab');
  expect(state.renderMode).toBe('worker');
  expect(state.sabWorkerReady).toBe(true);

  // Явно открываем книгу через изолированный воркер: `ready` подтверждает выбор
  // транспорта, а кадр PNG доказывает, что путь рендера целиком работает.
  const opened = await page.evaluate(async () => {
    const bridge = window.docConverter;
    if (bridge?.kind !== 'xlsx') throw new Error('мост XLSX не опубликован');
    const response = await fetch(
      new URL('/fixtures/xlsx/sheets-three.xlsx', window.location.origin),
    );
    if (!response.ok) throw new Error(`фикстура не загрузилась: HTTP ${response.status}`);
    const result = await bridge.viewer.open(await response.arrayBuffer());
    return Array.isArray(result) ? result.length : 0;
  });
  expect(opened).toBeGreaterThan(0);

  const pngBytes = await page.evaluate(
    async () => (await window.docConverter!.viewer.exportPng()).byteLength,
  );
  expect(pngBytes).toBeGreaterThan(100);
  expect(errors).toEqual([]);
});

test('при срезанных COOP/COEP поднимает сервис-воркер, изолирует страницу и включает sab', async ({
  page,
  baseURL,
  browserName,
}) => {
  test.skip(
    browserName !== 'chromium',
    'резервный воркер рассчитан на браузеры с supportsCredentiallessFrames (сегодня Chromium)',
  );
  if (!baseURL) throw new Error('Playwright baseURL не задан');

  // Апстрим берём из baseURL фикстуры, а не из захардкоженного порта: прокси
  // остаётся верным при смене порта dev-сервера.
  const upstream = new URL(baseURL);
  const sockets = new Set<Duplex>();
  const trackSocket = (socket: Duplex): void => {
    // Сокет проходит и через 'connection', и через 'upgrade'/'response', а keep-alive
    // переиспользует его между запросами: повторная подписка накапливает слушателей.
    if (sockets.has(socket)) return;
    sockets.add(socket);
    socket.on('close', () => sockets.delete(socket));
    // Без слушателя 'error' разрыв сокета бросил бы необработанное исключение в раннер.
    socket.on('error', () => socket.destroy());
  };

  const proxy = createServer((req, res) => {
    const upstreamReq = httpRequest({
      hostname: upstream.hostname,
      port: upstream.port,
      path: req.url ?? '/',
      method: req.method,
      headers: { ...req.headers, host: upstream.host },
    });
    req.pipe(upstreamReq);

    upstreamReq.on('response', (upRes) => {
      if (upRes.socket) trackSocket(upRes.socket);
      const filtered: Record<string, string | string[]> = {};
      for (const [key, value] of Object.entries(upRes.headers)) {
        if (value === undefined || STRIPPED_HEADERS[key.toLowerCase()] === true) continue;
        filtered[key] = value;
      }
      res.writeHead(upRes.statusCode ?? 502, filtered);
      upRes.pipe(res);
      upRes.on('error', () => res.destroy());
    });
    upstreamReq.on('error', () => res.destroy());
    res.on('close', () => upstreamReq.destroy());
  });

  // HMR Vite ходит по WebSocket мимо Service Worker: апгрейд пересылаем сокет-в-сокет,
  // иначе страница завалит консоль ошибками подключения HMR-клиента.
  proxy.on('connection', trackSocket);
  proxy.on('upgrade', (req, clientSocket, head) => {
    trackSocket(clientSocket);
    const upstreamReq = httpRequest({
      hostname: upstream.hostname,
      port: upstream.port,
      path: req.url ?? '/',
      method: req.method,
      headers: { ...req.headers, host: upstream.host },
    });
    upstreamReq.on('upgrade', (upRes, upSocket, upHead) => {
      trackSocket(upSocket);
      const lines: string[] = [];
      for (const [key, value] of Object.entries(upRes.headers)) {
        if (value === undefined) continue;
        if (Array.isArray(value)) {
          for (const item of value) lines.push(`${key}: ${item}`);
        } else {
          lines.push(`${key}: ${value}`);
        }
      }
      clientSocket.write(
        `HTTP/1.1 ${upRes.statusCode ?? 101} ${upRes.statusMessage ?? 'Switching Protocols'}\r\n${lines.join('\r\n')}\r\n\r\n`,
      );
      if (upHead.length > 0) clientSocket.write(upHead);
      if (head.length > 0) upSocket.write(head);
      upSocket.pipe(clientSocket);
      clientSocket.pipe(upSocket);
      upSocket.on('close', () => clientSocket.destroy());
      clientSocket.on('close', () => upSocket.destroy());
    });
    upstreamReq.on('error', () => clientSocket.destroy());
    clientSocket.on('error', () => upstreamReq.destroy());
    upstreamReq.end();
  });

  const port = await new Promise<number>((resolve, reject) => {
    // `Promise.withResolvers` недоступен в Node 20 (окружение раннера) и lib ES2022.
    proxy.once('error', reject);
    proxy.listen(0, '127.0.0.1', () => {
      const address = proxy.address();
      if (address === null || typeof address === 'string') {
        reject(new Error('прокси не получил TCP-порт'));
        return;
      }
      resolve(address.port);
    });
  });
  const origin = `http://localhost:${port}`;

  const pageErrors: string[] = [];
  const consoleErrors: string[] = [];
  page.on('pageerror', (error) => pageErrors.push(String(error)));
  page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
  });

  try {
    // Init-скрипт ставим ДО первого goto: он переживёт `location.reload()` и соберёт
    // `ready` уже изолированного документа (до перезагрузки воркер идёт на `bytes`).
    await page.addInitScript(captureWorkerReady);
    // `localhost`, а не IP: SW доступен только в доверенном контексте, а `scope`
    // регистрации сверяем именно с `http://localhost:<port>/`.
    await page.goto(`${origin}/#/xlsx`);

    await expect
      .poll(
        async () => {
          try {
            return await page.evaluate(async () => {
              const regs = await navigator.serviceWorker.getRegistrations();
              const reg = regs[0];
              const controllerUrl = navigator.serviceWorker.controller?.scriptURL ?? null;
              const sabReady = (window.__workerReady ?? []).some(
                (event) =>
                  event.type === 'ready' &&
                  event.transport === 'sab' &&
                  event.backend === 'worker' &&
                  event.crossOriginIsolated === true,
              );
              return (
                window.crossOriginIsolated &&
                controllerUrl !== null &&
                controllerUrl.endsWith('/sw.js') &&
                sabReady &&
                regs.length === 1 &&
                (reg?.active?.scriptURL.endsWith('/sw.js') ?? false) &&
                reg?.scope === `${window.location.origin}/`
              );
            });
          } catch {
            // Авто-перезагрузка из `ensureCrossOriginIsolation` уничтожает контекст
            // посреди `evaluate` — это ожидаемая фаза, продолжаем опрос.
            return false;
          }
        },
        { timeout: 30_000 },
      )
      .toBe(true);

    const state = await page.evaluate(async () => {
      const regs = await navigator.serviceWorker.getRegistrations();
      const reg = regs[0];
      return {
        crossOriginIsolated: window.crossOriginIsolated,
        sabType: typeof SharedArrayBuffer,
        sabByteLength: typeof SharedArrayBuffer === 'function' ? new SharedArrayBuffer(256).byteLength : 0,
        controllerUrl: navigator.serviceWorker.controller?.scriptURL ?? null,
        registrationCount: regs.length,
        activeScriptUrl: reg?.active?.scriptURL ?? null,
        scope: reg?.scope ?? null,
        readyEvents: (window.__workerReady ?? []).filter((event) => event.type === 'ready'),
      };
    });

    expect(state.crossOriginIsolated).toBe(true);
    expect(state.sabType).toBe('function');
    expect(state.sabByteLength).toBe(256);
    expect(state.controllerUrl).toBe(`${origin}/sw.js`);
    expect(state.registrationCount).toBe(1);
    expect(state.activeScriptUrl).toBe(`${origin}/sw.js`);
    expect(state.scope).toBe(`${origin}/`);
    expect(state.readyEvents).toContainEqual(
      expect.objectContaining({ transport: 'sab', backend: 'worker', crossOriginIsolated: true }),
    );

    // Мост появляется уже после `ready` воркера — ждём именно мост XLSX.
    await waitForViewer(page, 'xlsx');
    const opened = await page.evaluate(async () => {
      const bridge = window.docConverter;
      if (bridge?.kind !== 'xlsx') throw new Error('мост XLSX не опубликован');
      // Фикстуру запрашиваем у origin прокси (а не baseURL напрямую), чтобы запрос
      // прошёл через SW и остался на том же изолированном origin.
      const response = await fetch(
        new URL('/fixtures/xlsx/sheets-three.xlsx', window.location.origin),
      );
      if (!response.ok) throw new Error(`фикстура не загрузилась: HTTP ${response.status}`);
      const result = await bridge.viewer.open(await response.arrayBuffer());
      return Array.isArray(result) ? result.length : 0;
    });
    expect(opened).toBeGreaterThan(0);

    const pngBytes = await page.evaluate(
      async () => (await window.docConverter!.viewer.exportPng()).byteLength,
    );
    expect(pngBytes).toBeGreaterThan(100);

    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
  } finally {
    // Закрываем все сокеты (включая upgrade) до ожидания `close()`, иначе висящие
    // HMR/keep-alive соединения не дадут серверу остановиться. `finally` срабатывает
    // и при падении assert'а, и при таймауте теста Playwright (120 с).
    for (const socket of sockets) socket.destroy();
    proxy.closeAllConnections();
    await new Promise<void>((resolve) => {
      const timer = setTimeout(resolve, 5000);
      proxy.close(() => {
        clearTimeout(timer);
        resolve();
      });
    });

    const stillListening = await new Promise<boolean>((resolve) => {
      const probe = createConnection({ host: '127.0.0.1', port });
      probe.once('connect', () => {
        probe.destroy();
        resolve(true);
      });
      probe.once('error', () => {
        probe.destroy();
        resolve(false);
      });
    });
    expect(stillListening).toBe(false);
  }
});
