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
function byAsked(a, b) {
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
