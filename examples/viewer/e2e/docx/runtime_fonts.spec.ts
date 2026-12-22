// Автоматическая загрузка шрифтов после каждого открытия DOCX: список
// `missingFonts` из ответа воркера превращается в fetch, регистрацию family и
// перераскладку без нажатия кнопки. Кнопка `#load-fonts` остаётся ручным retry.
//
// Ожидания привязаны к сети, регистрациям и списку missingFonts, а не к первому
// кадру: он законно рисуется на Carlito, пока полные шрифты ещё загружаются.

import { expect, test, type Page } from '@playwright/test';

import { boot } from '../helpers/boot.js';
import { openFixture, pageCount } from '../helpers/docx_frame.js';
import { downloadPdf } from '../helpers/download.js';

const CJK_FILES = ['notosanssc-regular.ttf', 'notoserifsc-regular.ttf'] as const;
const RUNTIME_FAMILIES = ['Microsoft YaHei', 'NSimSun', 'SimSun'] as const;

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

/** Полный TTF, а не служебный Vite-модуль `…ttf?url` или preview. */
function runtimeAsset(url: string): string | null {
  if (/[?&]url(?:[=&]|$)/.test(url) || url.includes('-preview.ttf')) return null;
  const match = /\/(NotoNaskhArabic-Regular|arimo-regular|notosanssc-regular|notoserifsc-regular)\.ttf(?:$|\?)/.exec(url);
  return match?.[1] ?? null;
}

