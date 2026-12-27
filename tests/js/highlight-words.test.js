import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { markWords } from '../../static/js/highlight-words.js';

const show = (text, query) => markWords(text, query).map((p) => (p.match ? `[${p.text}]` : p.text)).join('');

describe('markWords', () => {
  it('marks every word of the query, whatever its case', () => {
    assert.equal(show('The Moons of Jupiter: 95 moons', 'moons jupiter'), 'The [Moons] of [Jupiter]: 95 [moons]');
  });

  it('marks the longest word where two overlap', () => {
    assert.equal(show('moons', 'moon moons'), '[moons]');
  });

  it('takes punctuation literally', () => {
    assert.equal(show('is a.b (c++) axb?', 'a.b c++ ('), 'is [a.b] [(][c++]) axb?');
  });

  it('leaves the text alone when nothing matches or nothing was asked', () => {
    assert.deepEqual(markWords('plain', 'zzz'), [{ text: 'plain', match: false }]);
    assert.deepEqual(markWords('plain', '  '), [{ text: 'plain', match: false }]);
    assert.deepEqual(markWords('', 'a'), []);
  });
});
