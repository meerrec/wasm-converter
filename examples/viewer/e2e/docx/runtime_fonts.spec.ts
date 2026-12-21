// Автоматическая догрузка шрифтов: документ называет гарнитуру, которой нет в
// движке, интерфейс сразу после открытия догружает её из пакета `@meerrec/fonts`
// (ADR-0061) и перераскладывает документ без нажатия кнопки.
//
// Проверяется весь путь: список недостающих семейств из ответа открытия,
// `fetch` файла, регистрация в wasm, перераскладка и обновлённый список. Вид
// глифов здесь не сверяется — это дело оракулов; важно, что семейство закрыто
// и документ остался читаемым.
//
// Генератор фикстур пишет в `docDefaults` ещё `SimSun` и `Arial`. Для `Arial`
// в пакете есть заменитель (Arimo), а для `SimSun` — нет: он остаётся в списке
// после загрузки, и это правильно — автодогрузка берёт только то, что есть.

import { expect, test } from '@playwright/test';

import { boot } from '../helpers/boot.js';
import { frameId, openFixture, pageCount, waitForFrame } from '../helpers/docx_frame.js';

test.describe('DOCX: динамические шрифты', () => {
  test('автоматически догружает недостающее семейство и перераскладывает документ', async ({ page }) => {
    const errors = await boot(page, '/docx');
    const before = await frameId(page);
    await openFixture(page, 'rtl/arabic_noto.docx');

    // Перераскладка после автодогрузки меняет кадр: ждём именно новый.
    await waitForFrame(page, before);

    const missing = page.locator('#missing-fonts');
    await expect(missing).not.toContainText('Noto Naskh Arabic');
    // `Arial` из `docDefaults` тоже закрыт — заменителем Arimo.
    await expect(missing).not.toContainText('Arial');
    await expect(page.locator('#load-fonts')).toBeDisabled();
    await expect(page.locator('#status')).toContainText('загружено: 2');

    // Документ остался читаемым: страница одна.
    expect(await pageCount(page)).toBe(1);
    expect(errors).toEqual([]);
  });

  test('семейство без заменителя остаётся в списке после автодогрузки', async ({ page }) => {
    await boot(page, '/docx');
    const before = await frameId(page);
    await openFixture(page, 'simple/one_paragraph.docx');
    await waitForFrame(page, before);

    // `Arial` из `docDefaults` закрыт Arimo автоматически; `SimSun` назван,
    // но заменителя для него нет — он остаётся названным.
    const missing = page.locator('#missing-fonts');
    await expect(missing).not.toContainText('Arial');
    await expect(missing).toContainText('SimSun');
    await expect(page.locator('#status')).toContainText('всё ещё нет: SimSun');
    await expect(page.locator('#load-fonts')).toBeDisabled();
  });

  test('после сбоя сети кнопка повторяет догрузку вручную', async ({ page }) => {
    const errors = await boot(page, '/docx');
    await page.route('**/arimo-regular.ttf', (route) => route.fulfill({ status: 503, body: 'offline' }));
    await openFixture(page, 'simple/one_paragraph.docx');

    const missing = page.locator('#missing-fonts');
    const button = page.locator('#load-fonts');
    await expect(missing).toContainText('Arial');
    await expect(page.locator('#status')).toContainText('не удалось: Arial');
    await expect(button).toBeEnabled();

    await page.unroute('**/arimo-regular.ttf');
    await button.click();

    await expect(missing).not.toContainText('Arial');
    await expect(missing).toContainText('SimSun');
    await expect(page.locator('#status')).toContainText('загружено: 1');
    await expect(button).toBeDisabled();
    expect(errors.filter((message) => !message.includes('503'))).toEqual([]);
  });
});
