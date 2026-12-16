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
