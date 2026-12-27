// The graph canvas: cards, curved edges, pan/zoom, dragging nodes, the
// active path, folding subtrees away, and Tidy.
import { invoke } from './api.js';
import { nodeDelete, nodePrompt } from './dom.js';
import { nodeLabel } from './node-label.js';
import { currentPage } from './pages.js';
import { state } from './state.js';
import { tidyLayout } from './tidy.js';
import { toastError } from './toast.js';
import { selectNode, startNewThread } from './transcript.js';
import { childMap, descendLatest, foldedAbove, hiddenIds, neighbour, pathTo, turnNumber } from './tree.js';
import { PROVIDERS, splitModel, truncate } from './util.js';

// --- Graph elements ---------------------------------------------------------
const viewport = document.getElementById('graph-viewport');
const world = document.getElementById('graph-world');
const edgesSvg = document.getElementById('graph-edges');
const controls = document.getElementById('graph-controls');

// ============================================================================
// Graph engine (free-drag canvas, pan/zoom, curved edges)
// ============================================================================

const CARD_W = 240;
const CARD_H = 120;
const GAP_X = 40;
const GAP_Y = 90;
const TIDY_ROW_GAP = 56; // between the tallest card on a row and the next row
const ZOOM_MIN = 0.3;
const ZOOM_MAX = 2.2;
const DRAG_THRESHOLD2 = 16; // 4px squared

let panX = 0;
let panY = 0;
let zoom = 1;

export const cardById = new Map(); // id -> HTMLElement
const edgeByChild = new Map(); // childId -> <path>
const edgesByParent = new Map(); // parentId -> [<path>]
let pathIds = new Set(); // the active path, root to activeLeaf
let hidden = new Set(); // folded away under a collapsed node

// Gesture state
let gesture = null; // 'pan' | 'drag' | null
let dragNodeId = null;
let startScreen = { x: 0, y: 0 };
let startPan = { x: 0, y: 0 };
let startNodePos = { x: 0, y: 0 };
let moved = false;
let rafPending = false;
let lastMove = null;

const SVG_NS = 'http://www.w3.org/2000/svg';

function applyTransform() {
  world.style.transform = `translate(${panX}px, ${panY}px) scale(${zoom})`;
}

function cardHeight(id) {
  // offsetHeight is layout px (unaffected by the world's CSS transform), which
  // equals world px. Cards are variable-height, so measure rather than assume.
  const card = cardById.get(id);
  return card ? card.offsetHeight : CARD_H;
}

function edgePath(parent, child) {
  const sx = parent.x + CARD_W / 2;
  const sy = parent.y + cardHeight(parent.id); // real bottom of the parent card
  const ex = child.x + CARD_W / 2;
  const ey = child.y;
  const k = Math.max(40, Math.abs(ey - sy) * 0.5);
  return `M ${sx} ${sy} C ${sx} ${sy + k}, ${ex} ${ey - k}, ${ex} ${ey}`;
}

export function addNodeCard(node) {
  state.nodeIndex.set(node.id, node);

  const card = document.createElement('div');
  card.className = 'gnode';
  card.dataset.nodeId = String(node.id);
  // One stop for Tab, and the arrow keys from there (see syncTabStop). The
  // buttons on it have keys of their own.
  card.setAttribute('role', 'treeitem');
  card.tabIndex = -1;
  card.style.left = `${node.x}px`;
  card.style.top = `${node.y}px`;
  if (node.id === state.activeLeaf) card.classList.add('selected');
  // A node is saved as soon as it's asked, so a card can be waiting for its
  // answer, or show that the answer failed.
  const kind = node.status?.kind;
  if (kind === 'streaming') card.classList.add('streaming');
  if (kind === 'failed') card.classList.add('failed');
  if (pathIds.has(node.id)) card.classList.add('on-path');
  if (hidden.has(node.id)) card.classList.add('folded-away');

  const branch = document.createElement('button');
  branch.className = 'node-branch';
  branch.type = 'button';
  branch.textContent = '+';
  branch.title = 'Branch a new question from here';
  branch.setAttribute('aria-label', branch.title);
  branch.tabIndex = -1;

  const q = document.createElement('div');
  q.className = 'gnode-q';
  q.textContent = truncate(node.question, 90) || '(empty question)';

  const a = document.createElement('div');
  a.className = 'gnode-a';
  a.textContent = cardPreview(node);

  card.appendChild(branch);
  card.appendChild(q);
  card.appendChild(a);
  const badge = modelBadge(node.model);
  if (badge) card.appendChild(badge);
  world.appendChild(card);
  cardById.set(node.id, card);
  return card;
}

