// Предпросмотр рисует браузерным canvas'ом: без зарегистрированного `FontFace`
// строка `ctx.font = "…px Carlito"` уходит в подстановку браузера, и текст
// разъезжается с PDF, куда те же сабсеты встроены, — это и ловим.
//
// Точного совпадения с метриками раскладки при этом требовать нельзя: браузер
// применяет кернинг, а `FontRegistry::measure()` его ещё не считает — строка
// собирается суммой advance'ов (ADR-0005), отсюда ≈0,5 % расхождения на этой
// строке.
//
// Замер идёт в самом воркере: `FontFace` регистрируется в его области
// видимости, документу не виден, а `document.fonts.check` для этой проверки
// не годится — она отвечает `true` и при отсутствующем шрифте.

import { expect, test, type Page } from '@playwright/test';
import { boot } from '../helpers/boot.js';
import { openFixture } from '../helpers/docx_frame.js';

/** Эталонная строка: кириллица, латиница и цифры — набор сабсета целиком. */
const PROBE = 'Проверка шрифта Wg 123';

/** Ширина строки настоящим сабсетом Carlito при 32px. */
const SUBSET_PX = 349.05;

/** Подстановка браузера на той же строке — ≈397px: промах видно сразу. */
const FALLBACK_PX = 397.0;

/** Контракт ленты: подпись — открытое лицо, значение — семейство документа. */
const FONT_OPTIONS = [
  { label: 'Carlito', value: 'Calibri' },
  { label: 'Caladea', value: 'Cambria' },
  { label: 'Tinos', value: 'Times New Roman' },
  { label: 'Arimo', value: 'Arial' },
  { label: 'Gelasio', value: 'Georgia' },
  { label: 'Cascadia Mono', value: 'Consolas' },
  { label: 'Cousine', value: 'Courier New' },
  { label: 'Comic Neue', value: 'Comic Sans MS' },
  { label: 'Anton', value: 'Impact' },
  { label: 'Archivo Black', value: 'Arial Black' },
  { label: 'Selawik', value: 'Segoe UI' },
  { label: 'DejaVu Sans', value: 'Verdana' },
  { label: 'EB Garamond', value: 'Garamond' },
  { label: 'Liberation Mono', value: 'Liberation Mono' },
  { label: 'Liberation Sans', value: 'Liberation Sans' },
  { label: 'Liberation Serif', value: 'Liberation Serif' },
  { label: 'DejaVu Sans', value: 'Lucida Sans' },
  { label: 'Noto Sans SC', value: 'Microsoft YaHei' },
  { label: 'Noto Serif SC', value: 'NSimSun' },
  { label: 'OpenSymbol', value: 'OpenSymbol' },
] as const;

const PREVIEW_FAMILIES: string[] = [...new Set(FONT_OPTIONS.map((option) => option.label))];

/**
 * Допуск замера: платформенное квантование advance'ов. FreeType на Linux
 * округляет продвижение каждого глифа до целого пикселя, браузер на macOS
 * считает его дробным, — на строке-зонде это даёт худший случай в полпикселя
 * на глиф. Различению «сабсет или подстановка» допуск не мешает: до
 * подстановки (≈397px) остаётся 397 − 349 − 11 ≈ 37px запаса.
 */
const TOLERANCE_PX = PROBE.length / 2;

/** Итог ожидания регистрации. */
type FaceState = 'loaded' | 'no-fonts-api' | 'timeout';

