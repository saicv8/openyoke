import test from 'node:test';
import assert from 'node:assert/strict';
import { splitModel, truncate } from '../../static/js/util.js';

test('truncate flattens whitespace and marks what it cut', () => {
  assert.equal(truncate('  two\n\n words ', 20), 'two words');
  assert.equal(truncate('exact', 5), 'exact');
  assert.equal(truncate('longer', 5), 'longe…');
  assert.equal(truncate(null, 5), '');
});

test('splitModel takes only the first segment, and only a known provider', () => {
  assert.deepEqual(splitModel('anthropic:claude-x'), { provider: 'anthropic', id: 'claude-x' });
  assert.deepEqual(splitModel('ollama:llama3.2:1b'), { provider: 'ollama', id: 'llama3.2:1b' });
});

test('a model from before providers were tagged is an Ollama one', () => {
  assert.deepEqual(splitModel('llama3.2:1b'), { provider: 'ollama', id: 'llama3.2:1b' });
  assert.deepEqual(splitModel('llama3'), { provider: 'ollama', id: 'llama3' });
});

test('no model is no provider', () => {
  assert.deepEqual(splitModel('  '), { provider: '', id: '' });
  assert.deepEqual(splitModel(undefined), { provider: '', id: '' });
});
