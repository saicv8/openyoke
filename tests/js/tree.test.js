// Walking the tree: turn numbers and children (the composer's "New branch
// from turn N" chip), and siblings and their latest branches (the ‹ n/m ›
// switcher).
import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  childMap,
  childrenOf,
  descendants,
  descendLatest,
  foldedAbove,
  hiddenIds,
  neighbour,
  pathTo,
  siblingsOf,
  turnNumber,
} from '../../static/js/tree.js';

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

/// 1 ─┬─ 2 (t=30) ─┬─ 5 (t=50)
///    │            └─ 6 (t=60) ── 7 (t=70)
///    ├─ 3 (t=10)
///    └─ 4 (t=20)
/// 8 (t=5, a second thread)
function branches() {
  return new Map(
    [
      { id: 1, parentId: null, createdAt: 1 },
      { id: 2, parentId: 1, createdAt: 30 },
      { id: 3, parentId: 1, createdAt: 10 },
      { id: 4, parentId: 1, createdAt: 20 },
      { id: 5, parentId: 2, createdAt: 50 },
      { id: 6, parentId: 2, createdAt: 60 },
      { id: 7, parentId: 6, createdAt: 70 },
      { id: 8, parentId: null, createdAt: 5 },
    ].map((node) => [node.id, node])
  );
}

const ids = (list) => list.map((node) => node.id);

test('siblings are ordered by when they were asked, not by id', () => {
  assert.deepEqual(ids(siblingsOf(branches(), 2)), [3, 4, 2]);
  assert.deepEqual(ids(siblingsOf(branches(), 3)), [3, 4, 2]);
});

test('thread roots are siblings of each other', () => {
  assert.deepEqual(ids(siblingsOf(branches(), 1)), [1, 8]);
});

test('an only child is its own one sibling, and a missing node has none', () => {
  assert.deepEqual(ids(siblingsOf(branches(), 7)), [7]);
  assert.deepEqual(siblingsOf(branches(), 99), []);
});

test('nodes saved without a time are ordered by id, before timed ones', () => {
  const nodes = new Map(
    [
      { id: 1, parentId: null },
      { id: 4, parentId: 1, createdAt: 9 },
      { id: 3, parentId: 1 },
      { id: 2, parentId: 1 },
    ].map((node) => [node.id, node])
  );
  assert.deepEqual(ids(siblingsOf(nodes, 4)), [2, 3, 4]);
});

test('descending follows the latest follow-up down to the end', () => {
  const nodes = branches();
  assert.equal(descendLatest(nodes, 2), 7);
  assert.equal(descendLatest(nodes, 1), 7);
});

test('descending from a node with nothing under it stays there', () => {
  assert.equal(descendLatest(branches(), 3), 3);
  assert.equal(descendLatest(branches(), 8), 8);
});

test('descending stops at a loop in the parent links', () => {
  const nodes = new Map([
    [1, { id: 1, parentId: 2, createdAt: 1 }],
    [2, { id: 2, parentId: 1, createdAt: 2 }],
  ]);
  assert.equal(descendLatest(nodes, 1), 2);
});

// --- The graph's path and folds ---------------------------------------------

test('the path runs from the thread root down to the node', () => {
  assert.deepEqual(pathTo(conversation(), 4), [1, 2, 4]);
  assert.deepEqual(pathTo(conversation(), 5), [5]);
  assert.deepEqual(pathTo(conversation(), null), []);
  assert.deepEqual(pathTo(conversation(), 99), []);
});

test('the path stops at a loop in the parent links', () => {
  const nodes = new Map([
    [1, { id: 1, parentId: 2 }],
    [2, { id: 2, parentId: 1 }],
  ]);
  assert.deepEqual(pathTo(nodes, 1), [2, 1]);
});

test('a child map lists follow-ups oldest first, with orphans as roots', () => {
  const nodes = conversation();
  nodes.set(6, { id: 6, parentId: 42 }); // its parent was deleted
  const children = childMap(nodes);
  assert.deepEqual(ids(children.get(null)), [1, 5, 6]);
  assert.deepEqual(ids(children.get(1)), [2, 3]);
  assert.equal(children.get(4), undefined);
});

test('descendants are everything under a node, at any depth', () => {
  assert.deepEqual(descendants(conversation(), 1).sort(), [2, 3, 4]);
  assert.deepEqual(descendants(conversation(), 4), []);
});

test('descendants stop at a loop in the parent links', () => {
  const nodes = new Map([
    [1, { id: 1, parentId: 2 }],
    [2, { id: 2, parentId: 1 }],
  ]);
  assert.deepEqual(descendants(nodes, 1), [2]);
});

test('folding a node hides everything under it, and only that', () => {
  const nodes = conversation();
  assert.deepEqual([...hiddenIds(nodes)], []);
  nodes.get(2).collapsed = true;
  assert.deepEqual([...hiddenIds(nodes)], [4]);
  nodes.get(1).collapsed = true;
  assert.deepEqual([...hiddenIds(nodes)].sort(), [2, 3, 4]);
});

test('the folds above a node are what to open to show it, nearest first', () => {
  const nodes = conversation();
  assert.deepEqual(foldedAbove(nodes, 4), []);
  nodes.get(1).collapsed = true;
  nodes.get(2).collapsed = true;
  nodes.get(4).collapsed = true; // its own fold doesn't hide it
  assert.deepEqual(foldedAbove(nodes, 4), [2, 1]);
});

test('the arrow keys go up to the parent and down to the latest follow-up', () => {
  const nodes = conversation();
  assert.equal(neighbour(nodes, 4, 'up'), 2);
  assert.equal(neighbour(nodes, 1, 'up'), null);
  assert.equal(neighbour(nodes, 1, 'down'), 3);
  assert.equal(neighbour(nodes, 4, 'down'), null);
  assert.equal(neighbour(nodes, 99, 'down'), null);
});

test('the arrow keys go along a row by position, across branches and threads', () => {
  const nodes = conversation();
  // Threads side by side, and node 3 dragged to the left of node 2.
  [[1, 0], [2, 100], [3, -50], [4, 100], [5, 400]].forEach(([id, x]) => (nodes.get(id).x = x));
  assert.equal(neighbour(nodes, 2, 'left'), 3);
  assert.equal(neighbour(nodes, 3, 'left'), null);
  assert.equal(neighbour(nodes, 1, 'right'), 5);
  assert.equal(neighbour(nodes, 4, 'right'), null);
});

test('the arrow keys skip cards that are folded away, except going down', () => {
  const nodes = conversation();
  nodes.set(6, { id: 6, parentId: 5, x: 400 });
  nodes.get(2).x = 0;
  nodes.get(3).x = 100;
  nodes.get(5).collapsed = true;
  assert.equal(neighbour(nodes, 3, 'right'), null);
  assert.equal(neighbour(nodes, 5, 'down'), 6);
});
