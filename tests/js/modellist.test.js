// The model picker's list: where each model's prompts go, searching, and
// which model a conversation ends up using when its own isn't there.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  allModels,
  filterGroups,
  findModel,
  refOf,
  resolveModel,
  whereLabel,
} from '../../static/js/modellist.js';

const model = (provider, id, local) => ({ provider, id, local, capabilities: {} });

function groups() {
  return [
    {
      provider: 'ollama',
      label: 'Ollama',
      models: [model('ollama', 'llama3.2:1b', true), model('ollama', 'qwen3:8b', true)],
    },
    { provider: 'anthropic', label: 'Anthropic', models: [model('anthropic', 'claude-x', false)] },
    { provider: 'google', label: 'Google Gemini', models: [] },
  ];
}

test('a model is referred to as provider:id', () => {
  assert.equal(refOf(model('ollama', 'llama3.2:1b', true)), 'ollama:llama3.2:1b');
});

test('a model says whether its prompts stay on this computer', () => {
  const [ollama, anthropic] = groups();
  assert.equal(whereLabel(ollama, ollama.models[0]), 'Local');
  assert.equal(whereLabel(anthropic, anthropic.models[0]), 'Cloud · Anthropic');
  // Ollama on another machine isn't local, and is named as such.
  assert.equal(whereLabel(ollama, model('ollama', 'big', false)), 'Cloud · Ollama');
});

test('every model is listed once, in order, with its group', () => {
  assert.deepEqual(
    allModels(groups()).map((entry) => [entry.ref, entry.group.provider]),
    [
      ['ollama:llama3.2:1b', 'ollama'],
      ['ollama:qwen3:8b', 'ollama'],
      ['anthropic:claude-x', 'anthropic'],
    ]
  );
});

test('a model is found by its reference, and nothing by an unknown one', () => {
  assert.equal(findModel(groups(), 'anthropic:claude-x').model.id, 'claude-x');
  assert.equal(findModel(groups(), 'ollama:gone'), null);
  assert.equal(findModel(groups(), ''), null);
});

test('searching keeps models whose name or provider has every word', () => {
  const ids = (found) => allModels(found).map((entry) => entry.model.id);
  assert.deepEqual(ids(filterGroups(groups(), 'QWEN')), ['qwen3:8b']);
  assert.deepEqual(ids(filterGroups(groups(), 'anthropic')), ['claude-x']);
  assert.deepEqual(ids(filterGroups(groups(), 'cloud')), ['claude-x']);
  assert.deepEqual(ids(filterGroups(groups(), 'ollama 1b')), ['llama3.2:1b']);
  assert.deepEqual(ids(filterGroups(groups(), '  ')), ['llama3.2:1b', 'qwen3:8b', 'claude-x']);
});

test('groups a search empties are dropped', () => {
  assert.deepEqual(
    filterGroups(groups(), 'claude').map((group) => group.provider),
    ['anthropic']
  );
  assert.deepEqual(filterGroups(groups(), 'nothing like this'), []);
});

test("a conversation's own model is used when it's listed", () => {
  assert.deepEqual(resolveModel(groups(), 'anthropic:claude-x', 'ollama:qwen3:8b'), {
    ref: 'anthropic:claude-x',
    missing: null,
  });
});

test('a conversation with no model yet uses the last one chosen', () => {
  assert.deepEqual(resolveModel(groups(), null, 'ollama:qwen3:8b'), {
    ref: 'ollama:qwen3:8b',
    missing: null,
  });
});

test('a new conversation starts with the last model chosen, even a cloud one', () => {
  assert.deepEqual(resolveModel(groups(), '', 'anthropic:claude-x'), {
    ref: 'anthropic:claude-x',
    missing: null,
  });
});

test("a model that's gone falls back to the last one chosen when that's local, and says so", () => {
  assert.deepEqual(resolveModel(groups(), 'anthropic:gone', 'ollama:qwen3:8b'), {
    ref: 'ollama:qwen3:8b',
    missing: 'anthropic:gone',
  });
});

test("a stand-in is never a cloud model while a local one is listed", () => {
  // The conversation was local, its model is gone, and the last one chosen
  // elsewhere was a cloud model: the question stays on this computer.
  assert.deepEqual(resolveModel(groups(), 'ollama:gone', 'anthropic:claude-x'), {
    ref: 'ollama:llama3.2:1b',
    missing: 'ollama:gone',
  });
});

test('with no local model listed, the last one chosen stands in', () => {
  const cloudOnly = groups().filter((group) => group.provider !== 'ollama');
  assert.deepEqual(resolveModel(cloudOnly, 'ollama:gone', 'anthropic:claude-x'), {
    ref: 'anthropic:claude-x',
    missing: 'ollama:gone',
  });
});

test('with neither listed, the first local model is used', () => {
  assert.deepEqual(resolveModel(groups(), 'ollama:gone', 'openai:also-gone'), {
    ref: 'ollama:llama3.2:1b',
    missing: 'ollama:gone',
  });
  assert.deepEqual(resolveModel(groups(), '', 'openai:also-gone'), {
    ref: 'ollama:llama3.2:1b',
    missing: 'openai:also-gone',
  });
});

test('with no models at all there is nothing to use', () => {
  assert.deepEqual(resolveModel([], 'ollama:gone', ''), { ref: '', missing: 'ollama:gone' });
  assert.deepEqual(resolveModel([], '', ''), { ref: '', missing: null });
});
