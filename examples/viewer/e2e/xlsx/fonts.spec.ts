// Общий список гарнитур ленты: локальный CSS preview по имени семейства без
// отдельных `FontFace` и сетевых файлов ради подписи. Документ при этом по
// гибридной политике ADR-0068 грузит свои пакетные/системные шрифты, поэтому
// проверка сети и `document.fonts` ведётся от baseline после его загрузки.

import { expect, test } from '@playwright/test';
import { boot } from '../helpers/boot.js';
import { mockLocalFonts } from '../helpers/local_fonts.js';
import { FONT_OPTIONS } from '../../src/lib/font_options.js';

test('XLSX использует общий font listbox и локальные previews', async ({ page }) => {
  await mockLocalFonts(page, { permission: 'prompt', bytesByFamily: {}, specs: [] });
  const requests: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (request.resourceType() === 'font' || (url.pathname.endsWith('.ttf') && !url.searchParams.has('url'))) {
      requests.push(url.pathname);
    }
  });
  const errors = await boot(page, '/xlsx');
  await page.selectOption('#fixture', 'content-table.xlsx');
  await expect(page.locator('#missing-fonts')).toHaveAttribute(
    'data-font-source',
    'package',
    { timeout: 60_000 },
  );
  const fontFacesBaseline = await page.evaluate(() => document.fonts.size);
  requests.length = 0;
  const combobox = page.getByRole('combobox', { name: 'Гарнитура', exact: true });
  await expect(combobox).toBeEnabled();
  await expect(combobox).toHaveAttribute('data-value', 'Calibri');
  await expect(combobox).toHaveText('Calibri');

  await combobox.click();
  const options = page.getByRole('listbox', { name: 'Гарнитура' }).getByRole('option');
  await expect(options).toHaveCount(FONT_OPTIONS.length);
  await expect(options).toHaveText(FONT_OPTIONS.map((option) => option.label));
  expect(await options.evaluateAll((nodes) => nodes.map((node) => ({
    value: (node as HTMLElement).dataset.value,
    family: getComputedStyle(node).fontFamily.replace(/^["']|["']$/g, ''),
  })))).toEqual(FONT_OPTIONS.map((option) => ({ value: option.value, family: option.label })));

  // Preview — чистый CSS: ни сети за шрифтами, ни новых FontFace в document.fonts.
  expect(requests).toEqual([]);
  expect(await page.evaluate(() => document.fonts.size)).toBe(fontFacesBaseline);

  await options.nth(1).click();
  await expect(combobox).toHaveAttribute('data-value', 'Arial');
  await expect(combobox).toBeFocused();
  expect(errors).toEqual([]);
});
