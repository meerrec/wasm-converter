// Точка входа `pnpm test` пакета viewer.
//
// В CI WebKit гоняется не в одном долгоживущем процессе MiniBrowser на все 72
// теста, а в 4 последовательных шардах `--project=webkit --shard=i/4` (по 18
// тестов). Каждый запуск поднимает свой Playwright runner, свой Vite dev-server
// и свежий браузер, не дожидаясь падения теста. Шарды идут строго по очереди
// (`spawnSync`): они не делят CPU/память и не спорят за порт 5178.
// Остальные проекты (chromium, firefox, chromium-dpr2) идут одним прогоном,
// как раньше. Таймауты, retries и workers в playwright.config.ts не меняются.

import { spawnSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

export const WEBKIT_SHARD_COUNT = 4;
export const NON_WEBKIT_PROJECTS = ['chromium', 'firefox', 'chromium-dpr2'];

function isCi(env) {
  return Boolean(env.CI) && env.CI !== 'false';
}

/**
 * План прогонов: список `{ name, cliArgs }`, где `cliArgs` передаются в
 * `playwright/cli.js` (первым элементом идёт подкоманда `test`).
 *
 * Шардинг включён только для полного CI-прогона без дополнительных аргументов
 * CLI. Локальный запуск и ручные фильтры (`pnpm test <spec>`, `--grep`, свой
 * `--project`) идут прежним одиночным вызовом `playwright test`.
 */
export function planPlaywrightInvocations(args = [], env = process.env) {
  if (!isCi(env) || args.length > 0) {
    return [{ name: 'default', cliArgs: ['test', ...args] }];
  }

  const groups = [
    {
      name: 'non-webkit',
      cliArgs: [
        'test',
        ...NON_WEBKIT_PROJECTS.flatMap((project) => ['--project', project]),
        '--output',
        'test-results/non-webkit',
      ],
    },
  ];
  for (let current = 1; current <= WEBKIT_SHARD_COUNT; current += 1) {
    groups.push({
      name: `webkit-${current}-of-${WEBKIT_SHARD_COUNT}`,
      cliArgs: [
        'test',
        '--project',
        'webkit',
        '--shard',
        `${current}/${WEBKIT_SHARD_COUNT}`,
        '--output',
        `test-results/webkit-${current}`,
      ],
    });
  }
  return groups;
}

/**
 * Последовательно запускает все группы, даже если какая-то уже упала: падающий
 * шард не должен скрывать результат остальных тестов. Возвращает массив
 * `{ name, status }` (null/сигнал/ошибка spawn считаются кодом 1).
 */
export function runPlaywrightInvocations(invocations, options = {}) {
  const spawn = options.spawn ?? spawnSync;
  const execPath = options.execPath ?? process.execPath;
  const cliPath =
    options.cliPath ??
    createRequire(import.meta.url).resolve('@playwright/test/cli');

  return invocations.map(({ name, cliArgs }) => {
    const result = spawn(execPath, [cliPath, ...cliArgs], {
      stdio: 'inherit',
      env: process.env,
    });
    const status =
      result.error || typeof result.status !== 'number' ? 1 : result.status;
    const detail =
      result.error instanceof Error
        ? ` (${result.error.message})`
        : result.signal
          ? ` (signal ${result.signal})`
          : '';
    console.log(`[e2e] ${name}: exit ${status}${detail}`);
    return { name, status };
  });
}

export function exitCodeFor(results) {
  return results.some((result) => result.status !== 0) ? 1 : 0;
}

const invokedAsScript =
  process.argv[1] !== undefined &&
  realpathSync(process.argv[1]) === fileURLToPath(import.meta.url);

if (invokedAsScript) {
  const invocations = planPlaywrightInvocations(process.argv.slice(2));
  const results = runPlaywrightInvocations(invocations);
  process.exitCode = exitCodeFor(results);
}
