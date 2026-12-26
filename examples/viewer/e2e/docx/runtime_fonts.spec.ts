// Системные и гибридные шрифты DOCX: на `granted` и видимой вкладке каталог
// (`window.queryLocalFonts`) отдаёт байты без клика, регистрация family
// перераскладывает документ, а на `prompt`/`denied`/`unsupported` демо сначала
// берёт пакетные `@meerrec/fonts` без вызова `queryLocalFonts`.
//
// Мок эмулирует и permission state, и `queryLocalFonts` (default `granted` для
// прежних system-auto тестов). Байты читаются в Node из `packages/fonts/fonts`
// (тестовый стенд, не runtime-источник демо).

import { expect, test, type Page } from '@playwright/test';

import { boot } from '../helpers/boot.js';
import { openFixture, pageCount } from '../helpers/docx_frame.js';
import { downloadPdf } from '../helpers/download.js';
import {
  allowNextLocalFontPrompt,
  localFontStats,
  mockLocalFonts,
  readSystemFontBytes,
  releaseLocalFonts,
  type MockLocalFontPermission,
  type SystemFontSpec,
} from '../helpers/local_fonts.js';

/**
 * «Установленные» семейства теста: имена документов и их замены. Calibri нет
 * в каталоге: замена умолчания — служебная регистрация (Arial по fallback
 * core), поэтому шпион отфильтровывает алиасы Calibri/Carlito.
 */
const SYSTEM_FONTS: readonly SystemFontSpec[] = [
  { family: 'Arial', file: 'arimo-regular.ttf' },
  { family: 'SimSun', file: 'notoserifsc-regular.ttf' },
  { family: 'Microsoft YaHei', file: 'notosanssc-regular.ttf' },
  { family: 'NSimSun', file: 'notoserifsc-regular.ttf' },
  { family: 'Noto Naskh Arabic', file: 'NotoNaskhArabic-Regular.ttf' },
];

interface FontRegistration {
  family: string;
  /** Порядковый номер успешного `viewer.open`, к которому относится вызов. */
  generation: number;
  byteLength: number;
}

interface FontSpy {
  opened: number;
  registrations: FontRegistration[];
}

declare global {
  interface Window {
    __docxFontSpy?: FontSpy;
  }
}