/// The start of a node's answer, or what became of it if there's none.
function cardPreview(node) {
  const answer = truncate(node.answer, 140);
  if (answer) return answer;
  switch (node.status?.kind) {
    case 'failed':
      return truncate(`Failed — ${node.status.error}`, 140);
    case 'stopped':
      return 'Stopped';
    case 'interrupted':
      return 'Interrupted';
    default:
      return '…';
  }
}

/// Redraw a node's card after the node changed (its answer finished, or it was
/// asked again). The card stays where it is; its edges are redrawn, because
/// its height may have changed.
export function refreshNodeCard(node) {
  const old = cardById.get(node.id);
  const focused = old !== undefined && old === document.activeElement;
  old?.remove();
  const card = addNodeCard(node);
  redrawEdgesFor(node.id);
  syncFolds();
  if (focused) card.focus({ preventScroll: true });
}

/// Show the answer so far on a node's card while it streams.
export function setCardAnswer(id, text) {
  const preview = cardById.get(id)?.querySelector('.gnode-a');
  if (preview) preview.textContent = truncate(text, 140) || '…';
}

/// A small "● model-id" chip identifying which model produced a node, tinted by
/// provider. Returns null for nodes with no recorded model (pre-tracking data).
function modelBadge(model) {
  const { provider, id } = splitModel(model);
  if (!id) return null;
  const badge = document.createElement('div');
  badge.className = `gnode-model provider-${provider}`;
  badge.title = `Answered by ${PROVIDERS[provider] || provider} · ${id}`;

  const dot = document.createElement('span');
  dot.className = 'model-dot';
  const label = document.createElement('span');
  label.className = 'model-name';
  label.textContent = id;

  badge.appendChild(dot);
  badge.appendChild(label);
  return badge;
}

export function drawEdge(parent, child) {
  const path = document.createElementNS(SVG_NS, 'path');
  path.setAttribute('class', 'gedge');
  path.dataset.parent = String(parent.id);
  path.dataset.child = String(child.id);
  path.setAttribute('d', edgePath(parent, child));
  if (pathIds.has(child.id)) path.classList.add('on-path');
  if (hidden.has(child.id)) path.classList.add('folded-away');
  edgesSvg.appendChild(path);
  edgeByChild.set(child.id, path);
  if (!edgesByParent.has(parent.id)) edgesByParent.set(parent.id, []);
  edgesByParent.get(parent.id).push(path);
}

function redrawEdgesFor(nodeId) {
  const node = state.nodeIndex.get(nodeId);
  if (!node) return;
  const incoming = edgeByChild.get(nodeId);
  if (incoming) {
    const parent = state.nodeIndex.get(Number(incoming.dataset.parent));
    if (parent) incoming.setAttribute('d', edgePath(parent, node));
  }
  (edgesByParent.get(nodeId) || []).forEach((path) => {
    const child = state.nodeIndex.get(Number(path.dataset.child));
    if (child) path.setAttribute('d', edgePath(node, child));
  });
}

