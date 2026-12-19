import { test } from 'node:test';
import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';
import { niceTicks, gauge, barChart, rangeBar } from '../src/renderer/shared/charts.js';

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

// ---------------------------------------------------------------------------
// Les dessins eux-mêmes, dans un DOM
// ---------------------------------------------------------------------------

/** Exécute `fn` avec un `document`, puis le retire : les autres n'en ont pas. */
function withDom(fn) {
  const { window } = new JSDOM('<div id="host"></div>');
  const before = globalThis.document;
  globalThis.document = window.document;
  try {
    return fn(window.document.querySelector('#host'), window);
  } finally {
    if (before === undefined) delete globalThis.document;
    else globalThis.document = before;
    window.close();
  }
}

const COLOR = 'var(--tokens)';
const segments = (host) => [...host.querySelectorAll('rect')];

test('la jauge remplit autant de segments que le pourcentage, et les nomme', () => {
  withDom((host) => {
    gauge(host, 50, { segments: 20, width: 200, label: 'Session' });
    const all = segments(host);
    assert.equal(all.length, 20);
    assert.equal(all.filter((r) => r.getAttribute('fill') === COLOR).length, 10);
    assert.equal(host.querySelector('svg').getAttribute('aria-label'), 'Session : 50 %');
  });
});

test('la jauge vire au rouge à 85 %, et jamais avant', () => {
  withDom((host) => {
    gauge(host, 84, { segments: 20, width: 200 });
    assert.equal(segments(host)[0].getAttribute('fill'), COLOR);
    gauge(host, 85, { segments: 20, width: 200 });
    assert.equal(segments(host)[0].getAttribute('fill'), 'var(--hot)');
    assert.equal(host.children.length, 1, 'un nouveau tracé remplace l’ancien');
  });
});

test('une jauge inconnue ou au-delà de 100 % reste dans son cadre', () => {
  withDom((host) => {
    gauge(host, null, { segments: 20, width: 200 });
    assert.equal(segments(host).filter((r) => r.getAttribute('fill') === COLOR).length, 0);
    gauge(host, 140, { segments: 20, width: 200 });
    assert.equal(segments(host).length, 20);
  });
});

const day = (title, ...values) => ({
  title, axis: title, lines: [],
  segments: values.map((value, shade) => ({ label: `m${shade}`, value, shade })),
});

test('une barre empilée monte au prorata de son total', () => {
  withDom((host) => {
    barChart(host, [day('a', 100), day('b', 50), day('c', 0)], { color: COLOR, format: String, label: 'x' });
    const bars = [...host.querySelectorAll('.bar-seg')];
    assert.equal(bars.length, 2, 'un jour vide ne dessine rien');
    const [a, b] = bars.map((r) => Number(r.getAttribute('height')));
    assert.ok(Math.abs(a / b - 2) < 0.01, `${a} contre ${b}`);
  });
});

test('le clavier parcourt les barres et l’infobulle détaille les parts', () => {
  withDom((host, window) => {
    const seen = [];
    barChart(host, [day('lundi', 3, 1), day('mardi', 5)], {
      color: COLOR, format: (v) => `${v} T`, label: 'x', split: true, onActive: (i) => seen.push(i),
    });
    const press = (key) => host.dispatchEvent(new window.KeyboardEvent('keydown', { key, cancelable: true }));
    const tip = host.querySelector('.tip');
    assert.ok(tip.hidden);
    press('ArrowRight');
    assert.ok(!tip.hidden);
    assert.equal(tip.querySelector('.tip-head').textContent, 'lundi4 T');
    assert.equal(tip.querySelectorAll('.tip-row').length, 2);
    assert.match(host.querySelector('[aria-live]').textContent, /lundi 4 T/);
    press('End');
    press('ArrowRight');
    assert.equal(tip.querySelector('.tip-head').textContent, 'mardi5 T', 'le bord arrête');
    press('Escape');
    assert.ok(tip.hidden);
    assert.deepEqual(seen, [0, 1, null]);
  });
});

test('un graphique sans donnée se dessine sans erreur', () => {
  withDom((host) => {
    barChart(host, [], { color: COLOR, format: String, label: 'x' });
    assert.ok(host.querySelector('svg'));
  });
});

test('la fourchette place ses repères sur un axe partant de zéro', () => {
  withDom(() => {
    const el = rangeBar(2, 5, 10, (v) => `${v} kg`);
    const at = (cls) => el.querySelector(cls).style;
    assert.equal(at('.range-mark').left, '50%');
    assert.equal(at('.range-span').left, '20%');
    assert.equal(at('.range-span').width, '80%');
    assert.equal(el.querySelector('.range-mid').textContent, '5 kg');
    assert.equal(rangeBar(0, 0, 0, String).querySelector('.range-mark').style.left, '0%', 'zéro ne divise pas');
  });
});