/** Состояния запрошенных семейств в `FontFaceSet` самого docx-worker'а. */
const waitForRuntimeFaces = async (families: readonly string[]): Promise<Record<string, string>> => {
  const scope = globalThis as unknown as { fonts?: FontFaceSet };
  const fonts = scope.fonts;
  if (!fonts) return Object.fromEntries(families.map((family) => [family, 'no-fonts-api']));
  const deadline = Date.now() + 20_000;
  for (;;) {
    const faces = Array.from(fonts);
    const states = Object.fromEntries(
      families.map((family) => [
        family,
        faces.find((candidate) => candidate.family === family)?.status ?? 'missing',
      ]),
    );
    if (Object.values(states).every((state) => state === 'loaded')) return states;
    if (Date.now() > deadline) return states;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
};

/**
 * Обёртка над публичной ручкой считает успешные открытия и регистрации. Вызов
 * записывается до RPC: ожидание `#missing-fonts` ниже подтверждает его конец.
 */
async function installFontSpy(page: Page): Promise<void> {
  await page.evaluate(() => {
    const bridge = window.docConverter;
    if (bridge?.kind !== 'docx') throw new Error('DOCX viewer не опубликован');
    const viewer = bridge.viewer;
    const spy: FontSpy = { opened: 0, registrations: [] };
    window.__docxFontSpy = spy;

    const open = viewer.open.bind(viewer);
    viewer.open = async (source, options) => {
      const pages = await open(source, options);
      spy.opened += 1;
      return pages;
    };
    const register = viewer.registerFont.bind(viewer);
    viewer.registerFont = async (family, bytes) => {
      // Алиасы умолчания не считаются: core заменяет Calibri/Carlito всегда,
      // даже при пустом missingFonts (ADR-0064), а тест следит за семействами
      // документа.
      if (family !== 'Calibri' && family !== 'Carlito') {
        spy.registrations.push({ family, generation: spy.opened, byteLength: bytes.byteLength });
      }
      return register(family, bytes);
    };
    const registerBatch = viewer.registerFontFaceBatch!.bind(viewer);
    viewer.registerFontFaceBatch = async (family, weight, style, bytes) => {
      // Семейство учитывается один раз — по regular-лицу, как прежде по registerFont.
      if (weight === 400 && style === 'normal' && family !== 'Calibri' && family !== 'Carlito') {
        spy.registrations.push({ family, generation: spy.opened, byteLength: bytes.byteLength });
      }
      return registerBatch(family, weight, style, bytes);
    };
  });
}

async function fontSpy(page: Page): Promise<FontSpy> {
  return page.evaluate(() => {
    const spy = window.__docxFontSpy;
    if (!spy) throw new Error('font spy не установлен');
    return {
      opened: spy.opened,
      registrations: spy.registrations.map((registration) => ({ ...registration })),
    };
  });
}

async function generationFamilies(page: Page, generation: number): Promise<string[]> {
  const spy = await fontSpy(page);
  return spy.registrations
    .filter((registration) => registration.generation === generation)
    .map((registration) => registration.family)
    .sort();
}

/** Дождаться не только вызовов, но и последней перераскладки поколения. */
async function waitForGeneration(
  page: Page,
  generation: number,
  families: readonly string[],
): Promise<void> {
  await expect.poll(() => fontSpy(page).then((spy) => spy.opened)).toBeGreaterThanOrEqual(generation);
  await expect.poll(() => generationFamilies(page, generation)).toEqual([...families].sort());
  await expect(page.locator('#missing-fonts')).toHaveText('все шрифты на месте', { timeout: 30_000 });
  await expect(page.locator('#load-fonts')).toBeDisabled();
  expect(await generationFamilies(page, generation)).toEqual([...families].sort());
}

/** Поставить мок каталога и слушать любые сетевые TTF: их быть не должно. */
async function installSystemFonts(
  page: Page,
  options: {
    failures?: number;
    gate?: boolean;
    permission?: MockLocalFontPermission;
    grantOnPrompt?: boolean;
  } = {},
): Promise<string[]> {
  const requests: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    // `?import&url` — JS-модуль, экспортирующий строку URL, а не скачанный TTF.
    if (url.pathname.endsWith('.ttf') && !url.searchParams.has('url')) {
      requests.push(request.url());
    }
  });
  const bytesByFamily = await readSystemFontBytes(SYSTEM_FONTS);
  await mockLocalFonts(page, { bytesByFamily, specs: SYSTEM_FONTS, ...options });
  return requests;
}

