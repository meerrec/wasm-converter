import { expect, test, type Page } from '@playwright/test';

import { boot } from '../helpers/boot.js';
import { openFixture } from '../helpers/docx_frame.js';

const FIXTURES = ['simple/one_paragraph.docx', 'a11y/a11y_audit.docx', 'basic/sections.docx'] as const;

async function exportPngLength(page: Page): Promise<number> {
  return page.evaluate(async () => {
    const bridge = window.docConverter;
    if (bridge?.kind !== 'docx') throw new Error('ожидался DOCX-вьюер');
    return (await bridge.viewer.exportPng()).byteLength;
  });
}

// Регрессия падения WebProcess в WebKit на GPU-контексте OffscreenCanvas
// (`desynchronized: true`): повторное открытие документов и чтение кадра через
// PNG нагружают текстуры Skia/llvmpipe сразу в двух вкладках одного контекста.
test('воркерский OffscreenCanvas переживает повторные открытия и PNG-снимки в двух вкладках', async ({ page }) => {
  const errors = await boot(page, '/docx');
  for (let round = 0; round < 8; round += 1) {
    await openFixture(page, FIXTURES[round % FIXTURES.length]!);
    expect(await exportPngLength(page)).toBeGreaterThan(100);

    const other = await page.context().newPage();
    try {
      await boot(other, '/docx');
      await openFixture(other, FIXTURES[(round + 1) % FIXTURES.length]!);
      expect(await exportPngLength(other)).toBeGreaterThan(100);
    } finally {
      await other.close();
    }
  }
  expect(errors).toEqual([]);
});
