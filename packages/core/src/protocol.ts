// Wire-протокол Main ↔ Worker. Конверт (`InMsg`/`OutMsg`) — источник истины
// здесь; payload'ы описаны в Rust (`crates/core/src/wire.rs`) и сгенерированы
// в `generated/wire.ts` (ADR-0028). Руками payload'ы не правятся.
import type {
  CellAddressWire,
  CellRangeWire,
  DiagnosticWire,
  HyperlinkInfoWire,
  ImageInfoWire,
  PageInfoWire,
  PaintStatsWire,
  PdfOptionsWire,
  SelectionWire,
  SheetHitWire,
  SheetInfoWire,
  SlideInfoWire,
  TextLayerWire,
  TextRunWire,
} from './generated/wire.js';

/**
 * Формат документа.
 *
 * Диспетчеризация — по воркерам: `xlsx_worker` обслуживает только `xlsx`,
 * `docx_worker` — только `docx`, `pptx_worker` — только `pptx`, `xlsb_worker`
 * — только `xlsb`, `ods_worker` — только `ods`, `odp_worker` — только `odp`,
 * `odt_worker` — только `odt`. Поле остаётся в конверте для совместимости:
 * воркер принимает свой формат, а чужой отбрасывает ошибкой с кодом `open`,
 * не переключая состояние.
 */
export type DocFormat =
  | 'xlsx'
  | 'docx'
  | 'pptx'
  | 'xlsb'
  | 'ods'
  | 'odp'
  | 'odt';

export interface Viewport { x: number; y: number; w: number; h: number; scale: number }

export interface RenderConfig {
  showGrid: boolean;
  showHeaders: boolean;
  theme: 'light' | 'dark';
  dpr: number;
  /** Выделение XLSX; другие форматы поле не передают. */
  selection?: SelectionWire;
}

export type CellAddress = CellAddressWire;
export type CellRange = CellRangeWire;
export type SheetSelection = SelectionWire;
export type XlsxSelection = SelectionWire & { sheetIndex: number };
export type SheetHit = SheetHitWire;
export type CellRect = { x: number; y: number; width: number; height: number };

export type CellRef = { kind: 'cell'; sheet: number; row: number; col: number };
export type TextPos = { kind: 'text'; page: number; offset: number };
export type HitResult = CellRef | TextPos;

/**
 * Гиперссылка под точкой. Источник — Rust `HyperlinkInfoWire`.
 *
 * `target` — адрес перехода; `display` и `tooltip` — подпись и подсказка, как
 * их объявил файл, либо `null`, если их нет.
 */
export type HyperlinkInfo = HyperlinkInfoWire;

/**
 * Позиционированный текстовый слой документа: runs и карта страниц.
 *
 * Поля приходят из Rust (`crates/core/src/wire.rs`) без пересчёта: `bbox` и
 * `lineRect` — пиксели раскладки, `readingOrder` — логический порядок.
 */
export type TextLayer = TextLayerWire;
/** Один run TextLayer — фрагмент строки с одним стилем знака. */
export type TextRun = TextRunWire;

export type PdfOptions = PdfOptionsWire & {
  /**
   * Экспортировать всю книгу одним PDF: листы идут подряд, закладка — на
   * каждый. `sheetIndex` в этом режиме не участвует — он выбирает один лист.
   */
  allSheets?: boolean;
};

/**
 * Чем кадр едет от сборщика к painter'у. Для хоста пути неразличимы: тот же
 * API, та же картинка, отличается только транспорт и, вслед за ним, скорость.
 *
 * - `sab` — ring из двух слотов в `SharedArrayBuffer`; доступен странице,
 *   отданной с COOP/COEP (`crossOriginIsolated`);
 * - `bytes` — два обычных буфера `ArrayBuffer`, которые воркер заполняет по
 *   очереди; работают всегда, в том числе в iframe без заголовков.
 */
export type FrameTransport = 'sab' | 'bytes';

