# Font DAG planner

Инструмент A00 для детерминированной проверки универсальной font-программы. Использует только Node.js 20+, новых runtime/dev dependencies нет.

## Команды

```bash
node tools/fonts-orchestrator/cli.mjs validate
node tools/fonts-orchestrator/cli.mjs waves
node tools/fonts-orchestrator/cli.mjs ready
node tools/fonts-orchestrator/cli.mjs gaps
node --test tools/fonts-orchestrator/test/dag.test.mjs
```

После добавления root scripts можно использовать:

```bash
pnpm fonts:dag validate
pnpm fonts:dag ready
pnpm fonts:dag:test
```

Проверка diff конкретной задачи:

```bash
node tools/fonts-orchestrator/cli.mjs check-diff A08-docx-adapter <base-sha>
```

## Файлы

- `dag.json`: задачи A00–A20, dependencies, outputs и pathsAllowlist.
- `commands.json`: реальные команды существующего репозитория и известные gate gaps с owning tasks.
- `state.json`: состояние задач текущего integration run.
- `dag.mjs`: validation, topological waves, path policy и ready scheduler.
- `receipts/`: доказательства завершённых задач.

## Что проверяется

- уникальность и формат task IDs;
- существование dependencies, отсутствие циклов и невозможность застревания DAG;
- существование gates, commands и владельцев незакрытых checks;
- запрет изменений workflows и generated files;
- repo-relative paths без абсолютных путей и `..`;
- соответствие changed files pathsAllowlist;
- отсутствие пересечения путей у параллельно готовых задач;
- соответствие state выбранному plan ID.

## Граница A00

Это planner и policy gate, а не model runner. Он не создаёт worktree, не вызывает внешних агентов, не ставит review approval и не делает merge. Эти функции должен добавить отдельный orchestration слой с явными credentials, audit log и независимым reviewer. До этого `validate`/`ready` не являются доказательством автономного завершения задачи.

## Добавление gate gap

Если требуемой проверки ещё нет, запись добавляется в `commands.json`:

```json
{ "id": "offline-package", "owner": "A04-asset-pipeline" }
```

Такой gate считается частично сопоставленным. Нельзя удалять запись `missing`, пока owning task не добавил реальную команду и проверяемый результат.
