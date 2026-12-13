import assert from 'node:assert/strict';
import { test } from 'node:test';
import { accepts, splitHolders } from './generate.mjs';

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

test('the copyright lines at the head of a text are lifted out', () => {
  const { holders, body } = splitHolders(
    'MIT License\n\nCopyright (c) 2019 A\nCopyright (c) <year> <copyright holders>\nAll rights reserved.\n\nPermission is hereby granted.\nCopyright (c) in the body stays.\n'
  );
  assert.deepEqual(holders, ['Copyright (c) 2019 A']);
  assert.equal(
    body,
    'Permission is hereby granted.\nCopyright (c) in the body stays.'
  );
});

test('the Apache appendix goes, and its filled-in copyright line is kept', () => {
  const { holders, body } = splitHolders(
    'Apache License\nTerms.\n\nEND OF TERMS AND CONDITIONS\n\nAPPENDIX\n   Copyright [yyyy] [name of copyright owner]\n   Copyright 2020 B\n'
  );
  assert.deepEqual(holders, ['Copyright 2020 B']);
  assert.equal(body, 'Terms.\n\nEND OF TERMS AND CONDITIONS');
});

test('a licence quoted from a source header loses its markers and the code', () => {
  const { holders, body } = splitHolders(
    '// Copyright 2018 C.\n//\n// Permission to use.\n\n//! Docs.\nfn main() {}\n'
  );
  assert.deepEqual(holders, ['Copyright 2018 C.']);
  assert.equal(body, 'Permission to use.');
});