/**
 * Размер слота ring по умолчанию — 1 МиБ. Столько воркер получает, если
 * `slotCapacity` не задан в опциях вьюера.
 */
export const DEFAULT_SLOT_CAPACITY = 1 << 20;

/**
 * Где рисуется кадр.
 *
 * - `auto` (по умолчанию) — воркер, если холст можно отдать ему через
 *   `transferControlToOffscreen`, иначе main-поток;
 * - `worker` — только воркер: без `transferControlToOffscreen` это ошибка
 *   инициализации, а не тихий переход на main;
 * - `main` — разбор и сборка DisplayList остаются в воркере, а painter
 *   работает на main с обычным `CanvasRenderingContext2d`.
 */
export type RenderMode = 'auto' | 'worker' | 'main';

/**
 * Метрики одного кадра painter'а. Источник — Rust `PaintStatsWire`;
 * `frameId` присваивает воркер, `buildMs` есть только у документов.
 */
export interface PaintStats extends PaintStatsWire {
  /**
   * Кадр, который просили нарисовать, не нарисован. Что именно случилось,
   * зависит от транспорта: на `sab` ring был полон и промежуточный кадр
   * пропущен, на `bytes` готового кадра не оказалось вовсе. Общее одно: этот
   * кадр хосту не показывали, следующий покажут.
   */
  dropped: boolean;
  frameId: number;
  /** Сколько заняла сборка DisplayList. Есть только у документов. */
  buildMs?: number;
}

/**
 * Лист открытой книги. Приходит из Rust: размеры — в пикселях раскладки,
 * то есть до зума.
 */
export type SheetInfo = SheetInfoWire;

/**
 * Страница открытого документа. Приходит из Rust: размеры — в пикселях
 * раскладки, то есть до зума; по ним интерфейс строит прокрутку страницы, как
 * по размерам листа.
 */
export type PageInfo = PageInfoWire;

/**
 * Слайд открытой презентации. Приходит из Rust: индекс, имя (`p:cSld name`)
 * и размеры в пикселях раскладки, то есть до зума; по ним интерфейс строит
 * навигацию по слайдам.
 */
export type SlideInfo = SlideInfoWire;

/**
 * Картинка открытого документа: id, MIME-тип и длина байтов. Байты в список
 * не входят — их забирает `xlsx_image_bytes(id)` или `docx_image_bytes(id)`,
 * чтобы не копировать разом всю media. Тем же id помечены команды `Image`
 * в кадре.
 */
export type ImageInfo = ImageInfoWire;

// ── Фаза 2: прямой протокол Main ↔ Worker ───────────────────
// Paint-путь намеренно без request/response, чтобы кадр не ждал ответа.

/**
 * Ленивый PDF-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — `export-pdf` вернёт внятную ошибку.
 */
