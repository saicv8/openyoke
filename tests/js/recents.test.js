// How the sidebar groups conversations by date.
//
// The clock-change tests need a time zone that has them. Set before any Date is
// made; node --test runs each file in its own process.
process.env.TZ = 'America/New_York';

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { byRecency, groupConversations } from '../../static/js/recents.js';

const at = (...fields) => new Date(...fields).getTime();
const NOW = at(2026, 11, 22, 15, 30); // 22 December 2026, 15:30

/// The group a conversation last updated at `updatedAt` lands in.
function groupOf(updatedAt, now = NOW) {
  const groups = groupConversations([{ id: 1, updatedAt }], now);
  assert.equal(groups.length, 1);
  return groups[0].label;
}

test('each group starts at midnight, to the millisecond', () => {
  const boundaries = [
    [at(2026, 11, 22), 'Today', 'Yesterday'],
    [at(2026, 11, 21), 'Yesterday', 'Previous 7 days'],
    [at(2026, 11, 15), 'Previous 7 days', 'Previous 30 days'],
    [at(2026, 10, 22), 'Previous 30 days', 'Older'],
  ];
  boundaries.forEach(([midnight, from, before]) => {
    assert.equal(groupOf(midnight), from);
    assert.equal(groupOf(midnight - 1), before);
  });
});

test('one minute apart across midnight is today and yesterday', () => {
  const justAfter = at(2026, 11, 22, 0, 0, 30);
  assert.equal(groupOf(justAfter - 60_000, justAfter), 'Yesterday');
  assert.equal(groupOf(justAfter, justAfter), 'Today');
});

test('at 23:59 the whole day is still today', () => {
  assert.equal(groupOf(at(2026, 11, 22), at(2026, 11, 22, 23, 59, 59, 999)), 'Today');
});

test('days are calendar days when the clocks change', () => {
  // 8 March 2026 is 23 hours long, 1 November 2026 is 25.
  const spring = at(2026, 2, 9, 12);
  assert.equal(at(2026, 2, 9) - at(2026, 2, 8), 23 * 3_600_000, 'the zone has a clock change');
  assert.equal(groupOf(at(2026, 2, 8), spring), 'Yesterday');
  assert.equal(groupOf(at(2026, 2, 8) - 1, spring), 'Previous 7 days');
  const autumn = at(2026, 10, 2, 12);
  assert.equal(groupOf(at(2026, 10, 1), autumn), 'Yesterday');
  assert.equal(groupOf(at(2026, 10, 1) - 1, autumn), 'Previous 7 days');
});

test('groups cross month and year ends', () => {
  const newYear = at(2027, 0, 1, 9);
  assert.equal(groupOf(at(2026, 11, 31, 23, 59), newYear), 'Yesterday');
  assert.equal(groupOf(at(2026, 11, 25), newYear), 'Previous 7 days');
});

test('a future date counts as today, and a missing one as older', () => {
  assert.equal(groupOf(at(2026, 11, 25)), 'Today');
  assert.equal(groupOf(0), 'Older');
  assert.equal(groupOf(undefined), 'Older');
});

test('starred conversations come first, and only there', () => {
  const groups = groupConversations(
    [
      { id: 1, updatedAt: NOW },
      { id: 2, updatedAt: at(2020, 0, 1), starred: true },
      { id: 3, updatedAt: NOW - 1, starred: true },
    ],
    NOW
  );
  assert.deepEqual(
    groups.map((g) => [g.label, g.conversations.map((c) => c.id)]),
    [
      ['Starred', [3, 2]],
      ['Today', [1]],
    ]
  );
});

test('most recently updated first, then the newer id, leaving the input alone', () => {
  const list = [
    { id: 1, updatedAt: 5 },
    { id: 2, updatedAt: 5 },
    { id: 3, updatedAt: 9 },
  ];
  assert.deepEqual([...list].sort(byRecency).map((c) => c.id), [3, 2, 1]);
  groupConversations(list, NOW);
  assert.deepEqual(list.map((c) => c.id), [1, 2, 3]);
});

test('no conversations, no groups', () => {
  assert.deepEqual(groupConversations([], NOW), []);
});
