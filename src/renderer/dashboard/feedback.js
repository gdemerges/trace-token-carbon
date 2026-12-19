// Ce que l'interface répond à une action.

import { $ } from './dom.js';

/**
 * Retour d'action.
 *
 * Plusieurs actions étaient totalement muettes — l'export notamment ne disait
 * ni qu'il travaillait, ni où le fichier avait atterri, ni qu'il avait échoué.
 * Une action sans réponse est indiscernable d'une action cassée.
 */
let toastTimer = null;
export function toast(message, kind = 'ok') {
  let el = $('#toast');
  if (!el) {
    el = document.createElement('div');
    el.id = 'toast';
    document.body.appendChild(el);
  }
  el.textContent = message;
  el.className = `toast ${kind} shown`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.remove('shown'), kind === 'error' ? 7000 : 4000);
}

/** Exécute une action en désactivant son bouton le temps qu'elle dure. */
export async function withPending(button, label, fn) {
  if (button.disabled) return;
  const previous = button.textContent;
  button.disabled = true;
  button.classList.add('pending');
  if (label) button.textContent = label;
  try {
    return await fn();
  } finally {
    button.disabled = false;
    button.classList.remove('pending');
    if (label) button.textContent = previous;
  }
}
