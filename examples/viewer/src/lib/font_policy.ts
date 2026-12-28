// Общая политика гибридных шрифтов демо (ADR-0068) для DOCX и XLSX.
//
// Preflight читает только Permissions API (`local-fonts`) и НЕ вызывает
// `queryLocalFonts`: на `prompt` программный вызов без жеста получил бы
// `SecurityError` и тихо лишил бы пользователя выбора. Поэтому:
// - `granted` + видимая вкладка → сразу системный loader (без пакета заранее);
// - `granted` на скрытой вкладке / ошибка видимости → пакетные, а на
//   `visibilitychange` → `visible` автоматический повтор системных без жеста;
// - `prompt` → пакетные автоматически и спокойный статус; системные — только
//   по кнопке, синхронно в жесте (до любого `await`);
// - ошибка auto system без уже работающего источника → пакетные фолбэк, а при
//   `prompt`/`granted` остаётся явное действие system;
// - `denied` / unsupported → только пакетные, без повторных запросов, с причиной
//   в UI.

import { clearSystemFontCache, loadSystemFontsForDocument } from '@meerrec/core';
import type {
  FontTarget,
  LoadFontsResult,
  SystemFontLoadResult,
} from '@meerrec/core';

import {
  fontTargetWithFamilies,
  loadPackagedFontsForDocument,
  packageFontUrl,
} from './font_assets.js';
import { queryPreferredLocalFonts } from './local_font_preferences.js';

/** Итог проверки доступности системных шрифтов. */
export type LocalFontPermission = 'granted' | 'prompt' | 'denied' | 'unsupported';
/** Источник шрифтов, сейчас зарегистрированных в открытом документе. */
export type FontSource = 'package' | 'system' | null;
/** Доступное действие кнопки `#load-fonts`: системные, повтор пакетных или нет. */
export type FontAction = 'system' | 'retry' | null;

/** Снимок состояния шрифтового контура для React-страниц. */
export interface HybridFontUiState {
  readonly fontSource: FontSource;
  readonly fontAction: FontAction;
  readonly fontsBusy: boolean;
  readonly permission: LocalFontPermission | null;
  readonly missingFonts: string[];
}

/** Начальный снимок до открытия документа. */
export const INITIAL_FONT_UI_STATE: HybridFontUiState = {
  fontSource: null,
  fontAction: null,
  fontsBusy: false,
  permission: null,
  missingFonts: [],
};

/**
 * Проверить разрешение `local-fonts` без `queryLocalFonts` и без исключений.
 * Отсутствие Local Font Access API, Permissions API или отказ проверки прав
 * даёт `'unsupported'` — демо остаётся на пакетных шрифтах.
 */
export async function queryLocalFontPermission(): Promise<LocalFontPermission> {
  const scope: object = globalThis;
  if (!('queryLocalFonts' in scope) || typeof scope.queryLocalFonts !== 'function') {
    return 'unsupported';
  }
  const permissions = typeof navigator === 'undefined' ? undefined : navigator.permissions;
  if (permissions === undefined || typeof permissions.query !== 'function') {
    return 'unsupported';
  }
  try {
    const status = await permissions.query({ name: 'local-fonts' as PermissionName });
    if (status.state === 'granted' || status.state === 'prompt' || status.state === 'denied') {
      return status.state;
    }
    return 'unsupported';
  } catch {
    return 'unsupported';
  }
}

/** Подпись, aria-label и disabled кнопки `#load-fonts` — один контракт на DOCX/XLSX. */
export function fontButtonPresentation(input: {
  fontAction: FontAction;
  fontsBusy: boolean;
  opened: boolean;
}): { label: string; ariaLabel: string; disabled: boolean } {
  if (input.fontsBusy) {
    return { label: 'загрузка…', ariaLabel: 'загрузка шрифтов', disabled: true };
  }
  if (input.fontAction === 'system') {
    return {
      label: 'системные',
      ariaLabel: 'использовать системные шрифты',
      disabled: !input.opened,
    };
  }
  if (input.fontAction === 'retry') {
    return {
      label: 'повторить',
      ariaLabel: 'повторить загрузку шрифтов',
      disabled: !input.opened,
    };
  }
  return {
    label: 'системные',
    ariaLabel: 'использовать системные шрифты',
    disabled: true,
  };
}

