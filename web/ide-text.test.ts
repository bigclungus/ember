import { test } from 'node:test';
import assert from 'node:assert/strict';
import { textChange, textPosition } from './ide-text.js';

test('native selection offsets use UTF-16 columns and normalized newlines', () => {
  const text = 'a\n📁x\n';
  assert.deepEqual(textPosition(text, 0), { lineNumber: 1, column: 1 });
  assert.deepEqual(textPosition(text, 4), { lineNumber: 2, column: 3 });
  assert.deepEqual(textPosition(text, text.length), { lineNumber: 3, column: 1 });
});

test('a native paste replaces just the selected lines, retaining surrounding code', () => {
  assert.deepEqual(textChange('abc\nold\ncode\nend', 'abc\nnew\nend'), {
    start: { lineNumber: 2, column: 1 },
    end: { lineNumber: 3, column: 5 },
    text: 'new',
  });
  assert.deepEqual(textChange('a\n', 'a\nb'), {
    start: { lineNumber: 2, column: 1 },
    end: { lineNumber: 2, column: 1 },
    text: 'b',
  });
  assert.deepEqual(textChange('abc', ''), {
    start: { lineNumber: 1, column: 1 },
    end: { lineNumber: 1, column: 4 },
    text: '',
  });
});

test('native edits never replace half of an emoji', () => {
  for (const replacement of ['😁', '🈀']) {
    assert.deepEqual(textChange('x😀y', 'x' + replacement + 'y'), {
      start: { lineNumber: 1, column: 2 },
      end: { lineNumber: 1, column: 4 },
      text: replacement,
    });
  }
});