function cjkAsset(url: string): (typeof CJK_FILES)[number] | null {
  const asset = runtimeAsset(url);
  return CJK_FILES.find((file) => file === `${asset ?? ''}.ttf`) ?? null;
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
      spy.registrations.push({ family, generation: spy.opened, byteLength: bytes.byteLength });
      return register(family, bytes);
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

test.describe('DOCX: автоматические runtime-шрифты', () => {
  test('без click загружает Arial и SimSun, регистрирует family и обновляет missingFonts', async ({ page, browserName }) => {
    const workerPromise = page.waitForEvent('worker', {
      predicate: (candidate) => candidate.url().includes('docx_worker'),
    });
    const requests: string[] = [];
    page.on('request', (request) => {
      if (runtimeAsset(request.url()) !== null) requests.push(request.url());
    });

    const errors = await boot(page, '/docx');
    const worker = await workerPromise;
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');
    await waitForGeneration(page, 1, ['Arial', 'SimSun']);

    // Успешный auto не затирает итог открытия: сетевые и регистрационные шпионы
    // выше доказывают завершение без клика.
    await expect(page.locator('#status')).toContainText('one_paragraph.docx: 1 стр.');
    const spy = await fontSpy(page);
    expect(spy.registrations.map((registration) => registration.byteLength)).toHaveLength(2);
    expect(spy.registrations.every((registration) => registration.byteLength > 0)).toBe(true);
    expect(requests.filter((url) => runtimeAsset(url) === 'arimo-regular')).toHaveLength(1);
    expect(requests.filter((url) => runtimeAsset(url) === 'notoserifsc-regular')).toHaveLength(1);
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
    const cjkRequests: string[] = [];
    page.on('request', (request) => {
      if (cjkAsset(request.url()) !== null) cjkRequests.push(request.url());
    });

    const errors = await boot(page, '/docx');
    const worker = await workerPromise;
    await installFontSpy(page);
    // Меню и инициализация воркера полные Noto CJK не запрашивают.
    expect(cjkRequests).toEqual([]);

    const responsePromises = CJK_FILES.map((file) =>
      page.waitForResponse((response) => cjkAsset(response.url()) === file),
    );
    await openFixture(page, 'cjk/runtime_substitutes.docx');
    const responses = await Promise.all(responsePromises);
    for (const response of responses) expect(response.status()).toBe(200);

    // NSimSun и SimSun делят один Noto Serif URL, но регистрируются отдельно.
    await waitForGeneration(page, 1, ['Arial', ...RUNTIME_FAMILIES]);
    for (const file of CJK_FILES) {
      expect(cjkRequests.filter((url) => cjkAsset(url) === file)).toHaveLength(1);
    }
    const faceStates = await worker.evaluate(waitForRuntimeFaces, [...RUNTIME_FAMILIES]);
    expect(faceStates).toEqual({ 'Microsoft YaHei': 'loaded', NSimSun: 'loaded', SimSun: 'loaded' });

    // PDF использует те же зарегистрированные байты, а не Carlito fallback.
    const file = await downloadPdf(page, '#export-pdf');
    const pdf = file.bytes.toString('latin1');
    expect(pdf).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?NotoSansSC-Regular\b/);
    expect(pdf).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?NotoSerifSC-Regular\b/);
    expect(errors).toEqual([]);
  });

  test('editor и undo reopen регистрируют каждую family ровно раз на поколение из кэша байтов', async ({ page }) => {
    const requests: string[] = [];
    page.on('request', (request) => {
      if (runtimeAsset(request.url()) !== null) requests.push(request.url());
    });
    const errors = await boot(page, '/docx');
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');
    const families = ['Arial', 'SimSun'] as const;
    await waitForGeneration(page, 1, families);
    const networkAfterFirstOpen = requests.length;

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
    // Реестр воркера на reopen очищается, но байты остаются в глобальном кэше:
    // регистрации повторяются, сетевых запросов нет.
    expect(requests).toHaveLength(networkAfterFirstOpen);
    expect(errors).toEqual([]);
  });

  test('abort старого поколения молчалив и не меняет состояние нового открытия', async ({ page }) => {
    let notifyArialSeen = (): void => {};
    const arialSeen = new Promise<void>((resolve) => {
      notifyArialSeen = resolve;
    });
    let releaseArial = (): void => {};
    const arialGate = new Promise<void>((resolve) => {
      releaseArial = resolve;
    });
    await page.route('**/arimo-regular.ttf', async (route) => {
      notifyArialSeen();
      await arialGate;
      await route.continue();
    });

    let notifyNotoSeen = (): void => {};
    const notoSeen = new Promise<void>((resolve) => {
      notifyNotoSeen = resolve;
    });
    let releaseNoto = (): void => {};
    const notoGate = new Promise<void>((resolve) => {
      releaseNoto = resolve;
    });
    await page.route('**/NotoNaskhArabic-Regular.ttf', async (route) => {
      notifyNotoSeen();
      await notoGate;
      await route.continue();
    });

    const errors = await boot(page, '/docx');
    await installFontSpy(page);
    const arialResponse = page.waitForResponse((response) => runtimeAsset(response.url()) === 'arimo-regular');
    const notoResponse = page.waitForResponse((response) => runtimeAsset(response.url()) === 'NotoNaskhArabic-Regular');
    await openFixture(page, 'simple/one_paragraph.docx');
    await arialSeen;
    await expect(page.locator('#load-fonts')).toBeDisabled();

    // Второй open отменяет ожидание первого, но разделяет его общий fetch Arial.
    await openFixture(page, 'rtl/arabic_noto.docx');
    await notoSeen;
    expect((await fontSpy(page)).opened).toBe(2);
    releaseArial();
    await (await arialResponse).finished();
    // Даём promise-цепочке отменённого поколения полностью пройти catch/finally.
    await page.evaluate(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Новый Noto ещё удерживается: старый finally не должен освободить кнопку,
    // а старый abort — заменить статус сообщением об ошибке.
    await expect(page.locator('#status')).toContainText('rtl/arabic_noto.docx:');
    await expect(page.locator('#status')).not.toContainText('AbortError');
    await expect(page.locator('#load-fonts')).toBeDisabled();
    expect(await generationFamilies(page, 2)).toEqual([]);

    releaseNoto();
    await (await notoResponse).finished();
    await waitForGeneration(page, 2, ['Arial', 'Noto Naskh Arabic', 'SimSun']);
    expect(errors).toEqual([]);
  });

  test('первая ошибка видима и не перезапускается сама; ручная кнопка восстанавливает шрифт', async ({ page }) => {
    let attempts = 0;
    await page.route('**/arimo-regular.ttf', async (route) => {
      attempts += 1;
      if (attempts === 1) await route.abort('failed');
      else await route.continue();
    });

    await boot(page, '/docx');
    await installFontSpy(page);
    await openFixture(page, 'simple/one_paragraph.docx');

    const status = page.locator('#status');
    const missing = page.locator('#missing-fonts');
    await expect(status).toContainText('не удалось: Arial', { timeout: 30_000 });
    await expect(status).toContainText('всё ещё нет: Arial');
    await expect(missing).toContainText('Arial');
    await expect(missing).not.toContainText('SimSun');
    const button = page.locator('#load-fonts');
    await expect(button).toBeEnabled();
    expect(attempts).toBe(1);
    expect(await generationFamilies(page, 1)).toEqual(['SimSun']);

    // Автоматического второго запроса не было: его делает только явный retry.
    await button.click();
    await expect.poll(() => attempts).toBe(2);
    await expect(missing).toHaveText('все шрифты на месте', { timeout: 30_000 });
    await expect(status).toContainText('шрифты — загружено: 1');
    await expect(status).not.toContainText('не удалось:');
    await expect(button).toBeDisabled();
    expect((await fontSpy(page)).registrations.map((registration) => registration.family).sort())
      .toEqual(['Arial', 'SimSun']);
  });
});