test.describe('DOCX: автоматические системные шрифты', () => {
  test('без click загружает Arial и SimSun, регистрирует family и обновляет missingFonts', async ({ page, browserName }) => {
    const workerPromise = page.waitForEvent('worker', {
      predicate: (candidate) => candidate.url().includes('docx_worker'),
    });
    const requests = await installSystemFonts(page);

    const errors = await boot(page, '/docx');
    const worker = await workerPromise;
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');
    await waitForGeneration(page, 1, ['Arial', 'SimSun']);

    // Успешный auto не затирает итог открытия: регистрационный шпион выше
    // доказывает завершение без клика, сетевых запросов за TTF нет вовсе.
    await expect(page.locator('#status')).toContainText('one_paragraph.docx: 1 стр.');
    const spy = await fontSpy(page);
    expect(spy.registrations.map((registration) => registration.byteLength)).toHaveLength(2);
    expect(spy.registrations.every((registration) => registration.byteLength > 0)).toBe(true);
    expect(requests).toEqual([]);
    expect(await pageCount(page)).toBe(1);

    if (browserName === 'chromium') {
      const faceStates = await worker.evaluate(waitForRuntimeFaces, ['Arial', 'SimSun']);
      expect(faceStates).toEqual({ Arial: 'loaded', SimSun: 'loaded' });
    }
    expect(errors).toEqual([]);
  });

  test('CJK ленивы до open, загружаются автоматически после него и попадают в PDF BaseFont', async ({ page, browserName }) => {
    test.skip(browserName !== 'chromium', 'полные CJK TTF и worker FontFace проверяются в Chromium');

    const workerPromise = page.waitForEvent('worker', {
      predicate: (candidate) => candidate.url().includes('docx_worker'),
    });
    const requests = await installSystemFonts(page);

    const errors = await boot(page, '/docx');
    const worker = await workerPromise;
    await installFontSpy(page);
    // Меню и инициализация воркера системный каталог не запрашивают.
    expect(requests).toEqual([]);
    expect((await localFontStats(page)).queries).toBe(0);

    await openFixture(page, 'cjk/runtime_substitutes.docx');

    // NSimSun и SimSun — разные имена одного «файла», регистрируются отдельно.
    await waitForGeneration(page, 1, ['Arial', 'Microsoft YaHei', 'NSimSun', 'SimSun']);
    expect(requests).toEqual([]);
    const faceStates = await worker.evaluate(waitForRuntimeFaces, ['Microsoft YaHei', 'NSimSun', 'SimSun']);
    expect(faceStates).toEqual({ 'Microsoft YaHei': 'loaded', NSimSun: 'loaded', SimSun: 'loaded' });

    // PDF использует те же зарегистрированные байты, а не Carlito fallback.
    const file = await downloadPdf(page, '#export-pdf');
    const pdf = file.bytes.toString('latin1');
    expect(pdf).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?NotoSansSC-Regular\b/);
    expect(pdf).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?NotoSerifSC-Regular\b/);
    expect(errors).toEqual([]);
  });

  test('editor и undo reopen регистрируют каждую family ровно раз на поколение из кэша байтов', async ({ page }) => {
    const requests = await installSystemFonts(page);
    const errors = await boot(page, '/docx');
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');
    const families = ['Arial', 'SimSun'] as const;
    await waitForGeneration(page, 1, families);
    const blobsAfterFirstOpen = (await localFontStats(page)).blobs;

    // Команда editor-worker возвращает новый DOCX и идёт через тот же openDocument.
    page.once('dialog', (dialog) => {
      void dialog.accept('landscape');
    });
    await page.getByRole('tab', { name: 'Макет' }).click();
    await page.getByRole('button', { name: 'Ориентация', exact: true }).click();
    // Диагностика шрифтов живёт на «Главной»; reopen уже запущен командой.
    await page.getByRole('tab', { name: 'Главная' }).click();
    await waitForGeneration(page, 2, families);

    await page.getByRole('button', { name: 'Отменить', exact: true }).click();
    await waitForGeneration(page, 3, families);

    const spy = await fontSpy(page);
    expect(spy.opened).toBe(3);
    for (let generation = 1; generation <= 3; generation += 1) {
      expect(await generationFamilies(page, generation)).toEqual([...families].sort());
    }
    // Реестр воркера на reopen очищается, но байты остаются в кэше загрузчика:
    // регистрации повторяются, повторного чтения blob нет.
    expect((await localFontStats(page)).blobs).toBe(blobsAfterFirstOpen);
    expect(requests).toEqual([]);
    expect(errors).toEqual([]);
  });

  test('abort старого поколения молчалив и не меняет состояние нового открытия', async ({ page }) => {
    await installSystemFonts(page, { gate: true });
    const errors = await boot(page, '/docx');
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');
    await expect.poll(() => localFontStats(page).then((stats) => stats.queries)).toBe(1);
    await expect(page.locator('#load-fonts')).toBeDisabled();

    // Второй open отменяет ожидание первого и заводит свой запрос каталога.
    await openFixture(page, 'rtl/arabic_noto.docx');
    await expect.poll(() => localFontStats(page).then((stats) => stats.queries)).toBe(2);
    expect((await fontSpy(page)).opened).toBe(2);
    await releaseLocalFonts(page);
    // Даём promise-цепочке отменённого поколения полностью пройти catch/finally.
    await page.evaluate(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Новый каталог ещё удерживается: старый finally не должен освободить
    // кнопку, а старый abort — заменить статус сообщением об ошибке.
    await expect(page.locator('#status')).toContainText('rtl/arabic_noto.docx:');
    await expect(page.locator('#status')).not.toContainText('AbortError');
    await expect(page.locator('#load-fonts')).toBeDisabled();
    expect(await generationFamilies(page, 1)).toEqual([]);
    expect(await generationFamilies(page, 2)).toEqual([]);

    await releaseLocalFonts(page);
    await waitForGeneration(page, 2, ['Arial', 'Noto Naskh Arabic', 'SimSun']);
    expect(errors).toEqual([]);
  });

  test('granted system error без источника: auto package фолбэк, нет auto query-повтора, ручная кнопка — system', async ({ page }) => {
    // На granted первый вызов queryLocalFonts падает (failures: 1, но state
    // разрешения остаётся granted): документ не должен остаться без источника —
    // сразу поднимается package, а system повторяется только явным кликом.
    const requests = await installSystemFonts(page, { failures: 1 });

    const errors = await boot(page, '/docx');
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');

    const status = page.locator('#status');
    const missing = page.locator('#missing-fonts');
    await expect(missing).toHaveAttribute('data-font-source', 'package', { timeout: 30_000 });
    await expect(status).toContainText('системные шрифты не загрузились');
    await expect(status).toContainText('использованы пакетные');
    await expect(missing).toContainText('пакетные');
    const button = page.locator('#load-fonts');
    await expect(button).toBeEnabled();
    await expect(button).toHaveAttribute('aria-label', 'использовать системные шрифты');
    expect((await localFontStats(page)).queries).toBe(1);
    expect(requests.length).toBeGreaterThan(0);
    // Пакет реально зарегистрировал семейства документа в поколении 1.
    expect(await generationFamilies(page, 1)).toEqual(['Arial', 'SimSun']);

    // Автоматического повтора queryLocalFonts нет: следующий только по клику.
    await page.waitForTimeout(400);
    expect((await localFontStats(page)).queries).toBe(1);
    await button.click();
    await expect.poll(() => localFontStats(page).then((stats) => stats.queries)).toBe(2);
    await expect(missing).toHaveAttribute('data-font-source', 'system');
    await expect(missing).toHaveText('все шрифты на месте', { timeout: 30_000 });
    await expect(status).toContainText('шрифты — загружено: 4');
    await expect(status).not.toContainText('не удалось:');
    await expect(button).toBeDisabled();
    expect(errors).toEqual([]);
  });
});