export function renderGraph() {
  cardById.forEach((card) => card.remove());
  cardById.clear();
  edgeByChild.clear();
  edgesByParent.clear();
  edgesSvg.querySelectorAll('.gedge').forEach((p) => p.remove());

  state.nodeIndex.forEach((node) => addNodeCard(node));
  state.nodeIndex.forEach((node) => {
    if (node.parentId != null) {
      const parent = state.nodeIndex.get(node.parentId);
      if (parent) drawEdge(parent, node);
    }
  });
  syncFolds();
  showActivePath();
}

function redrawAllEdges() {
  edgeByChild.forEach((path, childId) => {
    const child = state.nodeIndex.get(childId);
    const parent = state.nodeIndex.get(Number(path.dataset.parent));
    if (child && parent) path.setAttribute('d', edgePath(parent, child));
  });
}

// --- The active path ----------------------------------------------------------

/// Light the cards and edges from the thread's first question down to the
/// active node: the path the chat shows, and the context the next question
/// gets.
export function showActivePath() {
  pathIds = new Set(pathTo(state.nodeIndex, state.activeLeaf));
  cardById.forEach((card, id) => card.classList.toggle('on-path', pathIds.has(id)));
  edgeByChild.forEach((path, childId) => {
    const on = pathIds.has(childId);
    path.classList.toggle('on-path', on);
    if (on) edgesSvg.appendChild(path); // drawn over the other edges
  });
  syncTabStop();
}

// --- The keyboard -------------------------------------------------------------

/// The card Tab lands on: the active one, or the nearest above it that isn't
/// folded away, or the first question when a new thread is being started.
function tabStop() {
  const above = pathTo(state.nodeIndex, state.activeLeaf).filter((id) => !hidden.has(id));
  return above.at(-1) ?? childMap(state.nodeIndex).get(null)?.[0]?.id ?? null;
}

function syncTabStop() {
  const stop = tabStop();
  cardById.forEach((card, id) => {
    card.tabIndex = id === stop ? 0 : -1;
    card.setAttribute('aria-selected', String(id === state.activeLeaf));
  });
}

/// Whether the keyboard is on a card.
export function graphHasFocus() {
  return Boolean(document.activeElement?.closest?.('.gnode'));
}

/// Put the keyboard on the active card, or in the composer if there are none.
export function focusActiveCard() {
  const card = cardById.get(tabStop());
  // The canvas moves itself (bringIntoView); the browser mustn't scroll it.
  if (card) card.focus({ preventScroll: true });
  else nodePrompt.focus();
}

/// ⌘J / Ctrl+J: from anywhere on the chat page to the active card, opening
/// the pane if it's shut, and from a card back to the composer.
function onJump(event) {
  const held = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  if (!held || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'j') return;
  event.preventDefault();
  if (document.querySelector('.modal-overlay:not(.hidden)') || currentPage() !== 'chat') return;
  if (graphHasFocus()) {
    nodePrompt.focus();
    return;
  }
  const open = document.getElementById('pane-open');
  if (open.getAttribute('aria-expanded') === 'false') open.click();
  focusActiveCard();
}

