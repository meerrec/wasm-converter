import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { boot } from '../helpers/boot.js';

const FILES = ['arimo-regular.ttf', 'tinos-regular.ttf', 'gelasio-regular.ttf'] as const;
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

test('XLSX сам догружает семейства, сохраняет selection и встраивает их в PDF', async ({ page, browserName }) => {
  const workerPromise = page.waitForEvent('worker', {
    predicate: (candidate) => candidate.url().includes('xlsx_worker'),
  });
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
  });

  // Держим ответы до первой проверки: иначе на localhost автозагрузка может
  // закончиться сразу после selectOption, и промежуточный Arial уже исчезнет.
  let releaseFonts!: () => void;
  const fontGate = new Promise<void>((resolve) => { releaseFonts = resolve; });
  await page.route(
    (url) => FILES.some((file) => url.pathname.endsWith(`/${file}`)),
    async (route) => {
      await fontGate;
      await route.continue();
    },
  );
  const responses = FILES.map((file) => page.waitForResponse(
    (response) => new URL(response.url()).pathname.endsWith(`/${file}`),
    { timeout: 30_000 },
  ));
  await page.selectOption('#fixture', 'styles-font-names.xlsx');
  await expect(page.locator('#missing-fonts')).toContainText('Arial');
  await page.evaluate(() => window.docConverter?.kind === 'xlsx'
    ? window.docConverter.viewer.setSelection('B2', { scrollIntoView: false })
    : Promise.reject(new Error('не тот viewer')));
  releaseFonts();

  for (const responsePromise of responses) {
    const response = await responsePromise;
    expect(response.status()).toBe(200);
    expect((await response.body()).byteLength).toBeGreaterThan(1000);
  }
  for (const family of FAMILIES) {
    await expect(page.locator('#missing-fonts')).not.toContainText(family);
  }
  // Неизвестная гарнитура остаётся честной диагностикой, но не мешает остальным.
  await expect(page.locator('#missing-fonts')).toContainText('Courier New');
  const actualRegistrations = await page.evaluate(() =>
    (globalThis as unknown as { __xlsxFontRegistrations: Registration[] }).__xlsxFontRegistrations);
  expect(actualRegistrations.map((entry) => entry.family)).toEqual(expect.arrayContaining([...FAMILIES]));
  expect(await worker.evaluate(waitForFaces, [...FAMILIES])).toEqual({
    Arial: 'loaded', 'Times New Roman': 'loaded', Georgia: 'loaded',
  });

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
