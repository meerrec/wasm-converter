// Подъём страницы примера в браузере: общий вход для всех сквозных спеков.

import { writeFile } from 'node:fs/promises';
import { setTimeout as delay } from 'node:timers/promises';
import { test, type Page, type Worker } from '@playwright/test';
import { waitForViewer } from './bridge.js';

interface TrackedPage {
  pageErrors: string[];
  consoleMessages: string[];
  requestFailed: string[];
  pendingRequests: Map<unknown, string>;
  workers: Array<{ worker: Worker; url: string }>;
  attached: boolean;
}

const tracked = new WeakMap<Page, TrackedPage>();

function trackPage(page: Page): TrackedPage {
  const existing = tracked.get(page);
  if (existing) return existing;
  const state: TrackedPage = {
    pageErrors: [],
    consoleMessages: [],
    requestFailed: [],
    pendingRequests: new Map(),
    workers: [],
    attached: true,
  };
  tracked.set(page, state);
  page.on('pageerror', (error) => {
    if (state.pageErrors.length < 100) state.pageErrors.push(String(error.stack ?? error));
  });
  page.on('crash', () => {
    state.pageErrors.push('PAGE_CRASH_EVENT');
  });
  page.on('close', () => {
    state.pageErrors.push(`PAGE_CLOSE_EVENT (crash=${page.isClosed()})`);
  });
  page.on('console', (message) => {
    const text = message.text();
    const type = message.type();
    if (state.consoleMessages.length < 300 && (type === 'error' || type === 'warning' || text.includes('[WKDIAG]') || text.includes('doc-converter') || text.includes('[frame'))) {
      state.consoleMessages.push(`${type}: ${text.slice(0, 500)}`);
    }
  });
  page.on('request', (request) => {
    if (state.pendingRequests.size < 300) {
      state.pendingRequests.set(request, `${request.method()} ${request.url()}`);
    }
  });
  const dropRequest = (request: unknown): void => {
    state.pendingRequests.delete(request);
  };
  page.on('requestfinished', dropRequest);
  page.on('requestfailed', (request) => {
    dropRequest(request);
    if (state.requestFailed.length < 100) {
      state.requestFailed.push(`${request.url()} :: ${request.failure()?.errorText ?? 'unknown'}`);
    }
  });
  page.on('worker', (worker) => {
    state.workers.push({ worker, url: worker.url() });
  });
  return state;
}

test.afterEach(async ({ page }, testInfo) => {
  if (testInfo.status === testInfo.expectedStatus) return;
  try {
    const state = trackPage(page);
    const bounded = <T>(p: Promise<T>, ms: number): Promise<T | string> =>
      Promise.race([p.catch((e: unknown) => `ERR:${String(e)}`), delay(ms, `TIMEOUT_AFTER_${ms}MS`)]);

    const pageSnap = await bounded(
      page.evaluate(() => {
        const bridge = (window as unknown as { docConverter?: { kind?: string; viewer?: { pageCount?: number } } }).docConverter;
        const w = window as unknown as { __mainDiag?: string[]; __docxOpenDiag?: string[] };
        return {
          nowMs: Math.round(performance.now()),
          visibility: document.visibilityState,
          crossOriginIsolated: window.crossOriginIsolated,
          status: document.querySelector('#status')?.textContent ?? null,
          missingFonts: document.querySelector('#missing-fonts')?.textContent ?? null,
          bridgeKind: bridge?.kind ?? null,
          pageCount: bridge?.viewer?.pageCount ?? null,
          mainDiag: (w.__mainDiag ?? []).slice(-100),
          docxOpenDiag: (w.__docxOpenDiag ?? []).slice(-60),
          recentResources: performance.getEntriesByType('resource').slice(-40).map((e) => {
            const r = e as PerformanceResourceTiming;
            return `${Math.round(r.startTime)}+${Math.round(r.duration)}ms(respEnd=${Math.round(r.responseEnd)}) ${r.name.slice(0, 160)}`;
          }),
        };
      }),
      8000,
    );

    const workerSnaps: unknown[] = [];
    for (const item of state.workers.slice(-6)) {
      const snap = await bounded(
        item.worker.evaluate(() => {
          const g = globalThis as unknown as { __wkDiag?: string[] };
          return { nowMs: Math.round(performance.now()), wkDiag: (g.__wkDiag ?? []).slice(-140) };
        }),
        5000,
      );
      workerSnaps.push({ url: item.url, snapshot: snap });
    }

    const report = {
      test: testInfo.title,
      status: testInfo.status,
      pageIsClosed: page.isClosed(),
      pageErrors: state.pageErrors,
      consoleTail: state.consoleMessages.slice(-80),
      requestFailed: state.requestFailed,
      pendingRequests: [...state.pendingRequests.values()],
      pageSnap,
      workers: workerSnaps,
    };
    const json = JSON.stringify(report, null, 2);
    const path = testInfo.outputPath('open-diag.json');
    await writeFile(path, json, 'utf8');
    await testInfo.attach('open-diag', { path, contentType: 'application/json' }).catch(() => undefined);
    process.stderr.write(`\n===== OPEN-DIAG ${testInfo.title} =====\n${json}\n===== END OPEN-DIAG =====\n`);
  } catch (error) {
    process.stderr.write(`\n===== OPEN-DIAG HOOK ERROR: ${String(error)} =====\n`);
  }
});

/**
 * Открыть пример и дождаться, пока вьюер поднимется.
 *
 * `a11y` включает `?a11y=1` — DOM-слой и ARIA у DOCX, минимальную обвязку у
 * XLSX. Без флага страница ведёт себя как раньше.
 */
export async function boot(
  page: Page,
  route: '/docx' | '/xlsx' | '/pptx',
  options: { a11y?: boolean } = {},
): Promise<string[]> {
  trackPage(page);
  // Ошибки собираются с самого начала: падение страницы должен показать текст
  // ошибки, а не таймаут ожидания моста.
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(String(error)));
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text());
  });

  await page.goto(`/${options.a11y === true ? '?a11y=1' : ''}#${route}`);
  await page.waitForFunction(() => window.docConverter !== undefined);
  // Мост появляется и у чужого вида, поэтому вид проверяем отдельно — тем
  // ожиданием, которое знает, какого вида вьюер тут нужен.
  await waitForViewer(page, route === '/docx' ? 'docx' : route === '/pptx' ? 'pptx' : 'xlsx');
  return errors;
}