export interface PdfModuleUrls {
  /** JS-модуль `@meerrec/wasm-pdf`: воркер импортирует его по клику. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

/**
 * Ленивый DOCX-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — открытие `.docx` вернёт внятную ошибку.
 */
export interface DocxModuleUrls {
  /** JS-модуль `@meerrec/wasm-docx`: воркер импортирует его при открытии `.docx`. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

/**
 * Ленивый PPTX-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — открытие `.pptx` вернёт внятную ошибку.
 */
export interface PptxModuleUrls {
  /** JS-модуль `@meerrec/wasm-pptx`: воркер импортирует его при открытии `.pptx`. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

/**
 * Ленивый XLSB-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — открытие `.xlsb` вернёт внятную ошибку.
 */
export interface XlsbModuleUrls {
  /** JS-модуль `@meerrec/wasm-xlsb`: воркер импортирует его при открытии `.xlsb`. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

/**
 * Ленивый ODS-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — открытие `.ods` вернёт внятную ошибку.
 */
export interface OdsModuleUrls {
  /** JS-модуль `@meerrec/wasm-ods`: воркер импортирует его при открытии `.ods`. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

/**
 * Ленивый ODP-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — открытие `.odp` вернёт внятную ошибку.
 */
export interface OdpModuleUrls {
  /** JS-модуль `@meerrec/wasm-odp`: воркер импортирует его при открытии `.odp`. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

/**
 * Ленивый ODT-модуль: URL его JS-модуля и wasm-бинаря.
 *
 * Оба приходят с main-потока: воркер собран бандлом, и относительный путь из
 * него ничего не значит. Не задан — открытие `.odt` вернёт внятную ошибку.
 */
export interface OdtModuleUrls {
  /** JS-модуль `@meerrec/wasm-odt`: воркер импортирует его при открытии `.odt`. */
  module: string;
  /** Бинарь для `init()`; без него wasm-bindgen ищет его рядом с модулем. */
  binary?: string | undefined;
}

export interface InitMsg {
  type: 'init';
  /**
   * Холст для воркер-пути. В main-режиме не передаётся: painter рисует на
   * main, а воркеру холст не нужен вовсе.
   */
  canvas?: OffscreenCanvas;
  /**
   * Где рисовать. Без значения — `worker`: так вёл себя протокол до
   * появления main-режима.
   */
  backend?: 'worker' | 'main';
  /** Без значения wasm-bindgen резолвит .wasm относительно своего модуля. */
  wasmUrl?: string | undefined;
  /** Где лежит PDF-модуль. Не задан — экспорт ответит ошибкой. */
  pdf?: PdfModuleUrls | undefined;
  /** Где лежит DOCX-модуль. Не задан — открыть документ не получится. */
  docx?: DocxModuleUrls | undefined;
  /** Где лежит PPTX-модуль. Не задан — открыть презентацию не получится. */
  pptx?: PptxModuleUrls | undefined;
  /**
   * Где лежит PPTX-PDF-модуль. Не задан — экспорт презентации в PDF ответит
   * внятной ошибкой. Просмотрщик и экспортёр PPTX разнесены по модулям, как у
   * DOCX (ADR-0033).
   */
  pptxPdf?: PdfModuleUrls | undefined;
  /** Где лежит XLSB-модуль. Не задан — открыть книгу не получится. */
  xlsb?: XlsbModuleUrls | undefined;
  /** Где лежит ODS-модуль. Не задан — открыть книгу не получится. */
  ods?: OdsModuleUrls | undefined;
  /** Где лежит ODP-модуль. Не задан — открыть презентацию не получится. */
  odp?: OdpModuleUrls | undefined;
  /** Где лежит ODT-модуль. Не задан — открыть документ не получится. */
  odt?: OdtModuleUrls | undefined;
  slotCapacity: number;
  /**
   * Транспорт кадра. `auto` (по умолчанию) — `sab`, если `SharedArrayBuffer`
   * доступен, иначе `bytes`; `sab` требует cross-origin isolation и падает
   * внятной ошибкой, если её нет. Задавать явно стоит только ради отладки и
   * тестов: оба пути first-class.
   */
  transport?: 'auto' | FrameTransport | undefined;
}

export interface ResizeMsg { type: 'resize'; cssW: number; cssH: number; dpr: number }
export interface BitmapMsg { type: 'bitmap'; id: number; bitmap: ImageBitmap }
export interface DropBitmapMsg { type: 'drop-bitmap'; id: number }

/**
 * Снять в main-режиме все картинки прежнего документа. Воркер шлёт его при
 * открытии нового документа и при закрытии: набор id меняется целиком, а
 * поштучные `drop-bitmap` на каждый id были бы лишним трафиком.
 */
export interface ClearBitmapsMsg { type: 'clear-bitmaps' }

/**
 * Готовый кадр для main-режима. Байты DisplayList едут переводом владения;
 * main рисует их тем же Rust-painter'ом и возвращает буфер сообщением
 * `frame-ack`, чтобы воркеру было куда собирать следующий кадр.
 *
 * `cmds`/`buildMs` — статистика сборки, `dropped` — были ли пропущены
 * запросы на кадр, пока оба буфера находились в полёте.
 */
export interface FrameMsg {
  type: 'frame';
  frameId: number;
  /**
   * Слот релея, из которого взят буфер. Идентичность самого `ArrayBuffer`
   * через `postMessage` не переживает: на другом конце это новый объект, и
   * воркер узнаёт свой буфер только по номеру слота.
   */
  slot: number;
  /** Буфер DisplayList; `len` — сколько байт в нём занято. */
  bytes: ArrayBuffer;
  len: number;
  cmds: number;
  buildMs: number;
  dropped: boolean;
}

/**
 * Буфер кадра вернулся на main-потоке после отрисовки (или сразу, если кадр
 * вытеснен более свежим). Перевод владения — чтобы воркер не аллоцировал
 * буфер заново на каждый кадр.
 */
export interface FrameAckMsg {
  type: 'frame-ack';
  /** Слот, к которому относится `buffer`; см. `FrameMsg.slot`. */
  slot: number;
  buffer: ArrayBuffer;
}

/**
 * Полезная нагрузка `render`.
 *
 * Единицы намеренно разные, и это важно: `viewport.x/y` — в пикселях раскладки
 * (то есть до зума), а `w/h` — в физических пикселях canvas. `scale` связывает
 * их: он равен зуму, умноженному на плотность пикселей экрана.
 *
 * От чего отсчитывается `viewport.y`, зависит от документа: у книги — от верха
 * листа, у DOCX — от ВЕРХА СТОПКИ страниц: кадр документа несёт сразу все
 * страницы, пересекающие окно, а не одну текущую.
 */
export interface RenderRequest {
  /** Лист книги — поле кадра XLSX. */
  sheet?: number;
  /**
   * Слайд презентации — поле кадра PPTX; у XLSX/DOCX не читается. Кадр
   * презентации несёт один слайд целиком, а не стопку.
   */
  slide?: number;
  /**
   * Зазор между страницами стопки в пикселях раскладки — поле кадра DOCX; у
   * XLSX не читается. Зазор тот же, что в разметке просмотрщика: по нему Rust
   * ставит страницы друг под другом, и разойдись эти два зазора — кадр поехал
   * бы относительно прокрутки.
   */
  gap?: number;
  viewport: Viewport;
  config: RenderConfig;
}

/**
 * Открыть книгу или документ. Байты передаются переводом владения.
 *
 * `id` обязателен, хотя ответ на открытие и так один на запрос: ошибка
 * приходит общим тегом `error`, и без `id` main не отличил бы, какому из
 * параллельных открытий она адресована. Ответ `opened`/`docx-opened`/
 * `pptx-opened` несёт тот же `id` — по нему просмотрщик находит свой
 * ожидающий промис.
 *
 * `format` обязан совпадать с форматом воркера: диспетчеризация теперь
 * по-воркерная, и чужой формат воркер отбрасывает ошибкой `open`, не трогая
 * открытый документ. Поле остаётся в конверте для совместимости с
 * просмотрщиками, которые всегда присылают свой формат.
 */
export interface OpenMsg { type: 'open'; id: number; format: DocFormat; bytes: ArrayBuffer }

/**
 * Начать стримовое открытие (ADR-0031): воркер заводит буфер чанков под этим
 * id и грузит форматный модуль, как при обычном `open`. `totalSize` —
 * подсказка для прогресса (`onProgress`), необязателен.
 *
 * `format` — как у `open`: воркер принимает только свой формат, чужой
 * отбрасывает ошибкой `open`.
 */
export interface OpenStreamMsg {
  type: 'open-stream';
  id: number;
  format: DocFormat;
  totalSize?: number;
}

/** Очередной чанк стрима: перевод владения, копии нет. */
export interface AppendMsg { type: 'append'; id: number; bytes: ArrayBuffer }

/**
 * Конец стрима: парсить накопленный буфер и отвечать как на `open`
 * (`opened`/`docx-opened`/`pptx-opened`). `aborted` — читатель оборвал поток
 * до конца (ошибка чтения или отмена): воркер отвечает ошибкой «stream
 * aborted».
 */
export interface EndStreamMsg { type: 'end-stream'; id: number; aborted?: boolean }
export interface CloseMsg { type: 'close' }

/**
 * Отменить запрос (ADR-0032): воркер ставит кооперативный флаг отмены, и
 * ближайшая точка проверки (блок раскладки DOCX, полоса кадра XLSX) завершит
 * операцию ошибкой `cancelled`. Адресный — отменяется один запрос по `id`,
 * остальные продолжают работать.
 */
export interface CancelMsg { type: 'cancel'; id: number }
export interface RenderMsg { type: 'render'; req?: RenderRequest }

/** Ячейка под точкой: координаты — физические пиксели холста. */
export interface HitTestMsg {
  type: 'hit-test';
  id: number;
  sheet: number;
  x: number;
  y: number;
  viewport: Viewport;
  config: RenderConfig;
}
/** Расширенный hit-test интерактивного листа. */
export interface SheetHitTestMsg {
  type: 'sheet-hit-test';
  id: number;
  sheet: number;
  x: number;
  y: number;
  viewport: Viewport;
  config: RenderConfig;
}
/** Нормализация выделения по объединённым ячейкам. */
export interface NormalizeSelectionMsg {
  type: 'normalize-selection';
  id: number;
  sheet: number;
  selection: SheetSelection;
}
/** Модельно-зависимая клавиатурная навигация. */
export interface NavigateSelectionMsg {
  type: 'navigate-selection';
  id: number;
  sheet: number;
  active: CellAddress;
  command: string;
  /** Размер окна для PageUp/PageDown; у остальных команд полей нет. */
  viewport?: Viewport;
  config?: RenderConfig;
}
/** Область данных вокруг активной ячейки для Ctrl+A. */
export interface CurrentRegionMsg {
  type: 'current-region';
  id: number;
  sheet: number;
  active: CellAddress;
}
/** Границы ячейки или объединения в пикселях раскладки. */
export interface CellRectMsg {
  type: 'cell-rect';
  id: number;
  sheet: number;
  active: CellAddress;
}

export interface ExportPngMsg { type: 'export-png'; id: number }

/**
 * Экспорт листа в PDF. Считается в воркере: там же лежит разобранная книга.
 * `sheet` — из тех же единиц, что у `render`, то есть индекс в книге.
 */
export interface ExportPdfMsg {
  type: 'export-pdf';
  id: number;
  sheet: number;
  options: PdfOptions;
}

/** Формат текстовой выгрузки DOCX/PPTX: какую из трёх функций модуля звать. */
export type TextExportFormat = 'markdown' | 'html' | 'text';

/**
 * Экспорт открытого документа DOCX в PDF. Считается в ленивом PDF-модуле: он
 * разбирает документ сам, а байты получает те же, что пришли при открытии.
 *
 * Страницы DOCX — это страницы раскладки, поэтому `pageSize`, `orientation`,
 * `margins`, `scale` и `sheetIndex` не читаются: размер, поля и ориентация
 * берутся из `w:sectPr` документа.
 */
export interface ExportDocxPdfMsg {
  type: 'export-docx-pdf';
  id: number;
  options: PdfOptions;
}

/**
 * Экспорт открытого документа DOCX в текст: markdown, HTML или обычный текст.
 * Считается в ленивом DOCX-модуле, который воркер загрузил ещё при открытии
 * документа.
 */
export interface ExportDocxTextMsg {
  type: 'export-docx-text';
  id: number;
  format: TextExportFormat;
}

/**
 * TextLayer одной страницы открытого DOCX. Воркер не пересобирает документ:
 * слой берётся из готовой раскладки, посчитанной при открытии.
 */
export interface TextLayerMsg {
  type: 'text-layer';
  id: number;
  /** 0-based номер страницы. */
  page: number;
}

/** TextLayer всего документа — для семантического дерева и Ctrl+A. */
export interface TextLayerAllMsg {
  type: 'text-layer-all';
  id: number;
}

/**
 * Экспорт открытой презентации PPTX в PDF. Считается в ленивом PDF-модуле: он
 * разбирает презентацию сам, а байты получает те же, что пришли при открытии.
 *
 * Страницы PPTX — это слайды, поэтому `pageSize`, `orientation`, `margins`,
 * `scale` и `sheetIndex` не читаются: размер страницы берётся из `p:sldSz`.
 */
export interface ExportPptxPdfMsg {
  type: 'export-pptx-pdf';
  id: number;
  options: PdfOptions;
}

/**
 * Экспорт открытой презентации PPTX в текст: markdown, HTML или обычный текст —
 * конспект из текстовых рамок слайдов. Считается в ленивом PPTX-модуле,
 * который воркер загрузил ещё при открытии презентации.
 */
export interface ExportPptxTextMsg {
  type: 'export-pptx-text';
  id: number;
  format: TextExportFormat;
}

/** Гиперссылка под точкой: те же единицы, что у `hit-test`. */
export interface HyperlinkAtMsg {
  type: 'hyperlink-at';
  id: number;
  sheet: number;
  x: number;
  y: number;
  viewport: Viewport;
  config: RenderConfig;
}

/**
 * Заменить текст ячейки книги сырым вводом. Правка живёт до следующего
 * открытия, видна в кадре и попадает в PDF-экспорт. Ответа нет: интерфейс
 * перерисовывает кадр сам, сразу после отправки.
 */
export interface EditCellMsg {
  type: 'edit-cell';
  sheet: number;
  row: number;
  col: number;
  text: string;
}

/**
 * Заменить текст run'а документа DOCX сырым вводом. Адрес `(paragraph, run)` —
 * модельный: его несёт текстовый слой (`TextRun.paragraphIndex`/`runIndex`).
 * Воркер перераскладывает документ и отвечает `docx-edited` новыми размерами
 * страниц; правка живёт до следующего открытия и попадает в PDF-экспорт.
 */
export interface EditDocxMsg {
  type: 'edit-docx';
  id: number;
  paragraph: number;
  run: number;
  text: string;
}

/**
 * Зарегистрировать шрифт под именем семейства из `w:rFonts` или XLSX font name.
 * Байты — TTF/OTF, приходят переводом владения. Без `weight`/`style` — regular
 * 400, как до появления лиц. Ответ — `font-registered`;
 * раскладку пересчитывает отдельный `relayout`, чтобы несколько шрифтов можно
 * было загрузить подряд и перераскладывать один раз.
 */
export interface RegisterFontMsg {
  type: 'register-font';
  id: number;
  family: string;
  /** Вес лица: 400 (по умолчанию) или 700. */
  weight?: 400 | 700;
  /** Начертание лица: `normal` (по умолчанию) или `italic`. */
  style?: 'normal' | 'italic';
  bytes: ArrayBuffer;
}

/**
 * Перераскладывать открытый документ/книгу текущим набором шрифтов. Ответ —
 * `docx-relayouted` или `xlsx-relayouted` с новыми размерами и обновлённым
 * списком недостающих семейств.
 */
export interface RelayoutMsg {
  type: 'relayout';
  id: number;
}

export type InMsg =
  | InitMsg
  | ResizeMsg
  | BitmapMsg
  | DropBitmapMsg
  | FrameAckMsg
  | OpenMsg
  | OpenStreamMsg
  | AppendMsg
  | EndStreamMsg
  | CloseMsg
  | CancelMsg
  | RenderMsg
  | HitTestMsg
  | SheetHitTestMsg
  | NormalizeSelectionMsg
  | NavigateSelectionMsg
  | CurrentRegionMsg
  | CellRectMsg
  | HyperlinkAtMsg
  | EditCellMsg
  | EditDocxMsg
  | RegisterFontMsg
  | RelayoutMsg
  | ExportPngMsg
  | ExportPdfMsg
  | ExportDocxPdfMsg
  | ExportDocxTextMsg
  | TextLayerMsg
  | TextLayerAllMsg
  | ExportPptxPdfMsg
  | ExportPptxTextMsg;

/**
 * Воркер инициализирован. `sab` в сообщении нет намеренно: ring живёт в
 * воркере, main им не пользуется, а готовность воркера и наличие
 * `SharedArrayBuffer` — независимые факты (без COOP/COEP второго просто нет).
 */
export interface ReadyMsg {
  type: 'ready';
  /** Где рисуется кадр: в воркере или на main. */
  backend: 'worker' | 'main';
  /** Каким путём поедут кадры. У main-режима всегда `bytes`. */
  transport: FrameTransport;
  /** Размер одного слота: у `sab` — слота ring'а, у `bytes` — буфера. */
  slotCapacity: number;
  /** Сколько байт отдано под транспорт кадров — у обоих путей поровну. */
  totalBytes: number;
  /** Cross-origin isolation страницы: без неё `SharedArrayBuffer` недоступен. */
  crossOriginIsolated: boolean;
}

/** `ReadyMsg` без тега: то, что просмотрщик знает о воркере после `init`. */
export type ReadyInfo = Omit<ReadyMsg, 'type'>;
export interface TickMsg { type: 'tick'; stats: PaintStats }
/**
 * Книга разобрана: листы и их размеры. `id` — id запроса `open`: по нему
 * просмотрщик разрешает именно свой промис, а не все ожидающие открытия.
 */
export interface OpenedMsg {
  type: 'opened';
  id: number;
  sheets: SheetInfo[];
  /** Семейства книги, которых нет в per-open реестре; старый worker может не слать поле. */
  missingFonts?: string[];
}
/**
 * Документ разложен: размеры страниц.
 *
 * Тег свой, а не `opened` с другим полем: сообщения с общим `type` в union не
 * сужаются, и ветка `opened` на main-стороне потеряла бы `sheets`.
 */
export interface DocxOpenedMsg {
  type: 'docx-opened';
  id: number;
  pages: PageInfo[];
  /**
   * Семейства, которые документ называет, а движок не знает: их можно
   * загрузить и зарегистрировать (`register-font`), затем перераскладывать.
   * Поле необязательное — старый воркер его не шлёт, и вьюер считает список
   * пустым.
   */
  missingFonts?: string[];
}
/**
 * Презентация разложена: слайды с именами и размерами.
 *
 * Тег свой, а не `docx-opened` с другим полем: сообщения с общим `type` в
 * union не сужаются, и ветка на main-стороне потеряла бы `slides`.
 */
export interface PptxOpenedMsg { type: 'pptx-opened'; id: number; slides: SlideInfo[] }
/**
 * Правка run'а применена: документ перераскладыван, и страницы могли
 * измениться — размеры отдаются целиком, чтобы вьюер перестроил стопку.
 */
export interface DocxEditedMsg { type: 'docx-edited'; id: number; pages: PageInfo[] }
/** Шрифт принят реестром; раскладка ещё старая — её обновит `relayout`. */
export interface FontRegisteredMsg { type: 'font-registered'; id: number }
/**
 * Документ перераскладыван после регистрации шрифтов: размеры страниц и
 * обновлённый список недостающих семейств.
 */
export interface DocxRelayoutedMsg {
  type: 'docx-relayouted';
  id: number;
  pages: PageInfo[];
  missingFonts: string[];
}
/** Книга обновлена после регистрации шрифта без повторного open и сброса selection. */
export interface XlsxRelayoutedMsg {
  type: 'xlsx-relayouted';
  id: number;
  sheets: SheetInfo[];
  missingFonts: string[];
}
/** Ответ на `hit-test`: строка и столбец либо ничего, если точка мимо. */
export interface HitMsg { type: 'hit'; id: number; cell: [number, number] | null }
export interface SheetHitResultMsg { type: 'sheet-hit'; id: number; hit: SheetHit }
export interface SelectionNormalizedMsg {
  type: 'selection-normalized';
  id: number;
  selection: SheetSelection;
}
export interface SelectionNavigatedMsg {
  type: 'selection-navigated';
  id: number;
  active: CellAddress;
}
export interface CurrentRegionResultMsg {
  type: 'current-region';
  id: number;
  range: CellRange | null;
}
export interface CellRectResultMsg { type: 'cell-rect'; id: number; rect: CellRect }
/** Ответ на `hyperlink-at`: ссылка под точкой либо ничего. */
export interface HyperlinkMsg { type: 'hyperlink'; id: number; link: HyperlinkInfo | null }
export interface PngMsg { type: 'png'; id: number; bytes: Uint8Array }
/**
 * Готовый PDF. Байты передаются переводом владения — копии нет.
 *
 * Тег общий у XLSX- и DOCX-путей: тело совпадает, а воркеры у просмотрщиков
 * свои, так что сужать нечего.
 */
export interface PdfMsg { type: 'pdf'; id: number; bytes: Uint8Array }
/** Текстовая выгрузка документа в том формате, что запросил клиент. */
export interface DocxTextMsg { type: 'docx-text'; id: number; text: string }
/** TextLayer, собранный по открытому документу. */
export interface TextLayerResultMsg { type: 'text-layer'; id: number; layer: TextLayer }
/** Текстовая выгрузка презентации в том формате, что запросил клиент. */
export interface PptxTextMsg { type: 'pptx-text'; id: number; text: string }
/**
 * Стадия, на которой воркер потерпел неудачу. Код отличает сбой инициализации,
 * после которого воркер бесполезен, от ошибки одного запроса, после которой
 * остальные запросы продолжают работать.
 */
export type WorkerErrorCode = 'init' | 'open' | 'export' | 'cancelled' | 'internal';

/**
 * Ошибка воркера.
 *
 * `id` — запрос, который её вызвал: по нему просмотрщик отклоняет только свой
 * промис, не трогая параллельные. Ошибки без `id` — сбой воркера целиком
 * (инициализация, повторный `init`): ответа не будет ни на один запрос, и
 * просмотрщик отклоняет все ожидающие.
 */
export interface WorkerErrorMsg {
  type: 'error';
  message: string;
  /** id запроса, если ошибка адресная. */
  id?: number;
  /**
   * Стадия сбоя: `init` — воркер не поднялся, `open`/`export` — один запрос,
   * `internal` — нарушение протокола (например, повторный `init`).
   */
  code?: WorkerErrorCode;
  /**
   * Структурная диагностика: код, слой и признак повтора. `message`/`code`
   * остаются для совместимости; если поля нет, просмотрщик соберёт диагностику
   * из них.
   */
  diagnostic?: DiagnosticWire;
}

export type OutMsg =
  | ReadyMsg
  | TickMsg
  | BitmapMsg
  | DropBitmapMsg
  | ClearBitmapsMsg
  | FrameMsg
  | PngMsg
  | PdfMsg
  | OpenedMsg
  | DocxOpenedMsg
  | PptxOpenedMsg
  | DocxEditedMsg
  | FontRegisteredMsg
  | DocxRelayoutedMsg
  | XlsxRelayoutedMsg
  | HitMsg
  | SheetHitResultMsg
  | SelectionNormalizedMsg
  | SelectionNavigatedMsg
  | CurrentRegionResultMsg
  | CellRectResultMsg
  | HyperlinkMsg
  | DocxTextMsg
  | TextLayerResultMsg
  | PptxTextMsg
  | WorkerErrorMsg;
