import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

import {
  allowlistsMayOverlap,
  checkChangedFiles,
  matchesGlob,
  missingGates,
  patternsMayOverlap,
  readyTasks,
  topologicalWaves,
  validateDag,
  validateState,
} from '../dag.mjs';

const directory = fileURLToPath(new URL('../', import.meta.url));
const dag = JSON.parse(readFileSync(`${directory}dag.json`, 'utf8'));
const commands = JSON.parse(readFileSync(`${directory}commands.json`, 'utf8'));
const state = JSON.parse(readFileSync(`${directory}state.json`, 'utf8'));
const copy = (value) => structuredClone(value);
const unlockedState = () => ({
  schemaVersion: 1,
  planId: dag.plan.id,
  tasks: { 'A00-audit': { status: 'done' } },
});

test('repository DAG, command map and state are valid', () => {
  const result = validateDag(dag, commands);
  assert.equal(result.tasks, 21);
  assert.equal(result.waves[0][0], 'A00-audit');
  assert.deepEqual(result.waves[1], ['A01-policy-and-scope', 'A03-universal-fixtures']);
  assert.equal(validateState(dag, state), true);
});

test('dependency cycles are rejected with a useful path', () => {
  const broken = copy(dag);
  broken.tasks.find((task) => task.id === 'A00-audit').dependsOn = ['A02-contracts'];
  assert.throws(() => validateDag(broken, commands), /dependency cycle/);
});

test('unknown dependencies, gates and missing-gate owners are rejected', () => {
  for (const mutate of [
    (value) => { value.tasks[0].dependsOn = ['A99-missing']; },
    (value) => { value.tasks[0].gates = ['not-a-gate']; },
  ]) {
    const broken = copy(dag);
    mutate(broken);
    assert.throws(() => validateDag(broken, commands), /unknown/);
  }
  const brokenCommands = copy(commands);
  brokenCommands.gates.assets.missing[0].owner = 'A99-missing';
  assert.throws(() => validateDag(dag, brokenCommands), /unknown owner/);
});

test('topological waves preserve every dependency', () => {
  const waves = topologicalWaves(dag);
  const position = new Map(waves.flatMap((wave, index) => wave.map((id) => [id, index])));
  assert.equal(position.size, dag.tasks.length);
  for (const task of dag.tasks) {
    for (const dependency of task.dependsOn) {
      assert.ok(position.get(dependency) < position.get(task.id), `${dependency} -> ${task.id}`);
    }
  }
});

test('repo globs handle files, directories and nested **', () => {
  assert.equal(matchesGlob('docs/analysis/fonts-universal-audit.md', 'docs/analysis/fonts-universal-*'), true);
  assert.equal(matchesGlob('packages/wasm/pkg/a/b.wasm', 'packages/*/pkg/**'), true);
  assert.equal(matchesGlob('packages/wasm/pkg/a/b.wasm', 'packages/*/src/**'), false);
  assert.equal(patternsMayOverlap('packages/fonts/scripts/**', 'packages/*/pkg/**'), false);
  assert.equal(patternsMayOverlap('crates/render/src/**', 'crates/render/src/font.rs'), true);
  assert.equal(patternsMayOverlap('families/core-*.json', 'families/candidate-*.json'), false);
  assert.equal(patternsMayOverlap('families/*json', 'families/*.json'), true);
  assert.equal(patternsMayOverlap('docs/**', 'docs/a.md'), true);
});

test('path policy rejects outside and forbidden changes', () => {
  const allowed = checkChangedFiles(dag, 'A00-audit', [
    'docs/analysis/fonts-universal-audit.md',
    'tools/fonts-orchestrator/dag.json',
  ]);
  assert.deepEqual(allowed, { forbidden: [], outside: [], ok: true });
  const rejected = checkChangedFiles(dag, 'A00-audit', [
    'packages/fonts/src/index.ts',
    '.github/workflows/ci.yml',
  ]);
  assert.equal(rejected.ok, false);
  assert.deepEqual(rejected.outside, ['packages/fonts/src/index.ts']);
  assert.deepEqual(rejected.forbidden, ['.github/workflows/ci.yml']);
});

test('allowlist overlap check is symmetric', () => {
  const left = ['packages/core/src/font_loader.ts'];
  const right = ['packages/core/src/*.ts'];
  assert.equal(allowlistsMayOverlap(left, right), true);
  assert.equal(allowlistsMayOverlap(right, left), true);
  assert.equal(allowlistsMayOverlap(left, ['packages/cli/src/fonts.ts']), false);
});

test('A01 and A03 become ready only after A00 is done', () => {
  const nextState = unlockedState();
  nextState.tasks['A00-audit'].status = 'done';
  assert.deepEqual(
    readyTasks(dag, nextState).map((task) => task.id),
    ['A01-policy-and-scope', 'A03-universal-fixtures'],
  );
  nextState.tasks['A01-policy-and-scope'] = { status: 'done' };
  assert.deepEqual(
    readyTasks(dag, nextState).map((task) => task.id),
    ['A02-contracts', 'A03-universal-fixtures'],
  );
});

test('ready scheduler prevents concurrent writes to the same path', () => {
  const conflictDag = copy(dag);
  conflictDag.tasks.find((task) => task.id === 'A03-universal-fixtures').pathsAllowlist = [
    'docs/adr/0073-font-scope.md',
  ];
  const nextState = unlockedState();
  nextState.tasks['A00-audit'].status = 'done';
  assert.deepEqual(
    readyTasks(conflictDag, nextState).map((task) => task.id),
    ['A01-policy-and-scope'],
  );
});

test('ready scheduler subtracts active tasks from concurrency slots', () => {
  const slotDag = copy(dag);
  slotDag.plan.maxConcurrency = 3;
  const nextState = unlockedState();
  nextState.tasks['A00-audit'].status = 'done';
  nextState.tasks['A01-policy-and-scope'] = { status: 'done' };
  nextState.tasks['A02-contracts'] = { status: 'done' };
  nextState.tasks['A03-universal-fixtures'] = { status: 'running' };
  assert.deepEqual(
    readyTasks(slotDag, nextState).map((task) => task.id),
    ['A04-asset-pipeline', 'A05-rust-font-core'],
  );
});

test('every known gate gap has a real owning task', () => {
  const gaps = missingGates(dag, commands);
  assert.ok(gaps.some((gap) => gap.id === 'verify-assets'));
  assert.ok(gaps.some((gap) => gap.id === 'pdf-output-font-golden'));
  for (const gap of gaps) {
    assert.ok(dag.tasks.some((task) => task.id === gap.owner));
  }
});