const isMac = /mac/i.test(navigator.platform);
const ARROWS = { ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right' };

function onCardKey(event) {
  if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
  if (!event.target.classList.contains('gnode')) return;
  const id = Number(event.target.dataset.nodeId);
  const arrow = ARROWS[event.key];
  if (arrow) {
    const next = neighbour(state.nodeIndex, id, arrow);
    if (next != null) {
      selectNode(next);
      focusActiveCard();
    }
  } else if (event.key === 'Enter') {
    selectNode(descendLatest(state.nodeIndex, id));
    nodePrompt.focus();
  } else if (event.key.toLowerCase() === 'b') {
    selectNode(id);
    nodePrompt.focus();
  } else if (event.key === ' ') {
    if (childMap(state.nodeIndex).has(id)) toggleFold(id);
  } else if (event.key === 'Delete' || event.key === 'Backspace') {
    selectNode(id);
    nodeDelete.click(); // asks first
  } else return;
  event.preventDefault();
}

/// The graph's side of moving to another node: mark it, light its path,
/// unfold whatever hides it, and bring it into view if it's out of sight.
export function followActiveNode(previous) {
  const id = state.activeLeaf;
  if (previous != null) cardById.get(previous)?.classList.remove('selected');
  if (id != null) cardById.get(id)?.classList.add('selected');
  const moved = id != null && id !== previous;
  if (moved) unfoldTo(id);
  showActivePath();
  if (moved) bringIntoView(id);
}

/// Show the active node's card wherever the canvas was left: unfold what hides
/// it, and pan to it.
export function revealActiveNode() {
  if (state.activeLeaf == null) return;
  unfoldTo(state.activeLeaf);
  bringIntoView(state.activeLeaf);
}

let glideTimer = null;

/// Move the view smoothly (instantly with reduced motion: see styles.css).
function glide() {
  world.classList.add('gliding');
  applyTransform();
  clearTimeout(glideTimer);
  glideTimer = setTimeout(() => world.classList.remove('gliding'), 320);
}

function stopGliding() {
  clearTimeout(glideTimer);
  world.classList.remove('gliding');
}

/// Pan so the node's card is in view: centred, if any of it was out of
/// sight. A card already in view stays put, so clicking one doesn't move the
/// canvas under the pointer.
function bringIntoView(id) {
  const rect = viewport.getBoundingClientRect();
  const node = state.nodeIndex.get(id);
  const card = cardById.get(id);
  if (!rect.width || fitPending || !node || !card || hidden.has(id)) return;
  const margin = 24;
  const height = card.offsetHeight || CARD_H;
  const left = panX + node.x * zoom;
  const top = panY + node.y * zoom;
  const inView =
    left >= margin &&
    top >= margin &&
    left + CARD_W * zoom <= rect.width - margin &&
    top + height * zoom <= rect.height - margin;
  if (inView) return;
  panX = rect.width / 2 - (node.x + CARD_W / 2) * zoom;
  panY = rect.height / 2 - (node.y + height / 2) * zoom;
  glide();
}

// --- Folding subtrees away --------------------------------------------------------

/// Save layout changes (positions, folds). If they can't be saved, `undo`
/// puts the canvas back the way the file still has it.
function saveLayout(changes, undo) {
  if (!changes.length) return;
  const conversationId = state.currentConversationId;
  invoke('update_layout', { conversationId, nodes: changes }).catch((error) => {
    if (conversationId === state.currentConversationId) undo();
    toastError(`Could not save the graph: ${error}`);
  });
}

const FOLD_OPEN = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4.5 10 8 6.5l3.5 3.5" /></svg>';

/// Bring the fold toggles and what's folded away up to date after the tree
/// changed. A card gets a toggle once something has been asked under it; a
/// collapsed card says how many follow-ups it holds.
export function syncFolds() {
  const children = childMap(state.nodeIndex);
  hidden = hiddenIds(state.nodeIndex, children);
  const below = new Map(); // id -> how many nodes are under it
  const countBelow = (id, seen) => {
    if (below.has(id)) return below.get(id);
    seen.add(id);
    let count = 0;
    for (const kid of children.get(id) || []) if (!seen.has(kid.id)) count += 1 + countBelow(kid.id, seen);
    below.set(id, count);
    return count;
  };
  cardById.forEach((card, id) => {
    card.classList.toggle('folded-away', hidden.has(id));
    const node = state.nodeIndex.get(id);
    const count = countBelow(id, new Set());
    const turn = turnNumber(state.nodeIndex, id);
    const beside = children.get(state.nodeIndex.has(node?.parentId) ? node.parentId : null) || [];
    card.setAttribute('aria-level', String(turn));
    card.setAttribute('aria-setsize', String(beside.length));
    card.setAttribute('aria-posinset', String(beside.indexOf(node) + 1));
    if (node) card.setAttribute('aria-label', nodeLabel(node, { turn, below: count }));
    if (count) card.setAttribute('aria-expanded', String(!node?.collapsed));
    else card.removeAttribute('aria-expanded');
    let toggle = card.querySelector('.node-fold');
    if (!count) {
      toggle?.remove();
      card.classList.remove('collapsed');
      return;
    }
    if (!toggle) {
      toggle = document.createElement('button');
      toggle.type = 'button';
      toggle.className = 'node-fold';
      toggle.tabIndex = -1;
      card.appendChild(toggle);
    }
    const folded = Boolean(node?.collapsed);
    const what = count === 1 ? 'the follow-up' : `the ${count} follow-ups`;
    const label = folded ? `Show ${what} folded under this node` : `Fold away ${what} under this node`;
    card.classList.toggle('collapsed', folded);
    toggle.setAttribute('aria-expanded', String(!folded));
    toggle.setAttribute('aria-label', label);
    toggle.title = label;
    if (folded) toggle.textContent = `+${count}`;
    else toggle.innerHTML = FOLD_OPEN;
  });
  edgeByChild.forEach((path, childId) => path.classList.toggle('folded-away', hidden.has(childId)));
  controls.classList.toggle('hidden', state.nodeIndex.size === 0);
  syncTabStop();
}

function toggleFold(id) {
  const node = state.nodeIndex.get(id);
  if (!node) return;
  node.collapsed = !node.collapsed;
  syncFolds();
  saveLayout([{ id, collapsed: node.collapsed }], () => {
    node.collapsed = !node.collapsed;
    syncFolds();
  });
}

/// Unfold the collapsed nodes above `id`, so its card can be seen.
function unfoldTo(id) {
  const folds = foldedAbove(state.nodeIndex, id);
  if (!folds.length) return;
  folds.forEach((fold) => {
    state.nodeIndex.get(fold).collapsed = false;
  });
  syncFolds();
  saveLayout(
    folds.map((fold) => ({ id: fold, collapsed: false })),
    () => {
      folds.forEach((fold) => {
        const node = state.nodeIndex.get(fold);
        if (node) node.collapsed = true;
      });
      syncFolds();
    },
  );
}

// --- Tidy -------------------------------------------------------------------------

function placeCard(id) {
  const node = state.nodeIndex.get(id);
  const card = cardById.get(id);
  if (!node || !card) return;
  card.style.left = `${node.x}px`;
  card.style.top = `${node.y}px`;
}

/// Lay the whole graph out as tidy trees (js/tidy.js), save the new
/// positions in one write, and fit the result in view.
function tidy() {
  const nodes = state.nodeIndex;
  if (!nodes.size) return;
  const positions = tidyLayout(nodes, {
    width: CARD_W,
    gapX: GAP_X,
    gapY: TIDY_ROW_GAP,
    heightOf: (id) => (hidden.has(id) ? 0 : cardById.get(id)?.offsetHeight || 0),
    minHeight: CARD_H,
  });
  const before = new Map();
  const changes = [];
  positions.forEach(({ x, y }, id) => {
    const node = nodes.get(id);
    if (!node || (node.x === x && node.y === y)) return;
    before.set(id, { x: node.x, y: node.y });
    node.x = x;
    node.y = y;
    placeCard(id);
    changes.push({ id, x, y });
  });
  redrawAllEdges();
  fitViewport({ glide: true });
  saveLayout(changes, () => {
    before.forEach((position, id) => {
      const node = nodes.get(id);
      if (!node) return;
      Object.assign(node, position);
      placeCard(id);
    });
    redrawAllEdges();
  });
}

// Asked to fit while the pane was shut, so do it once the pane opens.
let fitPending = false;

/// Zoom and pan so every card that isn't folded away is in view.
export function fitViewport({ glide: smoothly = false } = {}) {
  const rect = viewport.getBoundingClientRect();
  if (!rect.width) {
    fitPending = true;
    return;
  }
  fitPending = false;
  const nodes = [...state.nodeIndex.values()].filter((n) => !hidden.has(n.id));
  if (!nodes.length) {
    zoom = 1;
    panX = rect.width / 2 - CARD_W / 2;
    panY = 60;
    applyTransform();
    return;
  }
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  nodes.forEach((n) => {
    minX = Math.min(minX, n.x);
    minY = Math.min(minY, n.y);
    maxX = Math.max(maxX, n.x + CARD_W);
    maxY = Math.max(maxY, n.y + (cardById.get(n.id)?.offsetHeight || CARD_H));
  });
  const w = Math.max(1, maxX - minX);
  const h = Math.max(1, maxY - minY);
  const pad = 60;
  zoom = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.min((rect.width - 2 * pad) / w, (rect.height - 2 * pad) / h, 1)));
  panX = (rect.width - w * zoom) / 2 - minX * zoom;
  panY = (rect.height - h * zoom) / 2 - minY * zoom;
  if (smoothly) glide();
  else applyTransform();
}

