// Мок Local Font Access и его permission state для сквозных тестов демо.
//
// Мок эмулирует Permissions API (`navigator.permissions.query` для
// `'local-fonts'`) и `queryLocalFonts` вместе: `granted` (default для прежних
// system-auto тестов) отдаёт каталог и на видимой вкладке, `prompt` без жеста
// отклоняет `SecurityError` как настоящий Chromium, а с жестом — либо отзывает
// диалог (dismiss → `[]`), либо «разрешает» (`grantOnPrompt`/одноразовый флаг) и
// переводит state в `granted`. `denied` отклоняет `NotAllowedError`, при
// `unsupported` `queryLocalFonts` вовсе отсутствует. Так prompt/denied никогда
// не маскируются под granted.

import { readFile } from 'node:fs/promises';
import path from 'node:path';
import type { Page } from '@playwright/test';

/** Каталог пакета шрифтов; байты отсюда уходят только в мок браузера. */
const FONT_DIR = path.resolve(import.meta.dirname, '../../../../packages/fonts/fonts');

export type MockLocalFontPermission = 'granted' | 'prompt' | 'denied' | 'unsupported';

/** Запись каталога «семейство → файл», как её видит демо-загрузчик. */
export interface SystemFontSpec {
  /** Имя, под которым семейство установлено в «системе» теста. */
  readonly family: string;
  /** Имя файла в `packages/fonts/fonts`. */
  readonly file: string;
  /** Начертание; по умолчанию regular. */
  readonly weight?: string;
  readonly style?: string;
}

/** Прочитать TTF в Node в base64 (полные CJK не переполняют DevTools pipe). */
export async function readSystemFontBytes(specs: readonly SystemFontSpec[]): Promise<Record<string, string>> {
  const entries = await Promise.all(specs.map(async (spec) => {
    const bytes = await readFile(path.join(FONT_DIR, spec.file));
    if (bytes.byteLength < 1000) throw new Error(`подозрительно маленький шрифт: ${spec.file}`);
    return [spec.family, bytes.toString('base64')] as const;
  }));
  return Object.fromEntries(entries);
}

/**
 * Установить permission-aware мок `queryLocalFonts` и `permissions.query`.
 *
 * `bytesByFamily` — результат `readSystemFontBytes`. Мок считает вызовы
 * `queryLocalFonts` (`__localFontQueries`) и выданные blob (`__localFontBlobs`),
 * умеет держать ответ через `gate: true` и отклонять первые `failures` вызовов.
 * При `permission: 'unsupported'` `queryLocalFonts` удаляется из `window`.
 */
