// Turn numbers and children, which the composer's "New branch from turn N"
// chip is worked out from.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { childrenOf, turnNumber } from '../../static/js/tree.js';

/// 1 ─┬─ 2 ── 4
///    └─ 3
/// 5 (a second thread)
function conversation() {
  return new Map(
    [
      { id: 1, parentId: null },
      { id: 2, parentId: 1 },
      { id: 3, parentId: 1 },
      { id: 4, parentId: 2 },
      { id: 5, parentId: null },
    ].map((node) => [node.id, node])
  );
}

test('a node is on the turn its depth says, counting from 1', () => {
  const nodes = conversation();
  assert.equal(turnNumber(nodes, 1), 1);
  assert.equal(turnNumber(nodes, 3), 2);
  assert.equal(turnNumber(nodes, 4), 3);
  assert.equal(turnNumber(nodes, 5), 1);
});

test('the virtual root and a missing node are turn 0', () => {
  const nodes = conversation();
  assert.equal(turnNumber(nodes, null), 0);
  assert.equal(turnNumber(nodes, 99), 0);
});

test('a loop in the parent links ends the count instead of hanging', () => {
  const nodes = new Map([
    [1, { id: 1, parentId: 2 }],
    [2, { id: 2, parentId: 1 }],
  ]);
  assert.equal(turnNumber(nodes, 1), 2);
});

test('children are the nodes asked directly under a node', () => {
  const nodes = conversation();
  assert.deepEqual(childrenOf(nodes, 1).map((n) => n.id), [2, 3]);
  assert.deepEqual(childrenOf(nodes, 3), []);
});

test('the children of the virtual root are the thread roots', () => {
  const nodes = conversation();
  assert.deepEqual(childrenOf(nodes, null).map((n) => n.id), [1, 5]);
  // A root saved without a parentId at all counts too.
  nodes.set(6, { id: 6 });
  assert.deepEqual(childrenOf(nodes, null).map((n) => n.id), [1, 5, 6]);
});