// --- Placement for a new child ----------------------------------------------

export function placeChild(parentId) {
  if (parentId == null) {
    const roots = [...state.nodeIndex.values()].filter((n) => n.parentId == null);
    return { x: roots.length * (CARD_W + GAP_X), y: 0 };
  }
  const parent = state.nodeIndex.get(parentId);
  const siblings = [...state.nodeIndex.values()].filter((n) => n.parentId === parentId);
  return {
    x: (parent ? parent.x : 0) + siblings.length * (CARD_W + GAP_X),
    y: (parent ? parent.y : 0) + CARD_H + GAP_Y,
  };
}

// --- Gestures: pan / zoom / drag --------------------------------------------

function beginPan(e) {
  stopGliding();
  gesture = 'pan';
  moved = false;
  startScreen = { x: e.clientX, y: e.clientY };
  startPan = { x: panX, y: panY };
}

function startNodeDrag(card, e) {
  gesture = 'drag';
  moved = false;
  dragNodeId = Number(card.dataset.nodeId);
  const node = state.nodeIndex.get(dragNodeId);
  startScreen = { x: e.clientX, y: e.clientY };
  startNodePos = { x: node.x, y: node.y };
  card.classList.add('dragging');
}

function onWorldMouseDown(e) {
  if (e.button !== 0) return;
  // Buttons on cards and over the canvas handle their own clicks.
  if (e.target.closest('.node-branch, .node-fold, #graph-controls')) return;
  const card = e.target.closest('.gnode');
  if (card) startNodeDrag(card, e);
  else beginPan(e);
  e.preventDefault(); // suppress text selection while dragging
}