export async function mockLocalFonts(
  page: Page,
  options: {
    readonly bytesByFamily: Record<string, string>;
    readonly specs: readonly SystemFontSpec[];
    /** Permission state для `local-fonts`; default `granted` для system-auto тестов. */
    readonly permission?: MockLocalFontPermission;
    /** На `prompt` жест пользователя сразу «разрешает» доступ вместо dismiss. */
    readonly grantOnPrompt?: boolean;
    /** Сколько первых вызовов `queryLocalFonts` отклонить (`NotAllowedError`). */
    readonly failures?: number;
    /** Если задан, `queryLocalFonts` ждёт сигнал `releaseLocalFonts` перед возвратом. */
    readonly gate?: boolean;
  },
): Promise<void> {
  await page.addInitScript((init) => {
    type Entry = { family: string; fullName: string; postscriptName: string; style: string; weight: string };
    const catalog: Entry[] = init.specs.map((spec) => {
      const weight = spec.weight ?? '400';
      const style = spec.style ?? (weight === '700' ? 'Bold' : 'Regular');
      return {
        family: spec.family,
        fullName: spec.family,
        postscriptName: spec.family.replace(/\s+/g, '') + '-' + style.replace(/\s+/g, ''),
        style,
        weight,
      };
    });
    const target = globalThis as unknown as {
      queryLocalFonts?: () => Promise<unknown[]>;
      __localFontQueries: number;
      __localFontRelease?: () => void;
      __localFontAllowNextPrompt?: boolean;
      __localFontSetPermission?: (next: string) => void;
      __localFontBlobs: number;
    };
    target.__localFontQueries = 0;
    target.__localFontBlobs = 0;
    target.__localFontAllowNextPrompt = false;

    let state = init.permission;
    const status = new EventTarget();
    Object.defineProperty(status, 'name', { value: 'local-fonts', configurable: true });
    Object.defineProperty(status, 'state', { get: () => state, configurable: true });
    Object.defineProperty(status, 'onchange', { value: null, writable: true, configurable: true });

    target.__localFontSetPermission = (next: string) => {
      state = next as MockLocalFontPermission;
      status.dispatchEvent(new Event('change'));
    };

    const permissions = navigator.permissions;
    const originalQuery = permissions.query.bind(permissions);
    permissions.query = (descriptor: PermissionDescriptor) => {
      if (String(descriptor.name) === 'local-fonts') {
        return Promise.resolve(status as unknown as PermissionStatus);
      }
      return originalQuery(descriptor);
    };

    let remaining = init.failures ?? 0;
    const pending: Array<() => void> = [];
    const gates: Array<Promise<void>> = [];
    const releaseNext = (): void => {
      const resolve = pending.shift();
      if (resolve !== undefined) resolve();
      else gates.push(Promise.resolve());
    };
    if (init.gate === true) target.__localFontRelease = releaseNext;

    if (state !== 'unsupported') {
      target.queryLocalFonts = async (): Promise<unknown[]> => {
        target.__localFontQueries += 1;
        if (state === 'denied') {
          throw new DOMException('Permission denied', 'NotAllowedError');
        }
        if (document.visibilityState !== 'visible') {
          throw new DOMException('Page needs to be visible.', 'SecurityError');
        }
        if (state === 'prompt') {
          if (!navigator.userActivation.isActive) {
            throw new DOMException('User activation is required.', 'SecurityError');
          }
          if (init.grantOnPrompt !== true && !target.__localFontAllowNextPrompt) {
            // Пользователь закрыл native prompt: разрешение остаётся prompt.
            return [];
          }
          target.__localFontAllowNextPrompt = false;
          state = 'granted';
          status.dispatchEvent(new Event('change'));
        }
        if (remaining > 0) {
          remaining -= 1;
          throw new DOMException('Permission denied', 'NotAllowedError');
        }
        if (init.gate === true) {
          const released = gates.shift();
          if (released !== undefined) await released;
          else await new Promise<void>((resolve) => {
            pending.push(resolve);
          });
        }
        return catalog.map((entry) => ({
          ...entry,
          blob: async (): Promise<Blob> => {
            target.__localFontBlobs += 1;
            const encoded = init.bytesByFamily[entry.family];
            if (encoded === undefined) throw new Error(`нет байтов для ${entry.family}`);
            const binary = atob(encoded);
            const bytes = new Uint8Array(binary.length);
            for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
            return new Blob([bytes], { type: 'font/ttf' });
          },
        }));
      };
    } else {
      Object.defineProperty(globalThis, 'queryLocalFonts', {
        value: undefined,
        writable: true,
        configurable: true,
      });
    }
  }, {
    bytesByFamily: options.bytesByFamily,
    specs: options.specs,
    permission: options.permission ?? 'granted',
    grantOnPrompt: options.grantOnPrompt ?? false,
    failures: options.failures ?? 0,
    gate: options.gate ?? false,
  });
}

/** Эмулировать смену permission в настройках сайта (например, после Block). */
export async function setLocalFontPermission(page: Page, state: MockLocalFontPermission): Promise<void> {
  await page.evaluate((next) => {
    const scope = globalThis as unknown as { __localFontSetPermission?: (value: string) => void };
    scope.__localFontSetPermission?.(next);
  }, state);
}

/** Нажать «Allow» в следующем native prompt мока (permission до него prompt). */
export async function allowNextLocalFontPrompt(page: Page): Promise<void> {
  await page.evaluate(() => {
    const scope = globalThis as unknown as { __localFontAllowNextPrompt?: boolean };
    scope.__localFontAllowNextPrompt = true;
  });
}

/** Счётчики мока: сколько раз спросили каталог и сколько blob отдали. */
export async function localFontStats(page: Page): Promise<{ queries: number; blobs: number }> {
  return page.evaluate(() => {
    const target = globalThis as unknown as { __localFontQueries?: number; __localFontBlobs?: number };
    return { queries: target.__localFontQueries ?? 0, blobs: target.__localFontBlobs ?? 0 };
  });
}

/** Отпустить задержанный `queryLocalFonts`, установленный с `gate: true`. */
export async function releaseLocalFonts(page: Page): Promise<void> {
  await page.evaluate(() => {
    const target = globalThis as unknown as { __localFontRelease?: () => void };
    if (target.__localFontRelease === undefined) throw new Error('мок без gate: отпускать нечего');
    target.__localFontRelease();
  });
}
