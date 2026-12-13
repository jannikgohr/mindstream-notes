import assert from 'node:assert/strict';
import { test } from 'node:test';
import { accepts } from './generate.mjs';

test('a choice passes when one side is accepted', () => {
  assert.equal(accepts('MIT OR GPL-3.0-or-later'), true);
  assert.equal(accepts('(MPL-2.0 OR Apache-2.0)'), true);
  assert.equal(accepts('GPL-2.0-only OR GPL-3.0-only'), false);
});

test('a conjunction needs every part accepted', () => {
  assert.equal(accepts('MIT AND Zlib'), true);
  assert.equal(accepts('MIT AND GPL-3.0-only'), false);
  assert.equal(accepts('(MIT AND Zlib) OR GPL-3.0-only'), true);
  assert.equal(accepts('(MIT) OR (Apache-2.0)'), true);
});

test('an exception must be accepted together with its licence', () => {
  assert.equal(accepts('Apache-2.0 WITH LLVM-exception'), true);
  assert.equal(accepts('MIT WITH Classpath-exception-2.0'), false);
});

test('anything that is not an SPDX expression fails', () => {
  assert.equal(accepts('Public Domain'), false);
  assert.equal(accepts('SEE LICENSE IN LICENSE'), false);
  assert.equal(accepts('(MIT'), false);
  assert.equal(accepts(''), false);
});
