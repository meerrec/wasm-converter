import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type DragEvent as ReactDragEvent,
  type RefObject,
} from 'react';
import {
  createXlsxViewer,
  loadFontsForDocument,
  type PdfOptions,
  type SheetInfo,
  type XlsxSelection,
  type XlsxViewerHandle,
} from '@meerrec/core';
import { clearViewer, publishViewer } from '../../lib/bridge.js';
import { cacheStats, fileDocumentKey, getDocument, putDocument } from '../../lib/doc_cache.js';
import { downloadBlob } from '../../lib/download.js';
import { fetchFixture, listFixtures } from '../../lib/fixtures.js';
import { fontUrl, hasFont } from '../../lib/font_assets.js';
import { useEditor } from '../../lib/use_editor.js';
import { useViewer } from '../../lib/use_viewer.js';
import {
  releaseAllWasmUrls,
  releasePdfWasmUrls,
  resolvePdfWasm,
  warmPdfWasmCache,
  xlsxWorkerUrl,
} from '../../lib/viewer_urls.js';
import type { EditorArgs, EditorResult } from '../../editor/types.js';

/**
 * Логика страницы XLSX: вьюер книги и всё, что страница о нём знает.
 *
 * Вьюер императивный — он живёт в воркере и рисует холст сам, — поэтому поток
 * данных здесь односторонний. Команды уходят ему из обработчиков (открыть,
 * показать лист, зум, экспорт), настройки вида — эффектом, а обратно приходит
 * только то, что страница показала сама: результат `open` и подписи.
 * Состояния из кадров не заводится: метрики пишет `FrameMeters` мимо React, а
 * `setState` на каждом кадре перерисовывал бы страницу десятки раз в секунду.
 *
 * Тексты строки состояния — часть контракта сквозных тестов, поэтому собраны
 * здесь целиком, а не по месту вызова: так их видно рядом друг с другом.
 */

/** Имена колонок как в Excel: 0 → A, 26 → AA. */
function columnName(col: number): string {
  let name = '';
  let n = col + 1;
  while (n > 0) {
    const rem = (n - 1) % 26;
    name = String.fromCharCode(65 + rem) + name;
    n = Math.floor((n - 1) / 26);
  }
  return name;
}

/** Подпись Name Box: активный диапазон и число дополнительных. */
function selectionLabel(selection: XlsxSelection): string {
  const range = selection.ranges[selection.ranges.length - 1];
  const cell = `${columnName(selection.active.col)}${selection.active.row + 1}`;
  if (!range) return cell;
  const first = `${columnName(range.start.col)}${range.start.row + 1}`;
  const last = `${columnName(range.end.col)}${range.end.row + 1}`;
  const primary = first === last ? first : `${first}:${last}`;
  return selection.ranges.length > 1 ? `${primary}; ещё ${selection.ranges.length - 1}` : primary;
}

/** Текст ошибки: у исключений он есть, у остальных значений — их запись строкой. */
function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Только семейства, для которых `@meerrec/fonts` действительно имеет файл. */
function loadable(families: readonly string[]): string[] {
  return families.filter(hasFont);
}

/**
 * Имя файла для скачивания: подпись книги без последнего расширения плюс
 * `suffix`. Без подписи — запасное `sheet<suffix>.pdf`.
 *
 * От `exportFileName` из `lib/download.ts` отличается тем, что не срезает
 * каталог: имена XLSX-фикстур плоские (`content-table.xlsx` без категории),
 * а имя перетащенного файла каталога не несёт вовсе.
 */
function pdfFileName(label: string, suffix: string): string {
  const trimmed = label.trim();
  if (!trimmed) return `sheet${suffix}.pdf`;
  // Расширение у выбранного файла может быть любым, поэтому срезается последнее.
  const base = trimmed.replace(/\.[^.]*$/, '');
  return `${base || trimmed}${suffix}.pdf`;
}

