/**
 * Primitives graphiques en SVG écrit à la main — aucune librairie.
 *
 * Le choix n'est pas idéologique : les jeux de couleurs par défaut des
 * librairies de graphes casseraient le codage à trois teintes (ambre =
 * tokens, sarcelle = CO₂e, bleu = coût) qui fait tout l'intérêt de la lecture
 * rapide. Et 200 lignes de SVG pèsent moins qu'un Mo de dépendance.
 */

const NS = 'http://www.w3.org/2000/svg';
const el = (tag, attrs = {}) => {
  const n = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v != null) n.setAttribute(k, v);
  return n;
};

/**
 * Jauge à segments, dans l'esprit d'un VU-mètre : le remplissage est discret
 * et gradué, jamais une barre lisse à coins arrondis. On lit un niveau, on ne
 * regarde pas un chargement.
 */
export function gauge(container, percent, opts = {}) {
  const w0 = opts.width || container.clientWidth || 340;
  // On densifie les segments avec la largeur : à 32 segments sur un panneau
  // large, la jauge se lit comme un filet pointillé et plus comme un niveau.
  const segments = opts.segments || Math.max(24, Math.min(72, Math.round(w0 / 9)));
  const h = opts.height || 10;
  const gap = 1.5;
  const w = w0;
  const segW = (w - gap * (segments - 1)) / segments;

  const svg = el('svg', { viewBox: `0 0 ${w} ${h}`, width: '100%', height: h, preserveAspectRatio: 'none', role: 'img' });
  svg.setAttribute('aria-label', `${opts.label ? `${opts.label} : ` : ''}${Math.round(percent || 0)} %`);

  const filled = percent == null ? 0 : (percent / 100) * segments;
  // Au-delà de 85 % la teinte bascule : le dépassement se voit sans lire.
  const color = percent != null && percent >= 85 ? 'var(--hot)' : opts.color || 'var(--tokens)';

  for (let i = 0; i < segments; i++) {
    const full = i < Math.floor(filled);
    const partial = !full && i < filled;
    // Sur une échelle approximative, un segment sur deux est évidé : la jauge
    // reste lisible mais annonce visuellement qu'elle n'est pas une mesure.
    const hollow = opts.approximate && full && i % 2 === 1;
    svg.appendChild(
      el('rect', {
        x: i * (segW + gap),
        y: hollow ? h * 0.3 : 0,
        width: segW,
        height: hollow ? h * 0.4 : h,
        rx: 1,
        fill: full ? color : partial ? color : 'var(--rule)',
        opacity: full ? (hollow ? 0.5 : 1) : partial ? 0.45 : 1,
      })
    );
  }
  container.replaceChildren(svg);
}

/** Barres horizontales empilées — répartition d'un total entre catégories. */
export function stackedBar(container, parts, opts = {}) {
  const total = parts.reduce((s, p) => s + p.value, 0) || 1;
  const h = opts.height || 8;
  const svg = el('svg', { viewBox: `0 0 100 ${h}`, width: '100%', height: h, preserveAspectRatio: 'none' });
  let x = 0;
  for (const p of parts) {
    const wpc = (p.value / total) * 100;
    if (wpc <= 0) continue;
    const r = el('rect', { x, y: 0, width: Math.max(wpc - 0.3, 0.4), height: h, rx: 1, fill: p.color });
    r.appendChild(el('title')).textContent = `${p.label} — ${Math.round(wpc)} %`;
    svg.appendChild(r);
    x += wpc;
  }
  container.replaceChildren(svg);
}

/**
 * Graduations « rondes » d'une échelle partant de zéro : 1, 2, 2,5 ou 5 fois
 * une puissance de dix. Une échelle qui s'arrête au maximum exact donnerait
 * « 137,4 M » en guise de repère, ce qui ne repère rien.
 */
export function niceTicks(max, count = 4) {
  if (!(max > 0)) return [0, 1];
  const raw = max / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((v) => v >= raw * 0.999);
  const ticks = [];
  for (let i = 0; i <= Math.ceil(max / step - 1e-9); i++) ticks.push(i * step);
  return ticks;
}