function processMove() {
  rafPending = false;
  const e = lastMove;
  if (!e || !gesture) return;
  const dx = e.clientX - startScreen.x;
  const dy = e.clientY - startScreen.y;
  if (dx * dx + dy * dy > DRAG_THRESHOLD2) moved = true;

  if (gesture === 'pan') {
    panX = startPan.x + dx; // screen px (translate is outside scale)
    panY = startPan.y + dy;
    applyTransform();
  } else if (gesture === 'drag') {
    const node = state.nodeIndex.get(dragNodeId);
    if (!node) return;
    node.x = startNodePos.x + dx / zoom; // world px (cards live inside scale)
    node.y = startNodePos.y + dy / zoom;
    const card = cardById.get(dragNodeId);
    if (card) {
      card.style.left = `${node.x}px`;
      card.style.top = `${node.y}px`;
    }
    redrawEdgesFor(dragNodeId);
  }
}

function onWindowMouseMove(e) {
  if (!gesture) return;
  lastMove = e;
  if (rafPending) return;
  rafPending = true;
  requestAnimationFrame(processMove);
}

function onWindowMouseUp() {
  if (!gesture) return;
  const g = gesture;
  const wasMoved = moved;
  const id = dragNodeId;
  const prev = { ...startNodePos };
  gesture = null;
  dragNodeId = null;
  moved = false;

  if (g === 'drag') {
    cardById.get(id)?.classList.remove('dragging');
    const node = state.nodeIndex.get(id);
    if (wasMoved && node) {
      const convId = state.currentConversationId;
      invoke('update_node_position', {
        conversationId: convId,
        nodeId: id,
        x: node.x,
        y: node.y,
      }).catch((error) => {
        node.x = prev.x; // put the loaded node back where the file still has it
        node.y = prev.y;
        // Only touch the canvas if that conversation is still the one on screen.
        if (convId === state.currentConversationId) {
          const card = cardById.get(id);
          if (card) {
            card.style.left = `${node.x}px`;
            card.style.top = `${node.y}px`;
          }
          redrawEdgesFor(id);
        }
        toastError(`Could not save position: ${error}`);
      });
    } else if (!wasMoved) {
      selectNode(id);
    }
  } else if (g === 'pan' && !wasMoved) {
    // Clicking empty canvas is a no-op on selection: it used to deselect, which
    // tore down the panel mid-stream and made the open conversation look lost.
    // The one exception is an empty canvas, where "no selection" is the only
    // state there is and the new-thread hint is what the user needs to see.
    if (state.nodeIndex.size === 0) selectNode(null);
  }
}

