const TASK_ID = /^A\d{2}-[a-z0-9-]+$/;
const ACTIVE_STATES = new Set(['running', 'verifying', 'reviewing', 'merging', 'repair', 'retrying']);
const READY_STATES = new Set(['queued', 'ready']);
const TASK_STATES = new Set([
  'queued',
  'ready',
  'running',
  'verifying',
  'reviewing',
  'merging',
  'done',
  'blocked',
  'quarantined',
  'repair',
  'retrying',
]);

function fail(message) {
  throw new Error(`fonts-dag: ${message}`);
}

function record(value, label) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    fail(`${label} must be an object`);
  }
  return value;
}

function strings(value, label, { nonempty = true } = {}) {
  if (!Array.isArray(value) || (nonempty && value.length === 0)) {
    fail(`${label} must be ${nonempty ? 'a nonempty' : 'an'} array`);
  }
  for (const item of value) {
    if (typeof item !== 'string' || item.length === 0) fail(`${label} contains an empty value`);
  }
  if (new Set(value).size !== value.length) fail(`${label} contains duplicates`);
  return value;
}

function normalizePath(path) {
  if (typeof path !== 'string' || path.length === 0) fail('path must be a nonempty string');
  if (path.startsWith('/') || path.includes('\\') || path.split('/').includes('..')) {
    fail(`unsafe path: ${path}`);
  }
  return path.replace(/^\.\//, '');
}

/** Минимальный repo-relative glob: `*` внутри сегмента, `**` через каталоги. */
export function globRegExp(glob) {
  const pattern = normalizePath(glob);
  let source = '^';
  for (let index = 0; index < pattern.length; index += 1) {
    const char = pattern[index];
    if (char === '*') {
      if (pattern[index + 1] === '*') {
        source += '.*';
        index += 1;
      } else {
        source += '[^/]*';
      }
    } else {
      source += /[\\^$.|?+()[\]{}]/.test(char) ? `\\${char}` : char;
    }
  }
  return new RegExp(`${source}$`);
}

export function matchesGlob(path, glob) {
  return globRegExp(glob).test(normalizePath(path));
}

function segmentGlobRegExp(segment) {
  let source = '^';
  for (const char of segment) {
    source += char === '*' ? '.*' : /[\\^$.|?+()[\]{}]/.test(char) ? `\\${char}` : char;
  }
  return new RegExp(`${source}$`);
}

function segmentsMayOverlap(left, right) {
  if (left === right) return true;
  if (!left.includes('*')) return segmentGlobRegExp(right).test(left);
  if (!right.includes('*')) return segmentGlobRegExp(left).test(right);
  const leftPrefix = left.slice(0, left.indexOf('*'));
  const rightPrefix = right.slice(0, right.indexOf('*'));
  if (!leftPrefix.startsWith(rightPrefix) && !rightPrefix.startsWith(leftPrefix)) return false;
  const leftSuffix = left.slice(left.lastIndexOf('*') + 1);
  const rightSuffix = right.slice(right.lastIndexOf('*') + 1);
  return leftSuffix.endsWith(rightSuffix) || rightSuffix.endsWith(leftSuffix);
}

/** Проверка пересечения repo-relative glob'ов, включая `**` через сегменты. */
export function patternsMayOverlap(left, right) {
  const a = left.split('/');
  const b = right.split('/');
  const memo = new Map();
  function match(i, j) {
    const key = `${i}:${j}`;
    if (memo.has(key)) return memo.get(key);
    let result;
    if (i === a.length && j === b.length) result = true;
    else if (i < a.length && a[i] === '**') {
      result = match(i + 1, j) || (j < b.length && match(i, j + 1));
    } else if (j < b.length && b[j] === '**') {
      result = match(i, j + 1) || (i < a.length && match(i + 1, j));
    } else if (i < a.length && j < b.length && segmentsMayOverlap(a[i], b[j])) {
      result = match(i + 1, j + 1);
    } else result = false;
    memo.set(key, result);
    return result;
  }
  return match(0, 0);
}

export function allowlistsMayOverlap(left, right) {
  return left.some((leftPath) => right.some((rightPath) => patternsMayOverlap(leftPath, rightPath)));
}

export function checkChangedFiles(dag, taskId, changedFiles) {
  const task = dag.tasks.find((candidate) => candidate.id === taskId);
  if (task === undefined) fail(`unknown task: ${taskId}`);
  const normalized = changedFiles.map(normalizePath);
  const forbidden = [];
  const outside = [];
  for (const path of normalized) {
    if (dag.plan.forbiddenPaths.some((pattern) => matchesGlob(path, pattern))) {
      forbidden.push(path);
      continue;
    }
    if (!task.pathsAllowlist.some((pattern) => matchesGlob(path, pattern))) outside.push(path);
  }
  return { forbidden, outside, ok: forbidden.length === 0 && outside.length === 0 };
}

function visitCycles(tasks, byId) {
  const colors = new Map();
  const stack = [];
  function visit(id) {
    const color = colors.get(id) ?? 0;
    if (color === 2) return;
    if (color === 1) {
      const start = stack.indexOf(id);
      fail(`dependency cycle: ${[...stack.slice(start), id].join(' -> ')}`);
    }
    colors.set(id, 1);
    stack.push(id);
    for (const dependency of byId.get(id).dependsOn) visit(dependency);
    stack.pop();
    colors.set(id, 2);
  }
  for (const task of tasks) visit(task.id);
}

export function topologicalWaves(dag) {
  const remaining = new Map(dag.tasks.map((task) => [task.id, new Set(task.dependsOn)]));
  const waves = [];
  while (remaining.size > 0) {
    const wave = dag.tasks
      .filter((task) => remaining.has(task.id) && remaining.get(task.id).size === 0)
      .map((task) => task.id);
    if (wave.length === 0) fail('DAG cannot make progress');
    waves.push(wave);
    for (const id of wave) remaining.delete(id);
    for (const dependencies of remaining.values()) {
      for (const id of wave) dependencies.delete(id);
    }
  }
  return waves;
}

export function validateDag(dag, commandMap) {
  record(dag, 'dag');
  record(commandMap, 'commandMap');
  if (dag.schemaVersion !== 1 || commandMap.schemaVersion !== 1) fail('unsupported schemaVersion');
  const plan = record(dag.plan, 'plan');
  for (const key of ['id', 'integrationBranch', 'baseSha', 'requiredReview']) {
    if (typeof plan[key] !== 'string' || plan[key].length === 0) fail(`plan.${key} is required`);
  }
  if (!/^[0-9a-f]{40}$/.test(plan.baseSha)) fail('plan.baseSha must be a full commit SHA');
  if (!Number.isInteger(plan.maxConcurrency) || plan.maxConcurrency < 1) fail('invalid maxConcurrency');
  if (!Number.isInteger(plan.maxRepairAttempts) || plan.maxRepairAttempts < 0) fail('invalid maxRepairAttempts');
  strings(plan.forbiddenPaths, 'plan.forbiddenPaths').forEach(normalizePath);
  if (!Array.isArray(dag.tasks) || dag.tasks.length === 0) fail('tasks must be nonempty');

  const byId = new Map();
  for (const task of dag.tasks) {
    record(task, 'task');
    if (!TASK_ID.test(task.id)) fail(`invalid task id: ${task.id}`);
    if (byId.has(task.id)) fail(`duplicate task id: ${task.id}`);
    if (typeof task.title !== 'string' || task.title.length === 0) fail(`${task.id}: title is required`);
    if (typeof task.agent !== 'string' || task.agent.length === 0) fail(`${task.id}: agent is required`);
    strings(task.dependsOn, `${task.id}.dependsOn`, { nonempty: false });
    strings(task.gates, `${task.id}.gates`);
    strings(task.outputs, `${task.id}.outputs`);
    strings(task.pathsAllowlist, `${task.id}.pathsAllowlist`).forEach(normalizePath);
    if (task.dependsOn.includes(task.id)) fail(`${task.id}: self dependency`);
    byId.set(task.id, task);
  }
  for (const task of dag.tasks) {
    for (const dependency of task.dependsOn) {
      if (!byId.has(dependency)) fail(`${task.id}: unknown dependency ${dependency}`);
    }
    for (const gate of task.gates) {
      if (commandMap.gates[gate] === undefined) fail(`${task.id}: unknown gate ${gate}`);
    }
    for (const pattern of task.pathsAllowlist) {
      if (plan.forbiddenPaths.some((forbidden) => patternsMayOverlap(pattern, forbidden))) {
        fail(`${task.id}: allowlist intersects forbidden path ${pattern}`);
      }
    }
  }
  visitCycles(dag.tasks, byId);

  const commandIds = new Set(Object.keys(record(commandMap.commands, 'commands')));
  for (const [id, command] of Object.entries(commandMap.commands)) {
    record(command, `commands.${id}`);
    if (typeof command.run !== 'string' || command.run.length === 0) fail(`${id}: run is required`);
    if (typeof command.source !== 'string' || command.source.length === 0) fail(`${id}: source is required`);
  }
  for (const [id, gate] of Object.entries(record(commandMap.gates, 'gates'))) {
    record(gate, `gates.${id}`);
    strings(gate.commands, `gates.${id}.commands`, { nonempty: false });
    for (const command of gate.commands) {
      if (!commandIds.has(command)) fail(`gates.${id}: unknown command ${command}`);
    }
    if (!Array.isArray(gate.missing)) fail(`gates.${id}.missing must be an array`);
    const missingIds = new Set();
    for (const missing of gate.missing) {
      record(missing, `gates.${id}.missing[]`);
      if (typeof missing.id !== 'string' || missing.id.length === 0) fail(`gates.${id}: invalid missing id`);
      if (missingIds.has(missing.id)) fail(`gates.${id}: duplicate missing id ${missing.id}`);
      missingIds.add(missing.id);
      if (!byId.has(missing.owner)) fail(`gates.${id}: unknown owner ${missing.owner}`);
    }
  }
  return { tasks: dag.tasks.length, gates: Object.keys(commandMap.gates).length, waves: topologicalWaves(dag) };
}

export function validateState(dag, state) {
  record(state, 'state');
  if (state.schemaVersion !== 1 || state.planId !== dag.plan.id) fail('state does not match plan');
  record(state.tasks, 'state.tasks');
  for (const id of Object.keys(state.tasks)) {
    if (!dag.tasks.some((task) => task.id === id)) fail(`state contains unknown task ${id}`);
  }
  for (const task of dag.tasks) {
    const status = state.tasks[task.id]?.status ?? 'queued';
    if (!TASK_STATES.has(status)) fail(`${task.id}: invalid state ${status}`);
  }
  return true;
}

export function readyTasks(dag, state) {
  validateState(dag, state);
  const status = (id) => state.tasks[id]?.status ?? 'queued';
  const concurrent = dag.tasks.filter((candidate) => ACTIVE_STATES.has(status(candidate.id)));
  const availableSlots = Math.max(0, dag.plan.maxConcurrency - concurrent.length);
  const selected = [];
  for (const task of dag.tasks) {
    if (selected.length >= availableSlots) break;
    if (!READY_STATES.has(status(task.id))) continue;
    if (!task.dependsOn.every((dependency) => status(dependency) === 'done')) continue;
    if (concurrent.some((active) => allowlistsMayOverlap(task.pathsAllowlist, active.pathsAllowlist))) continue;
    if (selected.some((other) => allowlistsMayOverlap(task.pathsAllowlist, other.pathsAllowlist))) continue;
    selected.push(task);
  }
  return selected;
}

export function missingGates(dag, commandMap) {
  const used = new Set(dag.tasks.flatMap((task) => task.gates));
  return Object.entries(commandMap.gates)
    .filter(([id]) => used.has(id))
    .flatMap(([gate, definition]) => definition.missing.map((missing) => ({ gate, ...missing })));
}