/** Что страница берёт у хука: состояние окна и обработчики его элементов. */
export interface XlsxPageApi {
  /** Ручка вьюера — её получает `FrameMeters`; подписок страница не держит. */
  viewer: XlsxViewerHandle | null;
  /** Хост вьюера: на `<main id="viewer">`, всегда пустой. */
  hostRef: RefObject<HTMLElement | null>;
  /** Name Box: адрес активной ячейки или диапазона. */
  cellRef: RefObject<HTMLInputElement | null>;
  /** Переход к адресу, введённому в Name Box. */
  onCellReference: (reference: string) => void;
  /** Перетаскивание книги в окно — рамка на хосте. */
  onDragOver: (event: ReactDragEvent<HTMLElement>) => void;
  onDragLeave: (event: ReactDragEvent<HTMLElement>) => void;
  onDrop: (event: ReactDragEvent<HTMLElement>) => void;
  /** Активная вкладка ленты. */
  tab: string;
  onTabSelect: (id: string) => void;
  /** Строка состояния: отказ вьюера перекрывает всё, что страница писала до него. */
  status: string;
  /** Вьюер не поднялся — нажимать нечего. */
  controlsDisabled: boolean;
  /** Подпись открытого документа (для титульной строки); `null` — ничего не открыто. */
  documentName: string;
  /** Текст индикатора кэша: «кэш: N» с числом документов или «кэш: —». */
  cacheLabel: string;
  onFileChange: (event: ChangeEvent<HTMLInputElement>) => void;
  fixtures: string[];
  fixture: string;
  onFixtureChange: (name: string) => void;
  sheets: SheetInfo[];
  sheetIndex: number;
  onSheetChange: (value: string) => void;
  /** Листов нет — выбирать нечего. */
  sheetDisabled: boolean;
  /** Множитель зума строкой: разметка ленты показывает по нему проценты. */
  zoom: string;
  onZoomChange: (value: string) => void;
  showGrid: boolean;
  showHeaders: boolean;
  onShowGrid: (checked: boolean) => void;
  onShowHeaders: (checked: boolean) => void;
  /**
   * Правка активной ячейки: текст из поля `#edit-cell` (Enter в нём).
   * Цель — активная ячейка текущего выделения.
   */
  onEditCell: (text: string) => void;
  /** Листов нет или вьюер не поднялся — править нечего. */
  editDisabled: boolean;
  /**
   * PDF: уместить все столбцы по ширине страницы (`fitToWidth: 1`).
   *
   * Не `fitToPage`: тот жмёт лист ещё и по высоте (1×1), и длинная таблица
   * уезжает на одну страницу нечитаемым мелким шрифтом вместо переноса строк.
   */
  fitToWidth: boolean;
  onFitToWidth: (checked: boolean) => void;
  /** PDF собирается: кнопки гасятся, пока файл не готов. */
  exporting: boolean;
  /** Текст индикатора занятости; `null` — окно свободно. */
  busyLabel: string | null;
  exportDisabled: boolean;
  onExportSheet: () => void;
  onExportBook: () => void;
  /** Runtime-шрифты: auto-load после open, кнопка — ручной retry после ошибки. */
  missingFonts: string[];
  loadableFonts: string[];
  fontsBusy: boolean;
  onLoadFonts: () => void;
  /** Команда OOXML-редактора; изменившиеся байты возвращаются ленте как есть. */
  runCommand: (command: string, args?: EditorArgs) => Promise<EditorResult>;
  undo: () => Promise<void>;
  redo: () => Promise<void>;
  save: () => Promise<void>;
  copyCell: () => Promise<void>;
  cutCell: () => Promise<void>;
  pasteCell: () => Promise<void>;
  copyFormat: () => Promise<void>;
  pasteFormat: () => Promise<void>;
  /** Сообщение в строку состояния: результат команды, а не только отказ. */
  report: (message: string) => void;
  canUndo: boolean;
  canRedo: boolean;
}

