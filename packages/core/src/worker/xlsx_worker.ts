/// <reference lib="webworker" />
// Отдельный воркер XLSX: обслуживает одну книгу и не трогает состояние DOCX.
// Общая обвязка (painter, SAB, транспорт кадра, битмапы, потоки) — в
// `worker_core`; здесь только xlsx-разбор, сборка кадра и экспорт.
import {
  set_cancel,
  stream_append,
  stream_free,
  stream_new,
  xlsx_image_bytes,
  xlsx_images,
} from '@meerrec/wasm';
import type { BuildStatsWire } from '../generated/wire.js';
import type { InMsg, RenderRequest } from '../protocol.js';
import { frameTarget, toOptions, toViewport } from './frame_args.js';
import {
  buildXlsxInto,
  buildXlsxSab,
  cellEdits,
  cellRect,
  currentRegion,
  exportPdf,
  exportPdfBook,
  hitTest,
  hyperlinkAt,
  images,
  navigateSelection,
  normalizeSelection,
  openXlsx,
  pageSelection,
  openXlsxStream,
  setCellText,
  sheetHitTest,
  xlsxFonts,
  xlsxMissingFonts,
  xlsxRegisterFont,
  xlsxRegisterFontFace,
  xlsxRelayout,
} from './wasm_typed.js';
import { registerFamilyFace } from './fonts.js';
import { post, postError, WorkerCore } from './worker_core.js';

/** Сборка кадра книги: рамка запроса разбирается в аргументы wasm-былл-функции. */
const buildInto = (out: Uint8Array, req: RenderRequest): BuildStatsWire | null => {
  const target = frameTarget('xlsx', req);
  if (target.kind !== 'xlsx') return null;
  return buildXlsxInto(out, target.sheet, target.viewport, target.options);
};

/** Сборка кадра книги прямо в слот ring'а. */
const buildSab = (
  sab: SharedArrayBuffer,
  slotCapacity: number,
  req: RenderRequest,
): BuildStatsWire | null => {
  const target = frameTarget('xlsx', req);
  if (target.kind !== 'xlsx') return null;
  return buildXlsxSab(sab, slotCapacity, target.sheet, target.viewport, target.options);
};

const core = new WorkerCore({
  format: 'xlsx',
  openBlockedReason: () => null,
  open: async (msg) => {
    const sheets = openXlsx(new Uint8Array(msg.bytes));
    const missingFonts = xlsxMissingFonts();
    return {
      type: 'opened',
      id: msg.id,
      sheets,
      ...(missingFonts.length > 0 ? { missingFonts } : {}),
    };
  },
  beginStream: (_msg, entry) => {
    // Основной wasm-модуль уже в памяти: буфер потока выделяется сразу.
    entry.streamId = stream_new();
  },
  appendStream: (streamId, bytes) => stream_append(streamId, bytes),
  freeStream: (streamId) => stream_free(streamId),
  finishStream: (streamId, id) => {
    const sheets = openXlsxStream(streamId);
    const missingFonts = xlsxMissingFonts();
    return {
      type: 'opened',
      id,
      sheets,
      ...(missingFonts.length > 0 ? { missingFonts } : {}),
    };
  },
  images: () => ({
    tag: 'xlsx',
    list: () => images(xlsx_images()),
    bytes: (id) => xlsx_image_bytes(id),
  }),
  buildInto,
  buildSab,
  release: () => {
    // Книга XLSX живёт в основном модуле до следующего `xlsx_open`: отдельного
    // закрытия у неё нет.
  },
  cancel: () => {
    set_cancel(true);
  },
});