/**
 * Nuances d'une même teinte, du modèle le plus présent au plus rare.
 *
 * La TEINTE code la grandeur (ambre, sarcelle, bleu) et doit le rester : on
 * ne distingue donc les modèles que par l'intensité. Au-delà de quatre, les
 * nuances se confondraient — le reste se regroupe.
 */
export const SHADES = [1, 0.74, 0.52, 0.36, 0.24];

/**
 * Barres verticales, empilées, avec échelle et infobulle.
 *
 * `data` : [{ title, axis, lines, highlight, segments: [{ label, value, shade }] }].
 * L'infobulle suit la souris ET les flèches du clavier. `opts.active` la
 * rouvre après un rendu de fond, `opts.onActive` en signale les changements :
 * le graphique ne survit pas au rendu, ce que l'on y lisait, si.
 */
export function barChart(container, data, opts) {
  const w = container.clientWidth || 600;
  const h = container.clientHeight || 200;
  const format = opts.format;
  const total = (d) => d.segments.reduce((a, s) => a + s.value, 0);
  const ticks = niceTicks(Math.max(0, ...data.map(total)));
  const top = ticks[ticks.length - 1];
  // « 20 M » plutôt que « 20,0 M » : la décimale d'un repère rond n'apprend rien.
  const labels = ticks.map((v) => (v === 0 ? '0' : format(v).replace(/[.,]0{1,2}(?!\d)/, '')));

  const M = { top: 8, right: 4, bottom: 22, left: Math.max(...labels.map((l) => l.length)) * 6.8 + 10 };
  const iw = Math.max(10, w - M.left - M.right);
  const ih = Math.max(10, h - M.top - M.bottom);
  const y = (v) => M.top + ih - (v / top) * ih;
  const slot = iw / Math.max(1, data.length);
  const gap = slot > 12 ? 3 : slot > 4 ? 1 : 0;
  const bw = Math.max(0.7, slot - gap);

  const svg = el('svg', { viewBox: `0 0 ${w} ${h}`, width: '100%', height: '100%', preserveAspectRatio: 'none', 'aria-hidden': 'true' });

  ticks.forEach((v, i) => {
    svg.appendChild(el('line', { x1: M.left, x2: w - M.right, y1: y(v), y2: y(v), stroke: i ? 'var(--rule-soft)' : 'var(--rule)', 'stroke-width': 1 }));
    svg.appendChild(el('text', { x: M.left - 8, y: y(v) + 4, 'text-anchor': 'end', class: 'tick' })).textContent = labels[i];
  });

  // Autant de dates que la largeur en porte sans chevauchement, et toujours
  // la dernière : c'est « aujourd'hui », le repère qu'on cherche.
  const every = Math.max(1, Math.ceil(64 / slot));
  data.forEach((d, i) => {
    if ((data.length - 1 - i) % every) return;
    const cx = M.left + slot * (i + 0.5);
    const half = (d.axis.length * 6.8) / 2;
    svg.appendChild(el('text', {
      x: Math.min(w - half, Math.max(half, cx)), y: h - 5, 'text-anchor': 'middle', class: 'tick',
    })).textContent = d.axis;
  });

  const cursor = svg.appendChild(el('rect', { y: M.top, width: slot, height: ih, fill: 'var(--ink)', opacity: 0 }));

  data.forEach((d, i) => {
    let base = 0;
    const x = M.left + slot * i + gap / 2;
    // Les nuances sont translucides : sans fond, la grille les traverserait.
    if (total(d) > 0) svg.appendChild(el('rect', { x, y: y(total(d)), width: bw, height: M.top + ih - y(total(d)), fill: 'var(--panel)' }));
    for (const s of d.segments) {
      if (!(s.value > 0)) continue;
      const y1 = y(base + s.value);
      // Un jour presque nul garde un filet visible : zéro et peu ne se lisent
      // pas pareil.
      const height = Math.max(base === 0 ? 1.5 : 0.4, y(base) - y1 - (base > 0 && y(base) - y1 > 3 ? 1 : 0));
      svg.appendChild(el('rect', {
        class: 'bar-seg', x, y: Math.min(y1, y(base) - height), width: bw, height,
        fill: opts.color, opacity: SHADES[s.shade] ?? 1,
      }));
      base += s.value;
    }
    if (d.highlight) {
      svg.appendChild(el('rect', { x, y: M.top + ih + 1, width: bw, height: 2, fill: opts.color }));
    }
  });

  const tip = document.createElement('div');
  tip.className = 'tip';
  tip.hidden = true;
  const live = document.createElement('div');
  live.className = 'sr-only';
  live.setAttribute('aria-live', 'polite');

  const line = (cls, label, value, shade) => {
    const row = document.createElement('div');
    row.className = cls;
    if (shade != null) {
      const sw = document.createElement('i');
      sw.className = 'swatch';
      sw.style.background = opts.color;
      sw.style.opacity = SHADES[shade] ?? 1;
      row.appendChild(sw);
    }
    const a = document.createElement('span');
    a.textContent = label;
    const b = document.createElement('span');
    b.className = 'num';
    b.textContent = value;
    row.append(a, b);
    return row;
  };

  let active = null;
  const show = (i, announce = false) => {
    if (i == null || !data[i]) {
      active = null;
      tip.hidden = true;
      cursor.setAttribute('opacity', 0);
      opts.onActive?.(null);
      return;
    }
    if (i === active) return;
    active = i;
    const d = data[i];
    const shown = d.segments.filter((s) => s.value > 0);
    tip.replaceChildren(
      line('tip-head', d.title, format(total(d))),
      // Une seule part : le total la dit déjà, sauf s'il faut la nommer.
      ...(opts.split ? shown.map((s) => line('tip-row', s.label, format(s.value), s.shade)) : []),
      ...(d.lines || []).map((l) => line('tip-foot', l, '')),
    );
    tip.hidden = false;
    const cx = M.left + slot * (i + 0.5);
    const tw = tip.offsetWidth;
    // À côté de la barre, jamais dessus ; on bascule à gauche au bord.
    tip.style.left = `${Math.max(0, cx + slot / 2 + 8 + tw > w ? cx - slot / 2 - 8 - tw : cx + slot / 2 + 8)}px`;
    cursor.setAttribute('x', M.left + slot * i);
    cursor.setAttribute('opacity', 0.07);
    if (announce) live.textContent = [...tip.children].map((c) => [...c.querySelectorAll('span')].map((x) => x.textContent).join(' ')).join(', ');
    opts.onActive?.(i);
  };

  container.tabIndex = 0;
  container.setAttribute('role', 'group');
  container.setAttribute('aria-label', opts.label);
  container.onpointermove = (e) => {
    const px = e.clientX - container.getBoundingClientRect().left - M.left;
    show(px < 0 || px >= iw ? null : Math.floor(px / slot));
  };
  container.onpointerleave = () => show(null);
  container.onblur = () => show(null);
  container.onkeydown = (e) => {
    const last = data.length - 1;
    const next = {
      ArrowRight: active == null ? 0 : Math.min(last, active + 1),
      ArrowLeft: active == null ? last : Math.max(0, active - 1),
      Home: 0,
      End: last,
    }[e.key];
    if (next != null) {
      e.preventDefault();
      show(next, true);
    } else if (e.key === 'Escape' && active != null) {
      show(null);
    }
  };

  container.replaceChildren(svg, tip, live);
  if (opts.active != null) show(opts.active);
}

/**
 * Fourchette d'incertitude : un segment min–max avec un repère médian.
 * Indispensable pour le carbone, dont les bornes couvrent un ordre de
 * grandeur — afficher un point unique laisserait croire à une mesure.
 */
export function rangeBar(container, min, mid, max, scaleMax, color = 'var(--carbon)') {
  const h = 14;
  const svg = el('svg', { viewBox: `0 0 100 ${h}`, width: '100%', height: h, preserveAspectRatio: 'none' });
  const s = (v) => Math.max(0, Math.min(100, (v / (scaleMax || max || 1)) * 100));
  svg.appendChild(el('rect', { x: 0, y: h / 2 - 1, width: 100, height: 2, fill: 'var(--rule)' }));
  svg.appendChild(el('rect', { x: s(min), y: h / 2 - 3, width: Math.max(0.6, s(max) - s(min)), height: 6, rx: 1, fill: color, opacity: 0.35 }));
  svg.appendChild(el('rect', { x: Math.min(99, s(mid)), y: 1, width: 1.4, height: h - 2, fill: color }));
  container.replaceChildren(svg);
}
