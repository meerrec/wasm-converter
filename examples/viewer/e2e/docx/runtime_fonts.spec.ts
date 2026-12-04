// Динамическая загрузка шрифтов: документ называет гарнитуру, которой нет в
// движке, интерфейс догружает её из пакета `@meerrec/fonts` (ADR-0061) и
// перераскладывает документ.
//
// Проверяется весь путь: список недостающих семейств из ответа открытия,
// `fetch` файла, регистрация в wasm, перераскладка и обновлённый список. Вид
// глифов здесь не сверяется — это дело оракулов; важно, что семейство закрыто
// и документ остался читаемым.
//
// Генератор фикстур пишет в `docDefaults` ещё `SimSun` и `Arial`. Для `Arial`
// в пакете есть заменитель (Arimo), а для `SimSun` — нет: он остаётся в списке
// после загрузки, и это правильно — кнопка догружает только то, что есть.

import { expect, test } from '@playwright/test';

import { boot } from '../helpers/boot.js';
import { frameId, openFixture, pageCount, waitForFrame } from '../helpers/docx_frame.js';

test.describe('DOCX: динамические шрифты', () => {
  test('догружает недостающее семейство и перераскладывает документ', async ({ page }) => {
    const errors = await boot(page, '/docx');
    await openFixture(page, 'rtl/arabic_noto.docx');

    // Документ называет Noto Naskh Arabic, а в движке только Carlito.
    const missing = page.locator('#missing-fonts');
    await expect(missing).toContainText('Noto Naskh Arabic');
    const button = page.locator('#load-fonts');
    await expect(button).toBeEnabled();

    const before = await frameId(page);
    await button.click();
    // Перераскладка меняет кадр: ждём именно новый, а не тот, что был до клика.
    await waitForFrame(page, before);

    await expect(missing).not.toContainText('Noto Naskh Arabic');
    // `Arial` из `docDefaults` тоже закрыт — заменителем Arimo.
    await expect(missing).not.toContainText('Arial');
    await expect(button).toBeDisabled();
    await expect(page.locator('#status')).toContainText('загружено: 2');

    // Документ остался читаемым: страница одна.
    expect(await pageCount(page)).toBe(1);
    expect(errors).toEqual([]);
  });

  test('семейство без заменителя остаётся в списке после загрузки', async ({ page }) => {
    await boot(page, '/docx');
    await openFixture(page, 'simple/one_paragraph.docx');

    // `SimSun` из `docDefaults` назван, но заменителя для него нет; `Arial`
    // закрыт Arimo, поэтому кнопка активна.
    const missing = page.locator('#missing-fonts');
    await expect(missing).toContainText('SimSun');
    const button = page.locator('#load-fonts');
    await expect(button).toBeEnabled();

    const before = await frameId(page);
    await button.click();
    await waitForFrame(page, before);

    // Загруженное закрыто, незакрытое названо: молчание выдало бы чужую
    // вёрстку за верную.
    await expect(missing).not.toContainText('Arial');
    await expect(missing).toContainText('SimSun');
    await expect(page.locator('#status')).toContainText('всё ещё нет: SimSun');
  });
});