function onWheel(e) {
  e.preventDefault();
  stopGliding();
  const rect = viewport.getBoundingClientRect();
  const cx = e.clientX - rect.left;
  const cy = e.clientY - rect.top;
  const factor = Math.exp(-e.deltaY * 0.0015);
  const newZoom = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom * factor));
  if (newZoom === zoom) return;
  // Keep the world point under the cursor fixed.
  panX = cx - (cx - panX) * (newZoom / zoom);
  panY = cy - (cy - panY) * (newZoom / zoom);
  zoom = newZoom;
  applyTransform();
}

// The pane can be shut, or on another page, when a conversation opens; the
// canvas has no size then, so the fit waits until it has one.
new ResizeObserver(() => {
  if (fitPending) fitViewport();
}).observe(viewport);

// Bind gestures to #graph-viewport, not #graph-world: the world collapses to a
// 0x0 box (all children are absolutely positioned), so events on empty canvas
// never reach it. The viewport is the real hit surface; card/branch detection
// still works via e.target.closest() since cards are descendants.
viewport.addEventListener('mousedown', onWorldMouseDown);
window.addEventListener('mousemove', onWindowMouseMove);
window.addEventListener('mouseup', onWindowMouseUp);
viewport.addEventListener('wheel', onWheel, { passive: false });
viewport.addEventListener('keydown', onCardKey);
document.addEventListener('keydown', onJump);
viewport.addEventListener('click', (e) => {
  const fold = e.target.closest('.node-fold');
  if (fold) {
    toggleFold(Number(fold.closest('.gnode').dataset.nodeId));
    return;
  }
  const branch = e.target.closest('.node-branch');
  if (!branch) return;
  const id = Number(branch.closest('.gnode').dataset.nodeId);
  selectNode(id);
  nodePrompt.focus();
});

document.getElementById('graph-fit').addEventListener('click', () => fitViewport({ glide: true }));
document.getElementById('graph-tidy').addEventListener('click', tidy);

// Double-clicking empty canvas starts a new thread positioned right there.
viewport.addEventListener('dblclick', (e) => {
  if (e.target.closest('.gnode, #graph-controls')) return; // a card owns its own double-click
  const rect = viewport.getBoundingClientRect();
  // Screen point -> world coords: translate is applied outside the scale, so
  // undo the pan first, then the zoom. Centre the card under the cursor.
  const worldX = (e.clientX - rect.left - panX) / zoom - CARD_W / 2;
  const worldY = (e.clientY - rect.top - panY) / zoom;
  startNewThread({ x: worldX, y: worldY });
});
