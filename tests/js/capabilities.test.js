// Unit tests for static/js/capabilities.js.
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { capabilityLabels, formatTokens } from '../../static/js/capabilities.js';

describe('formatTokens', () => {
  it('reads whole multiples of 1024 in binary units', () => {
    assert.equal(formatTokens(4096), '4K');
    assert.equal(formatTokens(131072), '128K');
    assert.equal(formatTokens(1048576), '1M');
    assert.equal(formatTokens(2097152), '2M');
  });

  it('reads other counts in decimal units', () => {
    assert.equal(formatTokens(200000), '200K');
    assert.equal(formatTokens(16385), '16K');
    assert.equal(formatTokens(1047576), '1M');
    assert.equal(formatTokens(1500000), '1.5M');
  });

  it('reads a round decimal count in decimal units, even when it is whole 1024s', () => {
    // 128,000 = 125 × 1024, and OpenAI quotes it as 128K.
    assert.equal(formatTokens(128000), '128K');
    assert.equal(formatTokens(1024000), '1M');
  });

  it('leaves small counts as they are', () => {
    assert.equal(formatTokens(512), '512');
  });
});

describe('capabilityLabels', () => {
  it('names what the model can do, in a fixed order', () => {
    const capabilities = {
      vision: true,
      pdf: true,
      tools: true,
      thinking: true,
      contextWindow: 131072,
      maxOutput: 8192,
    };
    assert.deepEqual(capabilityLabels(capabilities), [
      'Vision',
      'PDF',
      'Tools',
      'Thinking',
      '128K context',
    ]);
  });

  it('leaves out what is false or unknown', () => {
    const capabilities = {
      vision: false,
      pdf: false,
      tools: true,
      thinking: false,
      contextWindow: null,
      maxOutput: null,
    };
    assert.deepEqual(capabilityLabels(capabilities), ['Tools']);
  });

  it('has nothing to say without capabilities', () => {
    assert.deepEqual(capabilityLabels(undefined), []);
    assert.deepEqual(capabilityLabels({}), []);
  });
});
