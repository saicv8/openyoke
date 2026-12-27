import assert from 'node:assert/strict';
import { test } from 'node:test';
import { nodeLabel } from '../../static/js/node-label.js';

const at = { turn: 2, below: 0 };

test('says the turn, the question and the answer', () => {
  const node = { question: 'How big is it?', answer: '5268 km across', status: { kind: 'complete' } };
  assert.equal(nodeLabel(node, at), 'Turn 2. How big is it? Answer: 5268 km across.');
});

test('counts the follow-ups, and says when they are folded away', () => {
  const node = { question: 'Q', answer: 'A' };
  assert.match(nodeLabel(node, { turn: 1, below: 1 }), / 1 follow-up\.$/);
  assert.match(nodeLabel({ ...node, collapsed: true }, { turn: 1, below: 3 }), / 3 follow-ups, folded away\.$/);
});

test('says what became of an answer that did not finish', () => {
  assert.match(nodeLabel({ question: 'Q', status: { kind: 'streaming' } }, at), /Being answered\.$/);
  assert.match(nodeLabel({ question: 'Q', status: { kind: 'failed', error: 'no key' } }, at), /Failed: no key\.$/);
  assert.match(nodeLabel({ question: 'Q', answer: 'Half', status: { kind: 'stopped' } }, at), /Stopped\. Answer: Half\.$/);
  assert.match(nodeLabel({ question: '' }, at), /Empty question\.$/);
});