self.onmessage = async (ev: MessageEvent<InMsg>) => {
  const msg = ev.data;
  if (await core.handle(msg)) return;
  switch (msg.type) {
    case 'hit-test': {
      try {
        const viewport = toViewport(msg.viewport);
        const cell = hitTest(msg.sheet, viewport, msg.x, msg.y);
        post({ type: 'hit', id: msg.id, cell });
      } catch {
        // Точка вне книги — не ошибка, а отсутствие ответа.
        post({ type: 'hit', id: msg.id, cell: null });
      }
      break;
    }
    case 'sheet-hit-test': {
      try {
        const hit = sheetHitTest(
          msg.sheet,
          toViewport(msg.viewport),
          toOptions(msg.config),
          msg.x,
          msg.y,
        );
        post({ type: 'sheet-hit', id: msg.id, hit });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'normalize-selection': {
      try {
        const selection = normalizeSelection(msg.sheet, msg.selection);
        post({ type: 'selection-normalized', id: msg.id, selection });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'navigate-selection': {
      try {
        const active = msg.command.startsWith('page-') && msg.viewport && msg.config
          ? pageSelection(
            msg.sheet,
            msg.active,
            toViewport(msg.viewport),
            toOptions(msg.config),
            msg.command === 'page-left' || msg.command === 'page-right',
            msg.command === 'page-up' || msg.command === 'page-left',
          )
          : navigateSelection(msg.sheet, msg.active, msg.command);
        post({ type: 'selection-navigated', id: msg.id, active });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'current-region': {
      try {
        const range = currentRegion(msg.sheet, msg.active);
        post({ type: 'current-region', id: msg.id, range });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'cell-rect': {
      try {
        const rect = cellRect(msg.sheet, msg.active);
        post({ type: 'cell-rect', id: msg.id, rect });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'hyperlink-at': {
      try {
        const viewport = toViewport(msg.viewport);
        const link = hyperlinkAt(msg.sheet, viewport, msg.x, msg.y);
        post({ type: 'hyperlink', id: msg.id, link });
      } catch {
        // Книги нет или точка описана неверно — ответ пустой, а не ошибка.
        post({ type: 'hyperlink', id: msg.id, link: null });
      }
      break;
    }
    case 'edit-cell': {
      try {
        // Правка ложится в книгу; кадр закажет интерфейс следом. Ошибка
        // (книги нет, листа нет) — ответ, а не падение воркера.
        setCellText(msg.sheet, msg.row, msg.col, msg.text);
      } catch (e) {
        postError(String(e), { code: 'internal' });
      }
      break;
    }
    case 'register-font': {
      try {
        const bytes = new Uint8Array(msg.bytes);
        const weight = msg.weight ?? 400;
        const style = msg.style ?? 'normal';
        if (weight === 400 && style === 'normal') xlsxRegisterFont(msg.family, bytes);
        else xlsxRegisterFontFace(msg.family, weight, style, bytes);
        await registerFamilyFace(msg.family, bytes, weight, style);
        post({ type: 'font-registered', id: msg.id });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'relayout': {
      try {
        post({
          type: 'xlsx-relayouted',
          id: msg.id,
          sheets: xlsxRelayout(),
          missingFonts: xlsxMissingFonts(),
        });
      } catch (e) {
        postError(String(e), { id: msg.id, code: 'internal' });
      }
      break;
    }
    case 'export-pdf': {
      const urls = core.pdfModuleUrls;
      // Снимок: за время загрузки модуля книгу могли закрыть или сменить.
      const source = core.sourceBytes;
      if (!urls) {
        postError('pdf module is not configured: init has no pdf urls', {
          id: msg.id,
          code: 'export',
        });
        break;
      }
      if (!source) {
        postError('no workbook is open', { id: msg.id, code: 'export' });
        break;
      }
      // Source, правки и шрифты — один снимок до асинхронной загрузки PDF-модуля.
      const edits = cellEdits();
      const fonts = xlsxFonts();
      try {
        // Первый клик платит за загрузку модуля; дальше он уже в памяти.
        const mod = await core.loadPdfWasm(urls);
        // Экспортёр разбирает байты заново и получает снимок правок и семейств.
        const bytes = msg.options.allSheets
          ? exportPdfBook(mod, new Uint8Array(source), msg.options, edits, fonts)
          : exportPdf(mod, new Uint8Array(source), msg.sheet, msg.options, edits, fonts);
        post({ type: 'pdf', id: msg.id, bytes }, [bytes.buffer]);
      } catch (e) {
        // Ошибка экспорта — ответ, а не падение воркера: книга остаётся открытой.
        postError(String(e), { id: msg.id, code: 'export' });
      }
      break;
    }
  }
};