test.describe('DOCX: гибридная политика пакетных и системных шрифтов', () => {
  test('prompt: до open кнопка disabled; package грузится без queryLocalFonts, click — system', async ({ page }) => {
    const requests = await installSystemFonts(page, { permission: 'prompt', grantOnPrompt: true });
    const errors = await boot(page, '/docx');
    const button = page.locator('#load-fonts');
    const missing = page.locator('#missing-fonts');

    await expect(button).toBeDisabled();
    await expect(missing).not.toHaveText('все шрифты на месте');
    expect((await localFontStats(page)).queries).toBe(0);

    await openFixture(page, 'simple/one_paragraph.docx');
    await expect(missing).toHaveAttribute('data-font-source', 'package', { timeout: 60_000 });
    // Auto-политика prompt ни разу не обратилась к Local Font Access.
    expect((await localFontStats(page)).queries).toBe(0);
    expect(requests.length).toBeGreaterThan(0);
    await expect(page.locator('#status')).toContainText('пакетные шрифты');
    await expect(button).toBeEnabled();
    await expect(button).toHaveAttribute('title', 'системные');
    await expect(button).toHaveAttribute('aria-label', 'использовать системные шрифты');

    await button.click();
    await expect(missing).toHaveAttribute('data-font-source', 'system', { timeout: 60_000 });
    expect((await localFontStats(page)).queries).toBe(1);
    await expect(missing).toHaveText('все шрифты на месте');
    await expect(button).toBeDisabled();
    await expect(page.locator('#status')).toContainText('шрифты — загружено:');
    expect(errors).toEqual([]);
  });

  test('prompt: dismiss на click оставляет package и честный retry; повторное Allow — system', async ({ page }) => {
    const requests = await installSystemFonts(page, { permission: 'prompt' });
    const errors = await boot(page, '/docx');
    const button = page.locator('#load-fonts');
    const missing = page.locator('#missing-fonts');

    await openFixture(page, 'simple/one_paragraph.docx');
    await expect(missing).toHaveAttribute('data-font-source', 'package', { timeout: 60_000 });
    expect((await localFontStats(page)).queries).toBe(0);
    expect(requests.length).toBeGreaterThan(0);
    const packageRequests = requests.length;

    // Первый клик эмулирует закрытие native prompt (разрешение остаётся prompt).
    await button.click();
    await expect(page.locator('#status')).toContainText('остаются пакетные шрифты', { timeout: 30_000 });
    expect((await localFontStats(page)).queries).toBe(1);
    await expect(missing).toHaveAttribute('data-font-source', 'package');
    // Package уже был источником: dismiss не запускает повторную package-загрузку.
    expect(requests.length).toBe(packageRequests);
    await expect(button).toBeEnabled();
    await expect(button).toHaveAttribute('aria-label', 'использовать системные шрифты');

    // Второй клик пользователь разрешает в native prompt: источник становится system.
    await allowNextLocalFontPrompt(page);
    await button.click();
    await expect(missing).toHaveAttribute('data-font-source', 'system', { timeout: 60_000 });
    expect((await localFontStats(page)).queries).toBe(2);
    await expect(button).toBeDisabled();
    expect(errors).toEqual([]);
  });

  for (const mode of ['denied', 'unsupported'] as const) {
    test(`permission ${mode}: только package без queryLocalFonts и повторов, UI объясняет причину`, async ({ page, browserName }) => {
      const requests = await installSystemFonts(page, { permission: mode });
      const errors = await boot(page, '/docx');
      const button = page.locator('#load-fonts');
      const missing = page.locator('#missing-fonts');

      await openFixture(page, 'fonts/system_font_fallback.docx');
      await expect(missing).toHaveAttribute('data-font-source', 'package', { timeout: 60_000 });
      expect((await localFontStats(page)).queries).toBe(0);
      expect(requests.length).toBeGreaterThan(0);
      await expect(button).toBeDisabled();
      if (mode === 'denied') {
        await expect(missing).toContainText('системные запрещены');
        await expect(page.locator('#status')).toContainText('системные шрифты запрещены');
      } else {
        await expect(missing).toContainText('системные недоступны');
        await expect(page.locator('#status')).toContainText('системные шрифты недоступны');
      }

      // Без повторных автоматических попыток спросить системный каталог.
      await page.waitForTimeout(500);
      expect((await localFontStats(page)).queries).toBe(0);

      // PDF использует те же пакетные регистрации: Times New Roman → Tinos.
      if (browserName === 'chromium') {
        const file = await downloadPdf(page, '#export-pdf');
        expect(file.bytes.toString('latin1')).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?Tinos/);
      }
      expect(errors).toEqual([]);
    });
  }

  test('granted на скрытой вкладке: package, после перехода в visible — auto system без жеста', async ({ page }) => {
    await installSystemFonts(page);
    const errors = await boot(page, '/docx');
    await page.evaluate(() => {
      const scope = globalThis as unknown as { __mockVisibility: string };
      scope.__mockVisibility = 'hidden';
      Object.defineProperty(document, 'visibilityState', {
        configurable: true,
        get: () => scope.__mockVisibility,
      });
    });

    await openFixture(page, 'simple/one_paragraph.docx');
    const missing = page.locator('#missing-fonts');
    await expect(missing).toHaveAttribute('data-font-source', 'package', { timeout: 60_000 });
    expect((await localFontStats(page)).queries).toBe(0);

    // Возвращаем вкладку в visible — системные грузятся сами, без клика.
    await page.evaluate(() => {
      const scope = globalThis as unknown as { __mockVisibility: string };
      scope.__mockVisibility = 'visible';
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await expect(missing).toHaveAttribute('data-font-source', 'system', { timeout: 60_000 });
    expect((await localFontStats(page)).queries).toBe(1);
    await expect(missing).toHaveText('все шрифты на месте');
    await expect(page.locator('#load-fonts')).toBeDisabled();
    expect(errors).toEqual([]);
  });
});