/** Запускается в воркере предпросмотра; живёт без окружающих имён. */
const waitForCarlito = async (): Promise<FaceState> => {
  const scope = globalThis as unknown as { fonts?: FontFaceSet };
  const fonts = scope.fonts;
  if (!fonts) return 'no-fonts-api';
  const deadline = Date.now() + 10_000;
  for (;;) {
    const face = Array.from(fonts).find((candidate) => candidate.family === 'Carlito');
    if (face?.status === 'loaded') return 'loaded';
    if (Date.now() > deadline) return 'timeout';
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
};

/** Замер в воркере; строка шрифта — как у painter'а для 32px regular. */
const measure = async (text: string): Promise<number> => {
  const ctx = new OffscreenCanvas(600, 100).getContext('2d');
  if (!ctx) throw new Error('нет 2d-контекста');
  ctx.font = '32px Carlito, sans-serif';
  return ctx.measureText(text).width;
};

/** Открыть маленький DOCX: до него команды ленты, включая гарнитуру, disabled. */
async function openFontDocument(page: Page): Promise<string[]> {
  const errors = await boot(page, '/docx');
  await openFixture(page, 'simple/one_paragraph.docx');
  await expect(page.getByRole('combobox', { name: 'Гарнитура' })).toBeEnabled();
  return errors;
}

/** Активный пункт по связи combobox → aria-activedescendant. */
async function activeOption(page: Page) {
  const combobox = page.getByRole('combobox', { name: 'Гарнитура' });
  const id = await combobox.getAttribute('aria-activedescendant');
  expect(id).not.toBeNull();
  return page.locator(`[id="${id ?? ''}"]`);
}

test('гарнитуры имеют точные подписи, значения и main-document preview', async ({ page }) => {
  const requests: string[] = [];
  page.on('request', (request) => {
    if (request.resourceType() !== 'font') return;
    const path = new URL(request.url()).pathname;
    if (path.includes('/fonts/')) requests.push(path);
  });
  const errors = await openFontDocument(page);
  // До открытия popup разрешён только preview выбранного Carlito: закрытый
  // контрол тоже рисуется настоящей гарнитурой. Остальные файлы ждут открытия.
  expect(requests.filter((path) => path.endsWith('/carlito-subset.ttf'))).toHaveLength(1);
  expect(requests.filter((path) => !path.endsWith('/carlito-subset.ttf'))).toEqual([]);
  const combobox = page.getByRole('combobox', { name: 'Гарнитура', exact: true });
  await expect(combobox).toHaveAttribute('role', 'combobox');
  await expect(combobox).toHaveAttribute('aria-haspopup', 'listbox');
  await expect(combobox).toHaveAttribute('data-value', 'Calibri');
  await expect(combobox).toHaveText('Carlito');

  await combobox.click();
  const listbox = page.getByRole('listbox', { name: 'Гарнитура' });
  await expect(listbox).toBeVisible();
  const options = listbox.getByRole('option');
  await expect(options).toHaveCount(FONT_OPTIONS.length);
  const actual = await options.evaluateAll((nodes) => nodes.map((node) => {
    const element = node as HTMLElement;
    return {
      label: element.textContent,
      value: element.getAttribute('data-value'),
      fontFamily: element.style.fontFamily.replace(/^["']|["']$/g, ''),
      selected: element.getAttribute('aria-selected'),
    };
  }));
  expect(actual).toEqual(FONT_OPTIONS.map((option, index) => ({
    ...option,
    fontFamily: option.label,
    selected: index === 0 ? 'true' : 'false',
  })));

  await expect.poll(() => page.evaluate((families) => families.filter((family) =>
    !Array.from(document.fonts).some(
      (face) => face.family.replace(/^["']|["']$/g, '') === family && face.status === 'loaded',
    )), PREVIEW_FAMILIES), { timeout: 30_000 }).toEqual([]);
  const loaded = await page.evaluate((families) => Array.from(document.fonts)
    .filter((face) => families.includes(face.family.replace(/^["']|["']$/g, '')))
    .map((face) => ({ family: face.family.replace(/^["']|["']$/g, ''), status: face.status })), PREVIEW_FAMILIES);
  expect(loaded).toHaveLength(PREVIEW_FAMILIES.length);
  expect(loaded.every((face) => face.status === 'loaded')).toBe(true);

  // Полные CJK принадлежат runtime-документу; в popup грузятся только preview.
  expect(requests.some((path) => path.endsWith('/notosanssc-preview.ttf'))).toBe(true);
  expect(requests.some((path) => path.endsWith('/notoserifsc-preview.ttf'))).toBe(true);
  expect(requests.some((path) => path.endsWith('/notosanssc-regular.ttf'))).toBe(false);
  expect(requests.some((path) => path.endsWith('/notoserifsc-regular.ttf'))).toBe(false);
  expect(requests.filter((path) => path.endsWith('/dejavusans-regular.ttf'))).toHaveLength(1);

  const firstOpenRequests = requests.length;
  await combobox.press('Escape');
  await combobox.click();
  await expect(listbox).toBeVisible();
  // Promise-кэш делит даже два пункта DejaVu Sans и не повторяет fetch.
  expect(requests).toHaveLength(firstOpenRequests);
  await options.nth(1).click();
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'Cambria');
  await expect(combobox).toBeFocused();
  expect(errors).toEqual([]);
});

test('воркер меряет текст настоящим сабсетом Carlito', async ({ page }) => {
  const workerPromise = page.waitForEvent('worker', {
    predicate: (candidate) => candidate.url().includes('docx_worker'),
  });
  const errors = await boot(page, '/docx');
  const worker = await workerPromise;

  // Сначала регистрация, потом замер — и только в этом порядке: в Chromium
  // промах по конкретной строке шрифта, записанный движком до регистрации,
  // остаётся в кэше воркера на всю сессию, и замер до неё отравил бы проверку
  // навсегда (проверено зондами слайса).
  const state = await worker.evaluate(waitForCarlito);
  expect(state, 'сабсет Carlito не зарегистрировался в воркере').toBe('loaded');

  const width = await worker.evaluate(measure, PROBE);
  expect(
    Math.abs(width - SUBSET_PX),
    `ширина «${PROBE}» — ${width}px: сабсет Carlito даёт ${SUBSET_PX}px, ` +
      `подстановка браузера ≈${FALLBACK_PX}px`,
  ).toBeLessThanOrEqual(TOLERANCE_PX);

  expect(errors).toEqual([]);
});

test('combobox ведёт клавиатуру, typeahead, фокус и прокрутку', async ({ page }) => {
  await openFontDocument(page);
  const combobox = page.getByRole('combobox', { name: 'Гарнитура', exact: true });
  const listbox = page.getByRole('listbox', { name: 'Гарнитура' });
  await combobox.focus();
  await page.keyboard.press('Enter');
  await expect(listbox).toBeVisible();
  await expect(combobox).toHaveAttribute('aria-expanded', 'true');
  await expect(await activeOption(page)).toHaveText('Carlito');

  await page.keyboard.press('ArrowDown');
  await expect(await activeOption(page)).toHaveText('Caladea');
  await page.keyboard.press('ArrowUp');
  await expect(await activeOption(page)).toHaveText('Carlito');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'Cambria');
  await expect(combobox).toHaveText('Caladea');
  await expect(combobox).toBeFocused();

  // Space открывает на keyup; Home/End двигают active descendant, а не выбор.
  await page.keyboard.press('Space');
  await expect(listbox).toBeVisible();
  await page.keyboard.press('Home');
  await expect(await activeOption(page)).toHaveText('Carlito');
  await expect(combobox).toHaveAttribute('data-value', 'Cambria');
  await page.keyboard.press('End');
  await expect(await activeOption(page)).toHaveText('OpenSymbol');
  await expect.poll(() => listbox.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await page.keyboard.press('Space');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'OpenSymbol');

  await page.keyboard.press('ArrowDown');
  await page.keyboard.type('liberation ser', { delay: 30 });
  await expect(await activeOption(page)).toHaveText('Liberation Serif');
  await page.keyboard.press('Escape');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toBeFocused();
  await expect(combobox).toHaveAttribute('data-value', 'OpenSymbol');

  await page.keyboard.press('ArrowDown');
  await page.keyboard.type('t');
  await expect(await activeOption(page)).toHaveText('Tinos');
  await page.keyboard.press('Space');
  await expect(combobox).toHaveAttribute('data-value', 'Times New Roman');

  await combobox.click();
  await expect(listbox).toBeVisible();
  await page.locator('.ofc-titlebar__doc').click();
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'Times New Roman');

  await combobox.focus();
  await page.keyboard.press('ArrowDown');
  await expect(listbox).toBeVisible();
  await page.keyboard.press('Tab');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).not.toBeFocused();
});

test('preview повторяет неудачную загрузку и кэширует успешную', async ({ page }) => {
  await openFontDocument(page);
  let attempts = 0;
  await page.route('**/caladea-regular.ttf', async (route) => {
    attempts += 1;
    if (attempts === 1) await route.abort('failed');
    else await route.continue();
  });
  const combobox = page.getByRole('combobox', { name: 'Гарнитура', exact: true });
  await combobox.click();
  await expect.poll(() => attempts).toBe(1);
  await combobox.press('Escape');
  await combobox.click();
  await expect.poll(() => attempts).toBe(2);
  await page.waitForFunction(() => Array.from(document.fonts).some(
    (face) => face.family === 'Caladea' && face.status === 'loaded',
  ));
  await combobox.press('Escape');
  await combobox.click();
  await expect(page.getByRole('listbox', { name: 'Гарнитура' })).toBeVisible();
  expect(attempts).toBe(2);
});
