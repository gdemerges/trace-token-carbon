import { test } from 'node:test';
import assert from 'node:assert/strict';
import { niceTicks } from '../src/renderer/shared/charts.js';

test('l’échelle part de zéro, couvre le maximum et tombe sur des valeurs rondes', () => {
  assert.deepEqual(niceTicks(137.4), [0, 50, 100, 150]);
  assert.deepEqual(niceTicks(4), [0, 1, 2, 3, 4]);
  for (const max of [0.003, 7, 99, 1.3e9]) {
    const ticks = niceTicks(max);
    assert.ok(ticks.at(-1) >= max && ticks.length <= 6, `${max} → ${ticks}`);
  }
});

test('une période vide garde une échelle utilisable', () => {
  assert.deepEqual(niceTicks(0), [0, 1]);
});
