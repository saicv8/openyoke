// Walking a conversation's nodes, held as a Map of id -> node. DOM-free, so
// node --test can check it.

/// Which turn `id` is on its path: 1 for a thread's first question. 0 for
/// the virtual root (null) or a node that isn't there. A loop in the parent
/// links (a corrupt file) stops the count instead of spinning.
export function turnNumber(nodes, id) {
  const seen = new Set();
  let turn = 0;
  let current = id;
  while (current != null && !seen.has(current)) {
    seen.add(current);
    const node = nodes.get(current);
    if (!node) break;
    turn += 1;
    current = node.parentId;
  }
  return turn;
}

/// The nodes asked under `id` (null: the thread roots), in the order the
/// Map holds them.
export function childrenOf(nodes, id) {
  return [...nodes.values()].filter((node) => (node.parentId ?? null) === id);
}

/// Oldest first, by when each was asked. Nodes saved before that was
/// recorded have no createdAt; their ids still say which came first.
export function byAsked(a, b) {
  return (a.createdAt || 0) - (b.createdAt || 0) || a.id - b.id;
}

/// `id` and the nodes beside it (its parent's children, or the thread roots
/// for a root), oldest first. Empty if `id` isn't there.
export function siblingsOf(nodes, id) {
  const node = nodes.get(id);
  if (!node) return [];
  return childrenOf(nodes, node.parentId ?? null).sort(byAsked);
}

/// From `id`, follow the most recently asked follow-up down to the end: where
/// that branch's latest line of thought finishes. `id` itself when nothing was
/// asked under it.
export function descendLatest(nodes, id) {
  const seen = new Set([id]);
  let current = id;
  for (;;) {
    const followUps = childrenOf(nodes, current).sort(byAsked);
    if (!followUps.length) return current;
    const next = followUps[followUps.length - 1].id;
    if (seen.has(next)) return current; // a loop in a corrupt file
    seen.add(next);
    current = next;
  }
}

/// The ids from the thread's first question down to `id`: the path the chat
/// shows. Empty for null or a node that isn't there; a loop in the parent
/// links stops the walk.
export function pathTo(nodes, id) {
  const path = [];
  const seen = new Set();
  let current = id;
  while (current != null && !seen.has(current) && nodes.has(current)) {
    seen.add(current);
    path.push(current);
    current = nodes.get(current).parentId;
  }
  return path.reverse();
}

/// Each node's follow-ups, oldest first, keyed by id (null for the thread
/// roots). Built once, for walks over the whole tree.
export function childMap(nodes) {
  const map = new Map();
  for (const node of nodes.values()) {
    const parent = nodes.has(node.parentId) ? node.parentId : null;
    if (!map.has(parent)) map.set(parent, []);
    map.get(parent).push(node);
  }
  for (const list of map.values()) list.sort(byAsked);
  return map;
}

/// Every node under `id`, at any depth, not counting `id` itself.
export function descendants(nodes, id, children = childMap(nodes)) {
  const found = [];
  const seen = new Set([id]);
  const stack = [...(children.get(id) || [])];
  while (stack.length) {
    const node = stack.pop();
    if (seen.has(node.id)) continue; // a loop in a corrupt file
    seen.add(node.id);
    found.push(node.id);
    stack.push(...(children.get(node.id) || []));
  }
  return found;
}

/// The ids folded out of sight: everything under a node whose follow-ups are
/// collapsed.
export function hiddenIds(nodes, children = childMap(nodes)) {
  const hidden = new Set();
  for (const node of nodes.values()) {
    if (node.collapsed) descendants(nodes, node.id, children).forEach((id) => hidden.add(id));
  }
  return hidden;
}

/// The collapsed nodes above `id`, nearest first: what to unfold to show it.
export function foldedAbove(nodes, id) {
  return pathTo(nodes, id)
    .slice(0, -1)
    .reverse()
    .filter((ancestor) => nodes.get(ancestor).collapsed);
}

/// Where an arrow key goes from `id` on the graph: up to its parent, down to its
/// latest follow-up, or left and right along the cards level with it, across
/// branches and threads. Null where there's nothing that way. Cards that are
/// folded away are skipped, but going down opens a fold.
export function neighbour(nodes, id, direction) {
  const node = nodes.get(id);
  if (!node) return null;
  if (direction === 'up') return nodes.has(node.parentId) ? node.parentId : null;
  const children = childMap(nodes);
  if (direction === 'down') return children.get(id)?.at(-1)?.id ?? null;
  const hidden = hiddenIds(nodes, children);
  const turn = turnNumber(nodes, id);
  const row = [...nodes.values()]
    .filter((other) => other.id === id || (!hidden.has(other.id) && turnNumber(nodes, other.id) === turn))
    .sort((a, b) => a.x - b.x || a.id - b.id);
  const at = row.findIndex((other) => other.id === id);
  return row[at + (direction === 'left' ? -1 : 1)]?.id ?? null;
}