/** Текст панели `#missing-fonts`: источник, причина недоступности system и остаток. */
export function fontBadgeText(state: HybridFontUiState, opened: boolean): string {
  if (!opened) return 'шрифты загрузятся после открытия';
  const missing = state.missingFonts.length === 0 ? '' : `нет: ${state.missingFonts.join(', ')}`;
  if (state.fontSource === 'system') {
    return missing === '' ? 'все шрифты на месте' : missing;
  }
  if (state.fontSource === 'package') {
    const sourceNote = state.permission === 'denied'
      ? 'пакетные · системные запрещены'
      : state.permission === 'unsupported'
        ? 'пакетные · системные недоступны'
        : state.fontAction === 'system'
          ? 'пакетные · системные по кнопке'
          : 'пакетные шрифты';
    return missing === '' ? sourceNote : `${missing} · ${sourceNote}`;
  }
  return missing !== '' ? missing : (state.fontsBusy ? 'шрифты загружаются…' : 'шрифты не загружены');
}

interface RunToken {
  readonly generation: number;
  readonly controller: AbortController;
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function isAbortError(error: unknown, signal: AbortSignal): boolean {
  return signal.aborted || (error instanceof Error && error.name === 'AbortError');
}

function isVisibilityError(error: unknown): boolean {
  return /needs to be visible|page is hidden|document is hidden|visibility/i.test(errorText(error));
}

/** Публичный handle шрифтового менеджера страницы. */
export interface HybridFontManagerHandle<T extends FontTarget = FontTarget> {
  open(target: T, baseStatus: string): void;
  cancel(): void;
  handleAction(): void;
  dispose(): void;
  getSnapshot(): HybridFontUiState;
}

/**
 * Фабрика шрифтового менеджера одного хука: состояние и внутренние функции
 * живут в замыкании. Создаётся внутри `useEffect` и уничтожается в его cleanup
 * (как viewer в `useViewer`), поэтому StrictMode cleanup/setup получает новый
 * экземпляр и не нуждается в воскрешении disposed-инстанса.
 *
 * Новое открытие или ручной переключатель отменяет прежний `AbortController`,
 * а номер поколения гасит поздние callbacks. В одном запуске источники не
 * смешиваются: уже успешный package заменяется system только явным действием
 * (или автоматическим visible-retry после hidden).
 */
export function createHybridFontManager<T extends FontTarget = FontTarget>(
  onChange: (state: HybridFontUiState) => void,
  onStatus: (text: string) => void,
  onRelayout?: (target: T) => string | void,
  onAutoStatus?: (text: string) => void,
): HybridFontManagerHandle<T> {
  let generation = 0;
  let controller: AbortController | null = null;
  let activeTarget: T | null = null;
  let requestedFamilies: readonly string[] = [];
  let baseStatus = '';
  let removeVisibilityListener: (() => void) | null = null;
  let disposed = false;
  let current: HybridFontUiState = INITIAL_FONT_UI_STATE;

  // Авто-отчёты после фоновой загрузки шрифтов идут через `onAutoStatus`
  // (хост может не давать им затирать более новый статус вроде экспорта);
  // явные действия кнопки всегда пишут напрямую через `onStatus`.
  const reportStatus = (text: string, auto: boolean): void => {
    if (auto && onAutoStatus !== undefined) onAutoStatus(text);
    else onStatus(text);
  };

  // `onRelayout` может вернуть обновлённую базу открытия (например, новое число
  // страниц после шрифтового relayout) — тогда и последующий отчёт менеджера
  // строится уже от неё, а не от старого `baseStatus`.
  const runRelayout = (target: T): void => {
    const nextBase = onRelayout?.(target);
    if (typeof nextBase === 'string') baseStatus = nextBase;
  };

  const getSnapshot = (): HybridFontUiState => current;

  const clearVisibilityListener = (): void => {
    removeVisibilityListener?.();
    removeVisibilityListener = null;
  };

  const beginRun = (): RunToken => {
    generation += 1;
    controller?.abort();
    const nextController = new AbortController();
    controller = nextController;
    clearVisibilityListener();
    return { generation, controller: nextController };
  };

  const isCurrent = (run: RunToken): boolean =>
    !disposed &&
    generation === run.generation &&
    controller === run.controller &&
    !run.controller.signal.aborted;

  const publish = (partial: Partial<HybridFontUiState>): void => {
    current = { ...current, ...partial };
    if (!disposed) onChange(current);
  };

  /** Новое открытие началось (до async editor/viewer open): прежний run гаснет. */
  const cancel = (): void => {
    generation += 1;
    controller?.abort();
    controller = null;
    clearVisibilityListener();
    activeTarget = null;
    requestedFamilies = [];
    publish({
      fontSource: null,
      fontAction: null,
      fontsBusy: false,
      permission: null,
      missingFonts: [],
    });
  };

  const finishSystemSuccess = (
    run: RunToken,
    target: T,
    result: SystemFontLoadResult,
    auto: boolean,
  ): void => {
    if (!isCurrent(run)) return;
    clearVisibilityListener();
    const remaining = [...target.missingFonts];
    const substitutions = result.substitutions.filter(
      (entry) => entry.requested !== 'Calibri' && entry.requested !== 'Carlito',
    );
    publish({
      fontSource: 'system',
      fontAction: null,
      fontsBusy: false,
      permission: 'granted',
      missingFonts: remaining,
    });
    runRelayout(target);
    // Чистый auto system оставляет итог открытия нетронутым; явный запуск и
    // видимые замены/ошибки отчитываются в статусе, не теряя итог открытия.
    if (auto && result.failed.length === 0 && substitutions.length === 0 && remaining.length === 0) return;
    const parts = [`загружено: ${result.loaded.length}`];
    if (result.failed.length > 0) parts.push(`не удалось: ${result.failed.join(', ')}`);
    if (remaining.length > 0) parts.push(`всё ещё нет: ${remaining.join(', ')}`);
    if (substitutions.length > 0) {
      parts.push(`замены: ${substitutions.map((entry) => `${entry.requested} → ${entry.resolved}`).join(', ')}`);
    }
    reportStatus(`${baseStatus} · шрифты — ${parts.join('; ')}`, auto);
  };

  const runPackage = async (
    run: RunToken,
    target: T,
    permission: LocalFontPermission | null,
    fallbackSource: FontSource,
    auto: boolean,
    extraNote: string | null = null,
  ): Promise<boolean> => {
    if (!isCurrent(run)) return false;
    let result: LoadFontsResult;
    try {
      result = await loadPackagedFontsForDocument(target, {
        signal: run.controller.signal,
      });
    } catch (error) {
      if (!isCurrent(run) || isAbortError(error, run.controller.signal)) return false;
      publish({
        fontSource: fallbackSource,
        fontAction: 'retry',
        fontsBusy: false,
        permission,
        missingFonts: [...target.missingFonts],
      });
      runRelayout(target);
      reportStatus(`${baseStatus} · пакетные шрифты не загрузились: ${errorText(error)}`, auto);
      return false;
    }
    if (!isCurrent(run)) return false;

    // Семейства без пакетного файла (Aptos и т.п.) — ожидаемый остаток `failed`,
    // а не поломка загрузчика: кнопку retry для них не включаем.
    const realFailure = result.failed.some(
      (family) => packageFontUrl(family, 'regular') !== null,
    );
    const action: FontAction = realFailure
      ? 'retry'
      : permission === 'prompt' || permission === 'granted'
        ? 'system'
        : null;
    publish({
      fontSource: 'package',
      fontAction: action,
      fontsBusy: false,
      permission,
      missingFonts: [...target.missingFonts],
    });
    runRelayout(target);

    const base = baseStatus === '' ? '' : `${baseStatus} · `;
    if (realFailure) {
      reportStatus(`${base}пакетные шрифты загружены с ошибками — повтор кнопкой «повторить»`, auto);
    } else if (permission === 'denied') {
      reportStatus(`${base}системные шрифты запрещены разрешением — использованы пакетные`, auto);
    } else if (permission === 'unsupported') {
      reportStatus(`${base}системные шрифты недоступны в этом браузере — использованы пакетные`, auto);
    } else if (extraNote !== null) {
      reportStatus(`${base}пакетные шрифты — ${extraNote}`, auto);
    } else if (permission === 'prompt') {
      reportStatus(`${base}пакетные шрифты загружены — системные можно включить кнопкой «системные»`, auto);
    } else {
      reportStatus(`${base}пакетные шрифты загружены`, auto);
    }
    return true;
  };

  const retrySystemOnVisible = async (target: T): Promise<void> => {
    const run = beginRun();
    publish({ fontsBusy: true, fontAction: 'system' });
    const permission = await queryLocalFontPermission();
    if (!isCurrent(run)) return;
    publish({ permission });
    if (permission === 'granted' && document.visibilityState === 'visible') {
      launchSystem(run, target, true, current.fontSource);
      return;
    }
    publish({
      fontsBusy: false,
      fontAction: permission === 'prompt' ? 'system' : null,
    });
  };

  const watchVisibility = (run: RunToken, target: T): void => {
    clearVisibilityListener();
    const onVisibilityChange = (): void => {
      if (document.visibilityState !== 'visible') return;
      clearVisibilityListener();
      if (!isCurrent(run)) return;
      void retrySystemOnVisible(target);
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    removeVisibilityListener = () =>
      document.removeEventListener('visibilitychange', onVisibilityChange);
    // Вкладка могла стать видимой, пока догружался package: событие не теряем.
    if (document.visibilityState === 'visible') onVisibilityChange();
  };

  const handleSystemFailure = async (
    run: RunToken,
    target: T,
    fallbackSource: FontSource,
    error: unknown,
    auto: boolean,
  ): Promise<void> => {
    if (!isCurrent(run) || isAbortError(error, run.controller.signal)) return;
    // Chromium на dismiss может резолвить `[]`, а core кэширует resolved каталог:
    // без очистки следующий клик не позвал бы queryLocalFonts и не открыл бы prompt.
    clearSystemFontCache();

    if (current.permission === 'granted' &&
        (document.visibilityState !== 'visible' || isVisibilityError(error))) {
      // Auto system упал из-за скрытой вкладки: package в этом же запуске и
      // последующий auto system при переходе вкладки в visible без жеста.
      const loaded = await runPackage(
        run, target, 'granted', null, auto, 'вкладка была скрыта — до её возврата пакетные шрифты',
      );
      if (loaded && isCurrent(run)) watchVisibility(run, target);
      return;
    }

    const permission = await queryLocalFontPermission();
    if (!isCurrent(run)) return;
    const systemRetryable = permission === 'granted' || permission === 'prompt';

    if (fallbackSource === null) {
      // Рабочего источника ещё нет: при любой ошибке system поднимаем package,
      // а при prompt/granted action 'system' остаётся доступным (его ставит
      // runPackage; при собственной ошибке package остаётся retry package).
      const loaded = await runPackage(run, target, permission, null, auto);
      if (!loaded || !isCurrent(run)) return;
      const packageFailed = current.fontAction === 'retry';
      const note = packageFailed
        ? 'пакетный фолбэк тоже не удался — доступен повтор пакетных'
        : 'использованы пакетные шрифты';
      const hint = systemRetryable && !packageFailed ? '; системные — по кнопке «системные»' : '';
      reportStatus(`${baseStatus} · системные шрифты не загрузились: ${errorText(error)} — ${note}${hint}`, auto);
      return;
    }

    // Package уже является источником (ручной switch): не скачиваем его заново.
    publish({
      fontSource: fallbackSource,
      fontAction: systemRetryable ? 'system' : null,
      fontsBusy: false,
      permission,
      missingFonts: [...target.missingFonts],
    });
    runRelayout(target);
    const suffix = fallbackSource === 'package' ? ' — остаются пакетные шрифты' : '';
    const retryHint = systemRetryable ? '; повтор — кнопкой «системные»' : '';
    reportStatus(`${baseStatus} · шрифты не загрузились: ${errorText(error)}${suffix}${retryHint}`, auto);
  };

  /** Синхронно стартует `loadSystemFontsForDocument` (важно для click-пути). */
  const launchSystem = (
    run: RunToken,
    target: T,
    auto: boolean,
    fallbackSource: FontSource,
  ): void => {
    const systemTarget = fontTargetWithFamilies(target, requestedFamilies);
    const pending = loadSystemFontsForDocument(systemTarget, {
      signal: run.controller.signal,
      queryLocalFonts: queryPreferredLocalFonts,
    });
    void pending.then(
      (result) => {
        finishSystemSuccess(run, target, result, auto);
      },
      (error: unknown) => handleSystemFailure(run, target, fallbackSource, error, auto),
    );
  };

  const runAuto = async (run: RunToken, target: T): Promise<void> => {
    const permission = await queryLocalFontPermission();
    if (!isCurrent(run)) return;
    publish({ permission });

    if (permission === 'granted' && document.visibilityState === 'visible') {
      launchSystem(run, target, true, null);
      return;
    }
    const loaded = await runPackage(run, target, permission, null, true);
    if (loaded && isCurrent(run) && permission === 'granted') {
      // Запрошенный auto system не смог стартовать на скрытой вкладке:
      // после package ждём настоящий переход вкладки в visible без жеста.
      watchVisibility(run, target);
    }
  };

  /** Документ успешно открыт: сбросить source и запустить auto-политику. */
  const open = (target: T, nextBaseStatus: string): void => {
    if (disposed) return;
    activeTarget = target;
    requestedFamilies = [...target.missingFonts];
    baseStatus = nextBaseStatus;
    const run = beginRun();
    publish({
      fontSource: null,
      fontAction: null,
      fontsBusy: true,
      permission: null,
      missingFonts: [...target.missingFonts],
    });
    void runAuto(run, target);
  };

  /**
   * Обработчик `#load-fonts`. Для действия `'system'` НЕ содержит ни одного
   * `await` до вызова `loadSystemFontsForDocument`: loader синхронно доходит до
   * `queryLocalFonts` внутри transient user activation клика.
   */
  const handleAction = (): void => {
    const target = activeTarget;
    if (disposed || target === null || current.fontsBusy) return;
    if (current.fontAction === 'system') {
      const previousSource = current.fontSource;
      const run = beginRun();
      publish({ fontsBusy: true, fontAction: 'system' });
      launchSystem(run, target, false, previousSource);
      return;
    }
    if (current.fontAction === 'retry') {
      const run = beginRun();
      publish({ fontsBusy: true });
      void runPackage(run, target, current.permission, current.fontSource, false);
    }
  };

  const dispose = (): void => {
    disposed = true;
    generation += 1;
    controller?.abort();
    controller = null;
    clearVisibilityListener();
    activeTarget = null;
  };

  return { open, cancel, handleAction, dispose, getSnapshot };
}
