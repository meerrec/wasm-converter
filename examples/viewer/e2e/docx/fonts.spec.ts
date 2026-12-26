// Предпросмотр гарнитур ленты — локальный CSS `font-family` по имени пункта:
// сам preview ни `FontFace` в `document.fonts`, ни сетевых файлов не добавляет.
// Сам документ по гибридной политике ADR-0068 уже загрузил свои шрифты до
// взаимодействия с лентой, поэтому проверяем дельту сети/`document.fonts` на
// открытии и выборе пунктов списка, а не нулевое состояние после open.
//
// Замер воркера ниже относится к другому слою: вшитый сабсет Carlito
// регистрируется в `self.fonts` воркера при инициализации (документ в этом
// тесте не открывается, runtime-шрифты не запускаются), и canvas обязан мерить
// текст им, а не подстановкой браузера.

import { expect, test, type Page } from '@playwright/test';
import { boot } from '../helpers/boot.js';
import { openFixture } from '../helpers/docx_frame.js';
import { mockLocalFonts } from '../helpers/local_fonts.js';
import { FONT_OPTIONS } from '../../src/lib/font_options.js';

/** Эталонная строка: кириллица, латиница и цифры — набор сабсета целиком. */
const PROBE = 'Проверка шрифта Wg 123';

/** Ширина строки настоящим сабсетом Carlito при 32px. */
const SUBSET_PX = 349.05;

/** Подстановка браузера на той же строке — ≈397px: промах видно сразу. */
const FALLBACK_PX = 397.0;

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

test('гарнитуры имеют точные подписи, значения и локальный preview без сети', async ({ page }) => {
  // Фиксируем prompt: документ детерминированно получает пакетные шрифты до
  // замера preview, а доступ к OS-каталогу вообще не используется.
  await mockLocalFonts(page, { permission: 'prompt', bytesByFamily: {}, specs: [] });
  const requests: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (request.resourceType() === 'font' || (url.pathname.endsWith('.ttf') && !url.searchParams.has('url'))) {
      requests.push(url.pathname);
    }
  });
  const errors = await openFontDocument(page);
  // Дожидаемся завершения документной загрузки шрифтов до baseline preview.
  await expect(page.locator('#missing-fonts')).toHaveAttribute(
    'data-font-source',
    'package',
    { timeout: 60_000 },
  );
  const fontFacesBaseline = await page.evaluate(() => document.fonts.size);
  requests.length = 0;
  const combobox = page.getByRole('combobox', { name: 'Гарнитура', exact: true });
  await expect(combobox).toHaveAttribute('role', 'combobox');
  await expect(combobox).toHaveAttribute('aria-haspopup', 'listbox');
  await expect(combobox).toHaveAttribute('data-value', 'Calibri');
  await expect(combobox).toHaveText('Calibri');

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
  // Подпись, значение и CSS-гарнитура совпадают: таблицы подмен больше нет.
  expect(actual).toEqual(FONT_OPTIONS.map((option, index) => ({
    ...option,
    fontFamily: option.label,
    selected: index === 0 ? 'true' : 'false',
  })));
  // Preview не добавляет FontFace в document.fonts и не ходит в сеть.
  expect(requests).toEqual([]);
  expect(await page.evaluate(() => document.fonts.size)).toBe(fontFacesBaseline);

  await combobox.press('Escape');
  await combobox.click();
  await expect(listbox).toBeVisible();
  expect(requests).toEqual([]);
  await options.nth(1).click();
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'Arial');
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
  await expect(await activeOption(page)).toHaveText('Calibri');

  await page.keyboard.press('ArrowDown');
  await expect(await activeOption(page)).toHaveText('Arial');
  await page.keyboard.press('ArrowUp');
  await expect(await activeOption(page)).toHaveText('Calibri');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'Arial');
  await expect(combobox).toHaveText('Arial');
  await expect(combobox).toBeFocused();

  // Space открывает на keyup; Home/End двигают active descendant, а не выбор.
  await page.keyboard.press('Space');
  await expect(listbox).toBeVisible();
  await page.keyboard.press('Home');
  await expect(await activeOption(page)).toHaveText('Calibri');
  await expect(combobox).toHaveAttribute('data-value', 'Arial');
  await page.keyboard.press('End');
  await expect(await activeOption(page)).toHaveText('SimSun');
  await expect.poll(() => listbox.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await page.keyboard.press('Space');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toHaveAttribute('data-value', 'SimSun');

  await page.keyboard.press('ArrowDown');
  await page.keyboard.type('liberation ser', { delay: 30 });
  await expect(await activeOption(page)).toHaveText('Liberation Serif');
  await page.keyboard.press('Escape');
  await expect(listbox).toHaveCount(0);
  await expect(combobox).toBeFocused();
  await expect(combobox).toHaveAttribute('data-value', 'SimSun');

  await page.keyboard.press('ArrowDown');
  // Многосимвольный typeahead заканчивается Enter: Space после «times» —
  // символ имени, а не выбор (контракт контрола).
  await page.keyboard.type('times', { delay: 30 });
  await expect(await activeOption(page)).toHaveText('Times New Roman');
  await page.keyboard.press('Enter');
  await expect(listbox).toHaveCount(0);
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
