import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { greeting, STARTERS, withStarter } from '../../static/js/starters.js';

describe('greeting', () => {
  it('follows the clock', () => {
    const at = (...hours) => hours.map(greeting);
    assert.deepEqual(at(5, 11), ['Good morning', 'Good morning']);
    assert.deepEqual(at(12, 17), ['Good afternoon', 'Good afternoon']);
    assert.deepEqual(at(18, 23, 0, 4), Array(4).fill('Good evening'));
  });
});

describe('withStarter', () => {
  const [explain, compare, , bug] = STARTERS.map((s) => s.text);

  it('offers four', () => assert.equal(STARTERS.length, 4));

  it('fills an empty box', () => assert.equal(withStarter('', explain), explain));

  it('goes in front of what was already typed', () => {
    assert.equal(withStarter('monads', explain), `${explain}monads`);
  });

  it('replaces another starter and keeps the rest', () => {
    assert.equal(withStarter(`${explain}monads`, compare), `${compare}monads`);
    assert.equal(withStarter(explain, bug), bug);
    assert.equal(withStarter(bug.trimEnd(), explain), explain, 'even with its trailing space gone');
  });

  it('changes nothing when chosen twice', () => {
    for (const { text } of STARTERS) assert.equal(withStarter(withStarter('x', text), text), `${text}x`);
  });
});
