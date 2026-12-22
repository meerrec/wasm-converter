import { expect, test } from '@playwright/test';
import { boot } from '../helpers/boot.js';
import { FONT_OPTIONS } from '../../src/lib/font_options.js';

const PREVIEWS = [...new Set(FONT_OPTIONS.map((option) => option.label))];

test('XLSX использует общий font listbox и реальные previews', async ({ page }) => {
  const requests: string[] = [];
  page.on('request', (request) => {
    if (request.resourceType() === 'font' && request.url().includes('/fonts/')) {
      requests.push(new URL(request.url()).pathname);
    }
  });
  const errors = await boot(page, '/xlsx');
  await page.selectOption('#fixture', 'content-table.xlsx');
  const combobox = page.getByRole('combobox', { name: 'Гарнитура', exact: true });
  await expect(combobox).toBeEnabled();
  await expect(combobox).toHaveAttribute('data-value', 'Calibri');
  await expect(combobox).toHaveText('Carlito');

  await combobox.click();
  const options = page.getByRole('listbox', { name: 'Гарнитура' }).getByRole('option');
  await expect(options).toHaveCount(FONT_OPTIONS.length);
  await expect(options).toHaveText(FONT_OPTIONS.map((option) => option.label));
  expect(await options.evaluateAll((nodes) => nodes.map((node) => ({
    value: (node as HTMLElement).dataset.value,
    family: getComputedStyle(node).fontFamily.replace(/^["']|["']$/g, ''),
  })))).toEqual(FONT_OPTIONS.map((option) => ({ value: option.value, family: option.label })));

  await expect.poll(() => page.evaluate((families) => families.filter((family) =>
    !Array.from(document.fonts).some((face) =>
      face.family.replace(/^["']|["']$/g, '') === family && face.status === 'loaded')), PREVIEWS))
    .toEqual([]);
  expect(requests.some((path) => path.endsWith('/notosanssc-preview.ttf'))).toBe(true);
  expect(requests.some((path) => path.endsWith('/notoserifsc-preview.ttf'))).toBe(true);
  expect(requests.some((path) => path.endsWith('/notosanssc-regular.ttf'))).toBe(false);
  expect(requests.some((path) => path.endsWith('/notoserifsc-regular.ttf'))).toBe(false);
  expect(requests.filter((path) => path.endsWith('/dejavusans-regular.ttf'))).toHaveLength(1);

  await options.nth(1).click();
  await expect(combobox).toHaveAttribute('data-value', 'Cambria');
  await expect(combobox).toBeFocused();
  expect(errors).toEqual([]);
});
