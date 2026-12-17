// The graph's Tidy layout: threads as layered trees, nothing overlapping, a
// parent centred over its follow-ups, and folded subtrees carried along.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { tidyLayout } from '../../static/js/tidy.js';

const W = 240;
const OPTIONS = { width: W, gapX: 40, gapY: 60, heightOf: () => 100 };

function nodes(list) {
  return new Map(list.map((node, i) => [node.id, { x: 0, y: 0, createdAt: i, ...node }]));
}

const at = (positions, id) => positions.get(id);

test('a single line of questions stays in one column, a row apart', () => {
  const p = tidyLayout(nodes([{ id: 1, parentId: null }, { id: 2, parentId: 1 }, { id: 3, parentId: 2 }]), OPTIONS);
  assert.deepEqual([at(p, 1), at(p, 2), at(p, 3)], [
    { x: 0, y: 0 },
    { x: 0, y: 160 },
    { x: 0, y: 320 },
  ]);
});

test('follow-ups sit side by side, oldest on the left, with the parent centred over them', () => {
  const p = tidyLayout(
    nodes([
      { id: 1, parentId: null },
      { id: 3, parentId: 1 },
      { id: 2, parentId: 1 },
    ]),
    OPTIONS,
  );
  // 3 was asked before 2 (createdAt follows list order).
  assert.deepEqual(at(p, 3), { x: 0, y: 160 });
  assert.deepEqual(at(p, 2), { x: W + 40, y: 160 });
  assert.equal(at(p, 1).x, (W + 40) / 2);
});

test('a wide branch pushes the next one over, so no two cards overlap', () => {
  const p = tidyLayout(
    nodes([
      { id: 1, parentId: null },
      { id: 2, parentId: 1 },
      { id: 3, parentId: 1 },
      { id: 4, parentId: 2 },
      { id: 5, parentId: 2 },
      { id: 6, parentId: 2 },
    ]),
    OPTIONS,
  );
  const rows = new Map();
  for (const [id, { x, y }] of p) {
    if (!rows.has(y)) rows.set(y, []);
    rows.get(y).push({ id, x });
  }
  for (const row of rows.values()) {
    row.sort((a, b) => a.x - b.x);
    for (let i = 1; i < row.length; i += 1) {
      assert.ok(row[i].x - row[i - 1].x >= W + 40, `cards ${row[i - 1].id} and ${row[i].id} overlap`);
    }
  }
  // 2 is centred over its three follow-ups, and 3 starts after 2's subtree.
  assert.equal(at(p, 2).x, (at(p, 4).x + at(p, 6).x) / 2);
  assert.ok(at(p, 3).x >= at(p, 6).x);
});

test('threads sit side by side, row by row, with more room between them', () => {
  const p = tidyLayout(
    nodes([
      { id: 1, parentId: null },
      { id: 2, parentId: 1 },
      { id: 3, parentId: null },
      { id: 4, parentId: 3 },
    ]),
    OPTIONS,
  );
  assert.deepEqual(at(p, 3), { x: W + 80, y: 0 });
  assert.equal(at(p, 4).y, at(p, 2).y);
});

test('a row is as tall as its tallest card', () => {
  const heights = { 1: 100, 2: 220, 3: 80, 4: 100 };
  const p = tidyLayout(
    nodes([
      { id: 1, parentId: null },
      { id: 2, parentId: 1 },
      { id: 3, parentId: 1 },
      { id: 4, parentId: 3 },
    ]),
    { ...OPTIONS, heightOf: (id) => heights[id] },
  );
  assert.equal(at(p, 2).y, 160);
  assert.equal(at(p, 4).y, 160 + 220 + 60);
});

test('a card not measured yet counts as the minimum height', () => {
  const p = tidyLayout(nodes([{ id: 1, parentId: null }, { id: 2, parentId: 1 }]), {
    ...OPTIONS,
    heightOf: () => 0,
    minHeight: 120,
  });
  assert.equal(at(p, 2).y, 180);
});

test('a folded node takes one card of room, and what is under it moves with it', () => {
  const list = nodes([
    { id: 1, parentId: null },
    { id: 2, parentId: 1, collapsed: true, x: 500, y: 500 },
    { id: 3, parentId: 1 },
    { id: 4, parentId: 2, x: 480, y: 700 },
    { id: 5, parentId: 2, x: 780, y: 700 },
  ]);
  const p = tidyLayout(list, OPTIONS);
  assert.deepEqual(at(p, 2), { x: 0, y: 160 });
  assert.deepEqual(at(p, 3), { x: W + 40, y: 160 });
  // Same arrangement as before, relative to 2.
  assert.deepEqual(at(p, 4), { x: -20, y: 360 });
  assert.deepEqual(at(p, 5), { x: 280, y: 360 });
});

test('a deleted parent makes its follow-up a thread of its own', () => {
  const p = tidyLayout(nodes([{ id: 1, parentId: null }, { id: 2, parentId: 99 }]), OPTIONS);
  assert.deepEqual(at(p, 2), { x: W + 80, y: 0 });
});

test('nodes caught in a loop of parent links are still laid out, once each', () => {
  const p = tidyLayout(
    nodes([
      { id: 1, parentId: null },
      { id: 2, parentId: 3 },
      { id: 3, parentId: 2 },
      { id: 4, parentId: 4 },
    ]),
    OPTIONS,
  );
  assert.equal(p.size, 4);
  assert.deepEqual(at(p, 3), { x: W + 80, y: 160 });
});

test('it reads the nodes without changing them', () => {
  const list = nodes([{ id: 1, parentId: null, x: 7, y: 9 }]);
  tidyLayout(list, OPTIONS);
  assert.deepEqual({ x: list.get(1).x, y: list.get(1).y }, { x: 7, y: 9 });
});
