// The graph's Tidy layout. DOM-free, so node --test can check it.
import { childMap, descendants, hiddenIds } from './tree.js';

/// New positions for every node, as a Map of id -> { x, y } in world px:
/// - Each thread is a tree read top down: a node's follow-ups on the row below,
///   oldest on the left, with the node centred over them.
/// - A row is as tall as its tallest card, so cards of any height line up.
/// - Threads sit side by side, aligned row by row.
/// - A collapsed node takes the room of one card. What's folded under it moves
///   with it and keeps its own arrangement, so it unfolds where it was.
/// `heightOf(id)` is a card's height; 0 (not measured) counts as `minHeight`.
export function tidyLayout(nodes, { width, gapX, gapY, threadGap = gapX * 2, heightOf = () => 0, minHeight = 0 }) {
  const children = childMap(nodes);
  const hidden = hiddenIds(nodes, children);
  const laidOut = new Map(); // id -> the follow-ups laid out under it
  const span = new Map(); // id -> how wide its subtree is
  const depth = new Map();

  // Widths, from the leaves up. A node reached twice (a loop in a corrupt
  // file) is laid out once.
  function measure(id, level) {
    depth.set(id, level);
    const node = nodes.get(id);
    const kids = node.collapsed ? [] : (children.get(id) || []).filter((kid) => !depth.has(kid.id));
    kids.forEach((kid) => depth.set(kid.id, level + 1));
    laidOut.set(id, kids);
    kids.forEach((kid) => measure(kid.id, level + 1));
    const block = kids.reduce((sum, kid) => sum + span.get(kid.id), 0) + gapX * Math.max(0, kids.length - 1);
    span.set(id, Math.max(width, block));
  }

  const trees = [];
  for (const root of children.get(null) || []) {
    measure(root.id, 0);
    trees.push(root.id);
  }
  // Nodes caught in a loop of parent links have no root; start a tree at each.
  for (const id of [...nodes.keys()].sort((a, b) => a - b)) {
    if (depth.has(id) || hidden.has(id)) continue;
    measure(id, 0);
    trees.push(id);
  }

  // Row heights and tops.
  const rowHeight = [];
  for (const [id, level] of depth) {
    rowHeight[level] = Math.max(rowHeight[level] || 0, heightOf(id) || minHeight);
  }
  const rowTop = [0];
  for (let level = 1; level < rowHeight.length; level += 1) {
    rowTop[level] = rowTop[level - 1] + rowHeight[level - 1] + gapY;
  }

  const positions = new Map();
  function place(id, left) {
    positions.set(id, { x: Math.round(left + (span.get(id) - width) / 2), y: Math.round(rowTop[depth.get(id)]) });
    const kids = laidOut.get(id);
    const block = kids.reduce((sum, kid) => sum + span.get(kid.id), 0) + gapX * Math.max(0, kids.length - 1);
    let x = left + (span.get(id) - block) / 2;
    for (const kid of kids) {
      place(kid.id, x);
      x += span.get(kid.id) + gapX;
    }
  }
  let left = 0;
  for (const id of trees) {
    place(id, left);
    left += span.get(id) + threadGap;
  }

  // What's folded away moves with the collapsed node it's under.
  for (const [id, kids] of laidOut) {
    const node = nodes.get(id);
    if (!node.collapsed || kids.length) continue;
    const to = positions.get(id);
    const dx = to.x - (node.x || 0);
    const dy = to.y - (node.y || 0);
    for (const below of descendants(nodes, id, children)) {
      if (positions.has(below)) continue;
      const other = nodes.get(below);
      positions.set(below, { x: Math.round((other.x || 0) + dx), y: Math.round((other.y || 0) + dy) });
    }
  }
  return positions;
}
