// Автоматическая загрузка системных шрифтов XLSX на `granted` + visible
// (`mockLocalFonts` по умолчанию эмулирует permission `granted`): мок отдаёт
// байты из `packages/fonts/fonts`, прочитанные в Node. В system-режиме сеть за
// TTF не ходит; Aptos, которого в «системе» теста нет, получает системную
// подстановку через fallback умолчания (видна в статусе). Ниже добавлен и
// consumer-сценарий `prompt` на той же общей политике, что и DOCX.

import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { boot } from '../helpers/boot.js';
import {
  localFontStats,
  mockLocalFonts,
  readSystemFontBytes,
  releaseLocalFonts,
  type SystemFontSpec,
} from '../helpers/local_fonts.js';

const SYSTEM_FONTS: readonly SystemFontSpec[] = [
  { family: 'Arial', file: 'arimo-regular.ttf' },
  { family: 'Times New Roman', file: 'tinos-regular.ttf' },
  { family: 'Georgia', file: 'gelasio-regular.ttf' },
];
const FAMILIES = ['Arial', 'Times New Roman', 'Georgia'] as const;

type Registration = { family: string; byteLength: number };

/** Живёт в XLSX-воркере; системные шрифты в self.fonts сами не появляются. */
async function waitForFaces(expected: string[]): Promise<Record<string, string>> {
  const fonts = globalThis.fonts;
  if (!fonts) throw new Error('FontFaceSet воркера недоступен');
  const deadline = Date.now() + 10_000;
  for (;;) {
    const result: Record<string, string> = {};
    for (const family of expected) {
      const face = Array.from(fonts).find((candidate) =>
        candidate.family.replace(/^["']|["']$/g, '') === family && candidate.status === 'loaded');
      if (face) result[family] = face.status;
    }
    if (expected.every((family) => result[family] === 'loaded')) return result;
    if (Date.now() > deadline) throw new Error(`FontFace timeout: ${JSON.stringify(result)}`);
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

test('XLSX сам догружает системные семейства, сохраняет selection и встраивает их в PDF', async ({ page, browserName }) => {
  const workerPromise = page.waitForEvent('worker', {
    predicate: (candidate) => candidate.url().includes('xlsx_worker'),
  });
  const requests: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.pathname.endsWith('.ttf') && !url.searchParams.has('url')) {
      requests.push(request.url());
    }
  });
  const bytesByFamily = await readSystemFontBytes(SYSTEM_FONTS);
  await mockLocalFonts(page, { bytesByFamily, specs: SYSTEM_FONTS, gate: true });

  const errors = await boot(page, '/xlsx');
  const worker = await workerPromise;
  const registrations: Registration[] = [];
  await page.evaluate(() => {
    const bridge = window.docConverter;
    if (bridge?.kind !== 'xlsx') throw new Error('XLSX viewer не опубликован');
    const viewer = bridge.viewer;
    const original = viewer.registerFont;
    const target = globalThis as unknown as { __xlsxFontRegistrations: Registration[] };
    target.__xlsxFontRegistrations = [];
    viewer.registerFont = async (family, bytes) => {
      target.__xlsxFontRegistrations.push({ family, byteLength: bytes.byteLength });
      return original.call(viewer, family, bytes);
    };
    const originalBatch = viewer.registerFontFaceBatch!.bind(viewer);
    viewer.registerFontFaceBatch = async (family, weight, style, bytes) => {
      if (weight === 400 && style === 'normal') {
        target.__xlsxFontRegistrations.push({ family, byteLength: bytes.byteLength });
      }
      return originalBatch(family, weight, style, bytes);
    };
  });

  // Держим ответ каталога до первой проверки: иначе автозагрузка может
  // закончиться сразу после selectOption, и промежуточный Arial уже исчезнет.
  await page.selectOption('#fixture', 'styles-font-names.xlsx');
  await expect(page.locator('#missing-fonts')).toContainText('Arial');
  await expect.poll(() => localFontStats(page).then((stats) => stats.queries)).toBe(1);
  await page.evaluate(() => window.docConverter?.kind === 'xlsx'
    ? window.docConverter.viewer.setSelection('B2', { scrollIntoView: false })
    : Promise.reject(new Error('не тот viewer')));
  await releaseLocalFonts(page);

  for (const family of FAMILIES) {
    await expect(page.locator('#missing-fonts')).not.toContainText(family);
  }
  // Неизвестная гарнитура получает явную системную замену (Aptos → Arial):
  // реестр её больше не ждёт, а подмена видна в статусе (ADR-0064).
  await expect(page.locator('#status')).toContainText('замены: Aptos → Arial');
  const actualRegistrations = await page.evaluate(() =>
    (globalThis as unknown as { __xlsxFontRegistrations: Registration[] }).__xlsxFontRegistrations);
  expect(actualRegistrations.map((entry) => entry.family)).toEqual(expect.arrayContaining([...FAMILIES]));
  expect(actualRegistrations.every((entry) => entry.byteLength > 1000)).toBe(true);
  expect(await worker.evaluate(waitForFaces, [...FAMILIES])).toEqual({
    Arial: 'loaded', 'Times New Roman': 'loaded', Georgia: 'loaded',
  });
  expect(requests).toEqual([]);

  const selection = await page.evaluate(() => window.docConverter?.kind === 'xlsx'
    ? window.docConverter.viewer.getSelection()
    : null);
  expect(selection?.active).toEqual({ row: 1, col: 1 });
  expect(await page.evaluate(() => window.docConverter?.kind === 'xlsx'
    ? window.docConverter.viewer.sheetIndex
    : -1)).toBe(0);

  if (browserName === 'chromium') {
    const downloadPromise = page.waitForEvent('download');
    await page.locator('#export-pdf').click();
    const download = await downloadPromise;
    const path = await download.path();
    const pdf = await readFile(path!);
    const text = pdf.toString('latin1');
    expect(text).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?Arimo-Regular\b/);
    expect(text).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?Tinos-Regular\b/);
    expect(text).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?Gelasio-Regular\b/);
  }
  expect(errors).toEqual([]);
});

test('XLSX на prompt грузит package без queryLocalFonts, а системные — только по кнопке', async ({ page }) => {
  const requests: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.pathname.endsWith('.ttf') && !url.searchParams.has('url')) {
      requests.push(request.url());
    }
  });
  const bytesByFamily = await readSystemFontBytes(SYSTEM_FONTS);
  await mockLocalFonts(page, {
    bytesByFamily,
    specs: SYSTEM_FONTS,
    permission: 'prompt',
    grantOnPrompt: true,
  });

  const errors = await boot(page, '/xlsx');
  const button = page.locator('#load-fonts');
  const missing = page.locator('#missing-fonts');
  await expect(button).toBeDisabled();
  await expect(missing).not.toHaveText('все шрифты на месте');

  await page.selectOption('#fixture', 'styles-font-names.xlsx');
  await expect(missing).toHaveAttribute('data-font-source', 'package', { timeout: 60_000 });
  expect((await localFontStats(page)).queries).toBe(0);
  expect(requests.length).toBeGreaterThan(0);
  await expect(button).toBeEnabled();
  await expect(button).toHaveAttribute('aria-label', 'использовать системные шрифты');

  await button.click();
  await expect(missing).toHaveAttribute('data-font-source', 'system', { timeout: 60_000 });
  expect((await localFontStats(page)).queries).toBe(1);
  await expect(button).toBeDisabled();
  expect(errors).toEqual([]);
});