/** Хук страницы «ДваИксель»: вьюер книги и управление им. */
export function useXlsxPage(): XlsxPageApi {
  const [tab, setTab] = useState('home');
  const [status, setStatus] = useState('файл не открыт');
  const [fixtures, setFixtures] = useState<string[]>([]);
  const [fixture, setFixture] = useState('');
  /** Подпись открытой книги; `null` — открывать было нечего, экспорт недоступен. */
  const [label, setLabel] = useState<string | null>(null);
  const [sheets, setSheets] = useState<SheetInfo[]>([]);
  const [sheetIndex, setSheetIndex] = useState(0);
  const [zoom, setZoom] = useState('1');
  const [showGrid, setShowGrid] = useState(true);
  const [showHeaders, setShowHeaders] = useState(true);
  const [fitToWidth, setFitToWidth] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [loading, setLoading] = useState(false);
  const [missingFonts, setMissingFonts] = useState<string[]>([]);
  const [fontsBusy, setFontsBusy] = useState(false);
  const fontGenerationRef = useRef(0);
  const fontAbortRef = useRef<AbortController | null>(null);
  const fontRunRef = useRef<Promise<void> | null>(null);

  const cellRef = useRef<HTMLInputElement | null>(null);
  /** Активная ячейка `(строка, столбец)`, 0-based — цель правки `#edit-cell`. */
  const currentCellRef = useRef<[number, number] | null>(null);

  // Редактор — синглтон на страницу: он держит разобранный пакет книги и
  // историю правок, пока страница жива.
  const editor = useEditor();

  const { hostRef, viewer, error } = useViewer(
    async (host) =>
      createXlsxViewer(host, {
        workerUrl: xlsxWorkerUrl,
        // Резолвер только читает кэш: за прогретые байты отдаётся blob-URL, а
        // при промахе воркер пойдёт по сети сам — при первом экспорте, как и
        // раньше.
        pdfWasm: await resolvePdfWasm(),
        // Минимальная a11y-обвязка для axe: `?a11y=1` скрывает canvas от
        // скринридеров и помечает область как документ.
        ...(new URLSearchParams(window.location.search).has('a11y') ? { a11y: true } : {}),
      }),
    (handle) => {
      handle.onSelectionChange((selection) => {
        currentCellRef.current = [selection.active.row, selection.active.col];
        if (cellRef.current) cellRef.current.value = selectionLabel(selection);
      });
      publishViewer({ kind: 'xlsx', viewer: handle });
    },
  );

  /** Индикатор кэша: число документов в хранилище; `—` — хранилища нет. */
  const [cacheLabel, setCacheLabel] = useState('кэш: —');
  const refreshCache = useCallback(async () => {
    const stats = await cacheStats();
    setCacheLabel(stats === null ? 'кэш: —' : `кэш: ${stats.docs}`);
  }, []);

  // Мерки читаются и на входе на страницу — хранилище живёт дольше вкладки, и
  // в нём уже может что-то лежать от прошлого раза.
  useEffect(() => {
    void refreshCache();
  }, [refreshCache]);

  // Уходя со страницы, отдаём blob-URL-ы: воркер к этому времени уничтожен, и
  // никто, кроме набора в модуле URL-ов, на них не ссылается.
  useEffect(() => releaseAllWasmUrls, []);

  useEffect(() => () => {
    fontGenerationRef.current += 1;
    fontAbortRef.current?.abort();
    fontAbortRef.current = null;
    fontRunRef.current = null;
  }, []);

  // Список фикстур — удобство разработки: без него книгу выбирают и перетаскивают.
  useEffect(() => {
    let alive = true;
    void listFixtures('xlsx').then((names) => {
      if (alive) setFixtures(names);
    });
    return () => {
      alive = false;
    };
  }, []);

  // Сетка и заголовки: состояние держит страница, а до вьюера оно доезжает
  // эффектом. В обработчике его применять нечем — ручки вьюера там ещё нет.
  useEffect(() => {
    viewer?.setView({ showGrid, showHeaders });
  }, [viewer, showGrid, showHeaders]);

  // Мост сквозных тестов живёт ровно столько, сколько страница: иначе после
  // перехода на другую страницу тест увидел бы мёртвый вьюер.
  useEffect(() => clearViewer, []);

  /** Auto после open, ручной retry делит текущий Promise; stale callbacks молчат. */
  const startFontLoad = useCallback((active: XlsxViewerHandle, restart: boolean): void => {
    if (!restart && fontRunRef.current !== null) return;
    const wanted = loadable(active.missingFonts);
    if (!restart && wanted.length === 0) return;

    const generation = fontGenerationRef.current + 1;
    fontGenerationRef.current = generation;
    fontAbortRef.current?.abort();
    fontAbortRef.current = null;
    fontRunRef.current = null;
    if (wanted.length === 0) {
      setFontsBusy(false);
      return;
    }

    const controller = new AbortController();
    fontAbortRef.current = controller;
    setFontsBusy(true);
    if (!restart) setStatus(`загружаю шрифты: ${wanted.join(', ')}…`);
    let run: Promise<void>;
    const isCurrent = (): boolean =>
      fontGenerationRef.current === generation && fontRunRef.current === run;

    run = loadFontsForDocument(active, fontUrl, { signal: controller.signal })
      .then((result) => {
        if (!isCurrent()) return;
        setMissingFonts([...active.missingFonts]);
        setSheets([...active.sheets]);
        const parts = [`загружено: ${result.loaded.length}`];
        if (result.failed.length > 0) parts.push(`не удалось: ${result.failed.join(', ')}`);
        if (result.missing.length > 0) parts.push(`всё ещё нет: ${result.missing.join(', ')}`);
        if (!restart || loadable(result.failed).length > 0) {
          setStatus(`шрифты — ${parts.join('; ')}`);
        }
      })
      .catch((e: unknown) => {
        const aborted = controller.signal.aborted || (e instanceof Error && e.name === 'AbortError');
        if (!isCurrent() || aborted) return;
        setMissingFonts([...active.missingFonts]);
        setSheets([...active.sheets]);
        setStatus(`шрифты не загрузились: ${messageOf(e)}`);
      })
      .finally(() => {
        if (!isCurrent()) return;
        fontRunRef.current = null;
        if (fontAbortRef.current === controller) fontAbortRef.current = null;
        setFontsBusy(false);
      });
    fontRunRef.current = run;
  }, []);

  const onLoadFonts = useCallback((): void => {
    if (viewer !== null) startFontLoad(viewer, false);
  }, [viewer, startFontLoad]);

  /** Открыть книгу байтами и подписью — общий путь файла, фикстуры и перетаскивания. */
  const show = useCallback(
    async (bytes: ArrayBuffer, name: string, fromEditor = false): Promise<void> => {
      const active = viewer;
      if (!active) return;
      setStatus(`разбираю ${name}…`);
      const previousSheet = active.sheetIndex;
      const previousSelection = fromEditor ? active.getSelection() : null;
      const started = performance.now();
      let list: SheetInfo[];
      setLoading(true);
      try {
        // Редактор получает копию: вьюер вправе забрать свой буфер переносом, а
        // редактору байты нужны и после `open` — для правок и истории.
        if (!fromEditor) await editor.open('xlsx', bytes.slice(0), name);
        list = await active.open(bytes);
      } catch (e) {
        // Подпись снимается — экспортировать нечего, — а список листов остаётся:
        // книга, показанная раньше, из вьюера никуда не делась.
        setLabel(null);
        setStatus(`не открылось: ${messageOf(e)}`);
        return;
      } finally {
        setLoading(false);
      }
      const elapsed = Math.round(performance.now() - started);
      setLabel(name);
      setSheets(list);
      setMissingFonts([...active.missingFonts]);
      // При обычном открытии — первый нескрытый лист; после команды
      // редактора восстанавливаются прежние лист и выделение.
      const first = list.findIndex((sheet) => !sheet.hidden);
      const restored = previousSelection && list[previousSheet] && !list[previousSheet].hidden
        ? previousSheet
        : -1;
      const index = restored >= 0 ? restored : first < 0 ? 0 : first;
      setSheetIndex(index);
      active.showSheet(index);
      if (previousSelection) await active.restoreSelection(previousSelection);
      setStatus(`${name}: ${list.length} лист(ов) за ${elapsed} мс`);
      // Каждый open создаёт новый wasm-реестр: cached bytes надо зарегистрировать заново.
      startFontLoad(active, true);
      // К этому моменту байты уже в кэше (фикстуру кладёт `fetchFixture`), а файл
      // пользователя — `openFile`: индикатору остаётся их посчитать.
      void refreshCache();
    },
    [viewer, editor.open, refreshCache, startFontLoad],
  );

  /**
   * Команда OOXML-редактора: правка живёт в editor-worker, поэтому вьюеру
   * отдаются изменившиеся байты заново — подпись книги при этом не меняется.
   */
  const runCommand = useCallback(
    async (command: string, args: EditorArgs = {}): Promise<EditorResult> => {
      // Цель — активная ячейка текущего выделения (её же правит
      // `#edit-cell`), а явные `row`/`col`/`range` в аргументах важнее.
      const cell = currentCellRef.current;
      const target: EditorArgs = cell === null ? {} : { row: cell[0], col: cell[1] };
      try {
        const result = await editor.execute(command, { ...target, ...args });
        if (result.changed && result.bytes) {
          await show(result.bytes, label ?? 'Книга.xlsx', true);
        }
        return result;
      } catch (e) {
        // Отказ команды — тоже состояние страницы: лента остаётся живой, а
        // причина видна в строке состояния, а не только в консоли.
        setStatus(`команда «${command}» не выполнена: ${messageOf(e)}`);
        throw e;
      }
    },
    [editor.execute, label, show],
  );

  /** Отмена правки: редактор отдаёт прежние байты, вьюер показывает их снова. */
  const undo = useCallback(async (): Promise<void> => {
    const result = await editor.undo();
    if (result.bytes) await show(result.bytes, label ?? 'Книга.xlsx', true);
  }, [editor.undo, label, show]);

  /** Повтор отменённой правки — тем же путём, что и отмена. */
  const redo = useCallback(async (): Promise<void> => {
    const result = await editor.redo();
    if (result.bytes) await show(result.bytes, label ?? 'Книга.xlsx', true);
  }, [editor.redo, label, show]);

  /** Сохранение книги: байты собирает редактор, скачивает страница. */
  const save = useCallback(async (): Promise<void> => {
    const result = await editor.save();
    if (!result.bytes) return;
    // Имя кладёт редактор (то же, что ушло в `open`); без него — подпись книги.
    const value = (result.value ?? {}) as { name?: string };
    const name = value.name ?? label ?? 'document.xlsx';
    downloadBlob(
      new Uint8Array(result.bytes),
      name,
      'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    );
  }, [editor.save, label]);

  /** Копировать текст активной ячейки в системный буфер. */
  const copyCell = useCallback(async (): Promise<void> => {
    try {
      const result = await runCommand('get-cell');
      const value = (result.value ?? {}) as { text?: string };
      const text = value.text ?? '';
      await navigator.clipboard.writeText(text);
      setStatus(text ? `скопировано: ${text}` : 'ячейка пуста');
    } catch (e) {
      setStatus(`копирование не удалось: ${messageOf(e)}`);
    }
  }, [runCommand]);

  /** Вырезать — копия в буфер и очистка ячейки одной командой. */
  const cutCell = useCallback(async (): Promise<void> => {
    try {
      const result = await runCommand('get-cell');
      const value = (result.value ?? {}) as { text?: string };
      await navigator.clipboard.writeText(value.text ?? '');
      await runCommand('set-cell', { value: '' });
      setStatus('ячейка вырезана');
    } catch (e) {
      setStatus(`вырезание не удалось: ${messageOf(e)}`);
    }
  }, [runCommand]);

  /** Вставить текст из системного буфера в ячейку под курсором. */
  const pasteCell = useCallback(async (): Promise<void> => {
    try {
      const text = await navigator.clipboard.readText();
      await runCommand('set-cell', { value: text });
      setStatus('вставлено из буфера обмена');
    } catch (e) {
      setStatus(`вставка не удалась: ${messageOf(e)}`);
    }
  }, [runCommand]);

  /** Формат по образцу: снимок стиля с ячейки и перенос на другую. */
  const copyFormat = useCallback(async (): Promise<void> => {
    try {
      await runCommand('copy-format');
      setStatus('формат скопирован');
    } catch (e) {
      setStatus(`формат не скопирован: ${messageOf(e)}`);
    }
  }, [runCommand]);

  const pasteFormat = useCallback(async (): Promise<void> => {
    try {
      await runCommand('paste-format');
      setStatus('формат применён');
    } catch (e) {
      setStatus(`формат не применён: ${messageOf(e)}`);
    }
  }, [runCommand]);

  /**
   * Экспорт в PDF: файл собирает Rust в воркере, странице остаётся скачивание.
   * Разделение листа и книги — только в настройках и суффиксе имени.
   */
  const exportPdf = async (options: PdfOptions, suffix: string): Promise<void> => {
    const active = viewer;
    if (!active || label === null || exporting) return;
    setExporting(true);
    setStatus('экспортирую PDF…');
    try {
      const bytes = await active.exportPdf(options);
      const name = pdfFileName(label, suffix);
      // Копия в `Uint8Array` над обычным `ArrayBuffer`: тип из воркера —
      // `Uint8Array<ArrayBufferLike>` (туда входит и `SharedArrayBuffer`), а
      // `BlobPart` принимает только буферы во владении страницы.
      downloadBlob(new Uint8Array(bytes), name, 'application/pdf');
      setStatus(`PDF готов: ${name}, ${Math.round(bytes.byteLength / 1024)} КБ`);
      // Экспорт прошёл — PDF-модуль в воркере загружен: кладём его байты в кэш
      // (URL-ы уже в HTTP-кэше браузера), а blob-URL-ы отпускаем, пока воркер их
      // ещё не переиспользует: модуль он запоминает навсегда.
      releasePdfWasmUrls();
      void warmPdfWasmCache();
    } catch (e) {
      // Ошибка уходит в строку состояния: `alert` перекрыл бы страницу, а
      // исключение из обработчика отменило бы только его — вьюер жив.
      setStatus(`экспорт не удался: ${messageOf(e)}`);
    } finally {
      setExporting(false);
    }
  };

  /** Открыть файл книги: выбранный в поле или перетащенный в окно. */
  const openFile = (file: File): void => {
    // Ключ строится по метаданным файла, до чтения: повторное открытие того же
    // файла не читает диск, а правка файла меняет ключ — старое из кэша не
    // подменит новое.
    const key = fileDocumentKey(file);
    void getDocument(key)
      .then(async (cached) => {
        const bytes = cached ?? (await file.arrayBuffer());
        // Копия в базе должна лечь до `show`: вьюер вправе передать буфер
        // воркеру переносом, и тогда записывать было бы уже нечего.
        if (cached === null) await putDocument(key, bytes);
        return bytes;
      })
      .then((bytes) => show(bytes, file.name))
      // Чтение с диска может отказать (файл увели, доступ пропал): страница
      // говорит об этом строкой состояния, а не исключением в консоли.
      .catch((e: unknown) => {
        setStatus(`не открылось: ${messageOf(e)}`);
      });
  };

  const loadFixture = async (name: string): Promise<void> => {
    setStatus(`загружаю ${name}…`);
    let bytes: ArrayBuffer;
    try {
      bytes = await fetchFixture('xlsx', name);
    } catch {
      // Отсутствующий файл и оборванный запрос для примера одно и то же:
      // фикстуры, которую просили, нет.
      setStatus(`фикстура не найдена: ${name}`);
      return;
    }
    await show(bytes, name);
  };

  const onCellReference = (reference: string): void => {
    const active = viewer;
    if (!active || !reference.trim()) return;
    void active.setSelection(reference).catch((e: unknown) => {
      setStatus(`не удалось перейти: ${messageOf(e)}`);
    });
  };

  const onDragOver = (event: ReactDragEvent<HTMLElement>): void => {
    event.preventDefault();
    // Класс ставится на элемент напрямую: `dragover` летит десятками раз в
    // секунду, и состояние React гоняло бы перерисовку страницы вхолостую.
    hostRef.current?.classList.add('dragover');
  };

  const onDragLeave = (): void => {
    hostRef.current?.classList.remove('dragover');
  };

  const onDrop = (event: ReactDragEvent<HTMLElement>): void => {
    event.preventDefault();
    hostRef.current?.classList.remove('dragover');
    const file = event.dataTransfer.files[0];
    if (file) openFile(file);
  };

  const onFileChange = (event: ChangeEvent<HTMLInputElement>): void => {
    const file = event.target.files?.[0];
    if (file) openFile(file);
  };

  const onFixtureChange = (name: string): void => {
    setFixture(name);
    if (name) void loadFixture(name);
  };

  const onSheetChange = (value: string): void => {
    const index = Number(value);
    setSheetIndex(index);
    viewer?.showSheet(index);
  };

  const onZoomChange = (value: string): void => {
    setZoom(value);
    // Вьюер ограничивает зум сам; состояние хранит выбранное пользователем.
    viewer?.setZoom(Number(value));
  };

  /**
   * Правка активной ячейки: сырой текст встаёт на место показанного
   * значения, кадр перерисовывается сразу, PDF-экспорт видит правку.
   */
  const onEditCell = (text: string): void => {
    const active = viewer;
    const cell = currentCellRef.current;
    if (!active) {
      setStatus('вьюер не поднялся — править нечего');
      return;
    }
    if (!cell) {
      setStatus('выделите ячейку, которую правите');
      return;
    }
    active.setCellText(sheetIndex, cell[0], cell[1], text);
    setStatus(`правка ${columnName(cell[1])}${cell[0] + 1} применена`);
  };

  return {
    viewer,
    hostRef,
    cellRef,
    onCellReference,
    onDragOver,
    onDragLeave,
    onDrop,
    tab,
    onTabSelect: (id) => {
      setTab(id);
    },
    status: error ?? status,
    controlsDisabled: error !== null,
    documentName: label ?? 'Книга1',
    cacheLabel,
    onFileChange,
    fixtures,
    fixture,
    onFixtureChange,
    sheets,
    sheetIndex,
    onSheetChange,
    sheetDisabled: sheets.length === 0,
    zoom,
    onZoomChange,
    showGrid,
    showHeaders,
    onShowGrid: setShowGrid,
    onShowHeaders: setShowHeaders,
    onEditCell,
    editDisabled: viewer === null || sheets.length === 0,
    fitToWidth,
    onFitToWidth: setFitToWidth,
    exporting,
    busyLabel: loading ? 'Открываю документ…' : exporting ? 'Экспортирую PDF…' : null,
    exportDisabled: label === null || exporting,
    onExportSheet: () => {
      void exportPdf(fitToWidth ? { fitToWidth: 1 } : { scale: 1 }, '');
    },
    onExportBook: () => {
      void exportPdf(
        fitToWidth ? { fitToPage: true, allSheets: true } : { scale: 1, allSheets: true },
        ' (все листы)',
      );
    },
    missingFonts,
    loadableFonts: loadable(missingFonts),
    fontsBusy,
    onLoadFonts,
    runCommand,
    undo,
    redo,
    save,
    copyCell,
    cutCell,
    pasteCell,
    copyFormat,
    pasteFormat,
    report: setStatus,
    canUndo: editor.canUndo,
    canRedo: editor.canRedo,
  };
}
