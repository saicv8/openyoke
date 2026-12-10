// The graph canvas: cards, curved edges, pan/zoom, and dragging nodes.
import { invoke } from './api.js';
import { nodePrompt, statusDiv } from './dom.js';
import { state } from './state.js';
import { selectNode, startNewThread } from './transcript.js';
import { PROVIDERS, splitModel, truncate } from './util.js';

// --- Graph elements ---------------------------------------------------------
const viewport = document.getElementById('graph-viewport');
const world = document.getElementById('graph-world');
const edgesSvg = document.getElementById('graph-edges');

// ============================================================================
// Graph engine (free-drag canvas, pan/zoom, curved edges)
// ============================================================================

const CARD_W = 240;
const CARD_H = 120;
const GAP_X = 40;
const GAP_Y = 90;
const ZOOM_MIN = 0.3;
const ZOOM_MAX = 2.2;
const DRAG_THRESHOLD2 = 16; // 4px squared

let panX = 0;
let panY = 0;
let zoom = 1;

export const cardById = new Map(); // id -> HTMLElement
const edgeByChild = new Map(); // childId -> <path>
const edgesByParent = new Map(); // parentId -> [<path>]

// A placeholder node shown on the canvas while an answer streams in. Real ids
// are positive (minted by the backend), so a negative id can never collide.
//
// It exists so the in-flight answer is anchored to something VISIBLE. Without
// it the stream lived only in the side panel, and anything that re-rendered the
// panel — clicking empty canvas, for one — detached the bubble mid-stream and
// the answer appeared to vanish.
export const PENDING_ID = -1;

/// Remove the placeholder from the graph. Safe to call when there isn't one.
export function clearPendingNode() {
  const edge = edgeByChild.get(PENDING_ID);
  if (edge) {
    const parentId = Number(edge.dataset.parent);
    const siblings = edgesByParent.get(parentId);
    if (siblings) edgesByParent.set(parentId, siblings.filter((p) => p !== edge));
    edge.remove();
    edgeByChild.delete(PENDING_ID);
  }
  cardById.get(PENDING_ID)?.remove();
  cardById.delete(PENDING_ID);
  state.nodeIndex.delete(PENDING_ID);
  state.pendingNode = null;
}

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
  card.style.left = `${node.x}px`;
  card.style.top = `${node.y}px`;
  if (node.id === state.selectedNodeId) card.classList.add('selected');

  const branch = document.createElement('button');
  branch.className = 'node-branch';
  branch.type = 'button';
  branch.textContent = '+';
  branch.title = 'Branch a new question from here';

  const q = document.createElement('div');
  q.className = 'gnode-q';
  q.textContent = truncate(node.question, 90) || '(empty question)';

  const a = document.createElement('div');
  a.className = 'gnode-a';
  a.textContent = truncate(node.answer, 140) || '…';

  card.appendChild(branch);
  card.appendChild(q);
  card.appendChild(a);
  const badge = modelBadge(node.model);
  if (badge) card.appendChild(badge);
  world.appendChild(card);
  cardById.set(node.id, card);
  return card;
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
}

export function fitViewport() {
  const rect = viewport.getBoundingClientRect();
  if (!rect.width) return;
  const nodes = [...state.nodeIndex.values()];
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
    maxY = Math.max(maxY, n.y + CARD_H);
  });
  const w = Math.max(1, maxX - minX);
  const h = Math.max(1, maxY - minY);
  const pad = 60;
  zoom = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.min((rect.width - 2 * pad) / w, (rect.height - 2 * pad) / h, 1)));
  panX = (rect.width - w * zoom) / 2 - minX * zoom;
  panY = (rect.height - h * zoom) / 2 - minY * zoom;
  applyTransform();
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
  if (e.target.closest('.node-branch')) return; // handled by the click listener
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
    if (wasMoved && node && id === PENDING_ID) {
      // The placeholder has no backend row yet; its position is persisted once
      // the real node arrives (see askNext).
    } else if (wasMoved && node) {
      const convId = state.currentConversationId;
      invoke('update_node_position', {
        conversationId: convId,
        nodeId: id,
        x: node.x,
        y: node.y,
      }).catch((error) => {
        node.x = prev.x; // the node object belongs to its own conversation's cache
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
        statusDiv.textContent = `Could not save position: ${error}`;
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

// Bind gestures to #graph-viewport, not #graph-world: the world collapses to a
// 0x0 box (all children are absolutely positioned), so events on empty canvas
// never reach it. The viewport is the real hit surface; card/branch detection
// still works via e.target.closest() since cards are descendants.
viewport.addEventListener('mousedown', onWorldMouseDown);
window.addEventListener('mousemove', onWindowMouseMove);
window.addEventListener('mouseup', onWindowMouseUp);
viewport.addEventListener('wheel', onWheel, { passive: false });
viewport.addEventListener('click', (e) => {
  const branch = e.target.closest('.node-branch');
  if (!branch) return;
  const id = Number(branch.closest('.gnode').dataset.nodeId);
  selectNode(id);
  nodePrompt.focus();
});

// Double-clicking empty canvas starts a new thread positioned right there.
viewport.addEventListener('dblclick', (e) => {
  if (e.target.closest('.gnode')) return; // a card owns its own double-click
  const rect = viewport.getBoundingClientRect();
  // Screen point -> world coords: translate is applied outside the scale, so
  // undo the pan first, then the zoom. Centre the card under the cursor.
  const worldX = (e.clientX - rect.left - panX) / zoom - CARD_W / 2;
  const worldY = (e.clientY - rect.top - panY) / zoom;
  startNewThread({ x: worldX, y: worldY });
});
