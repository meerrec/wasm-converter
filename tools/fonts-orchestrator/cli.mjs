#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import {
  checkChangedFiles,
  missingGates,
  readyTasks,
  topologicalWaves,
  validateDag,
  validateState,
} from './dag.mjs';

const directory = fileURLToPath(new URL('.', import.meta.url));
const dag = JSON.parse(readFileSync(`${directory}dag.json`, 'utf8'));
const commands = JSON.parse(readFileSync(`${directory}commands.json`, 'utf8'));
const state = JSON.parse(readFileSync(`${directory}state.json`, 'utf8'));

function printReady() {
  validateDag(dag, commands);
  validateState(dag, state);
  const ready = readyTasks(dag, state);
  console.log(JSON.stringify(ready.map((task) => ({
    id: task.id,
    title: task.title,
    agent: task.agent,
    gates: task.gates,
    pathsAllowlist: task.pathsAllowlist,
  })), null, 2));
}

function checkDiff(taskId, baseSha) {
  if (taskId === undefined || baseSha === undefined) {
    throw new Error('usage: check-diff <task-id> <base-sha>');
  }
  validateDag(dag, commands);
  const output = execFileSync('git', ['diff', '--name-only', `${baseSha}...HEAD`], {
    cwd: fileURLToPath(new URL('../../', import.meta.url)),
    encoding: 'utf8',
  });
  const files = output.split('\n').filter(Boolean);
  const result = checkChangedFiles(dag, taskId, files);
  if (!result.ok) {
    throw new Error(`path policy failed: ${JSON.stringify(result)}`);
  }
  console.log(`OK: ${files.length} changed files are inside ${taskId} pathsAllowlist`);
}

const [command, ...args] = process.argv.slice(2);
switch (command) {
  case 'validate': {
    const result = validateDag(dag, commands);
    validateState(dag, state);
    console.log(`OK: ${result.tasks} tasks, ${result.gates} gates, ${result.waves.length} dependency waves`);
    console.log(`Known gate gaps: ${missingGates(dag, commands).length}; each has an owning task`);
    break;
  }
  case 'ready':
    printReady();
    break;
  case 'waves': {
    validateDag(dag, commands);
    console.log(JSON.stringify(topologicalWaves(dag), null, 2));
    break;
  }
  case 'gaps': {
    validateDag(dag, commands);
    console.log(JSON.stringify(missingGates(dag, commands), null, 2));
    break;
  }
  case 'check-diff':
    checkDiff(args[0], args[1]);
    break;
  default:
    console.error('usage: node tools/fonts-orchestrator/cli.mjs <validate|ready|waves|gaps|check-diff>');
    process.exitCode = 2;
}
