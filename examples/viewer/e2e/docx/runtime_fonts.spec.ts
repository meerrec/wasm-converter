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
import { downloadPdf } from '../helpers/download.js';

const CJK_FILES = ['notosanssc-regular.ttf', 'notoserifsc-regular.ttf'] as const;
const RUNTIME_FAMILIES = ['Microsoft YaHei', 'NSimSun'] as const;

/** Полный TTF, а не служебный Vite-модуль `…ttf?url`. */
function cjkAsset(url: string): (typeof CJK_FILES)[number] | null {
  if (/[?&]url(?:[=&]|$)/.test(url)) return null;
  const match = /\/(noto(?:sans|serif)sc-regular)[^/]*\.ttf(?:$|\?)/.exec(url);
  return match === null ? null : (`${match[1]}.ttf` as (typeof CJK_FILES)[number]);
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

  test('CJK-заменители грузятся только по кнопке и попадают в PDF', async ({ page, browserName }) => {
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
    await openFixture(page, 'cjk/runtime_substitutes.docx');

    const missing = page.locator('#missing-fonts');
    for (const family of RUNTIME_FAMILIES) await expect(missing).toContainText(family);
    const button = page.locator('#load-fonts');
    await expect(button).toBeEnabled();
    // Открытие только называет семейства: десятки мегабайт полных Noto CJK не
    // должны грузиться до явного действия пользователя.
    expect(cjkRequests).toEqual([]);

    const responsePromises = CJK_FILES.map((file) =>
      page.waitForResponse((response) => cjkAsset(response.url()) === file),
    );
    const before = await frameId(page);
    await button.click();
    const responses = await Promise.all(responsePromises);
    for (const response of responses) expect(response.status()).toBe(200);
    await waitForFrame(page, before);

    for (const family of RUNTIME_FAMILIES) await expect(missing).not.toContainText(family);
    // SimSun приходит из общих docDefaults и остаётся неподдержанным; `;`
    // гарантирует, что в failed-списке нет второго, уже целевого семейства.
    await expect(page.locator('#status')).toContainText('не удалось: SimSun;');
    const faceStates = await worker.evaluate(waitForRuntimeFaces, [...RUNTIME_FAMILIES]);
    expect(faceStates).toEqual({ 'Microsoft YaHei': 'loaded', NSimSun: 'loaded' });

    // PDF использует те же зарегистрированные байты: BaseFont называет настоящие
    // программы Noto, а не исходные Microsoft-семейства или Carlito fallback.
    const file = await downloadPdf(page, '#export-pdf');
    const pdf = file.bytes.toString('latin1');
    expect(pdf).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?NotoSansSC-Regular\b/);
    expect(pdf).toMatch(/\/BaseFont\s*\/(?:[A-Z]{6}\+)?NotoSerifSC-Regular\b/);

    expect(errors).toEqual([]);
  });
});
