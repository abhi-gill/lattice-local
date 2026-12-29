import { test } from 'node:test';
import assert from 'node:assert/strict';
import { generate, SCENARIOS } from './make-manifest.mjs';

const art = {
  target: 'darwin-aarch64',
  v1: { url: 'http://127.0.0.1:8787/0.0.1/a.tar.gz', signature: 'SIG-V1' },
  v2: { url: 'http://127.0.0.1:8787/0.0.2/a.tar.gz', signature: 'SIG-V2' },
  legacy: { url: 'http://127.0.0.1:8787/0.0.1/legacy/a.tar.gz', signature: 'SIG-LEGACY' },
  wrong: { url: 'http://127.0.0.1:8787/0.0.2/wrong/a.tar.gz', signature: 'SIG-WRONG' },
  tampered: { url: 'http://127.0.0.1:8787/0.0.2/tampered/a.tar.gz', signature: 'unused' },
};

test('five scenarios exist', () => assert.equal(SCENARIOS.length, 6));

test('happy announces 0.0.2 with v2 artifact', () => {
  const m = generate('happy', art);
  assert.equal(m.version, '0.0.2');
  assert.deepEqual(m.platforms['darwin-aarch64'], art.v2);
});

test('downgrade-signed-version pairs 9.9.9 with the 0.0.1 signature', () => {
  const m = generate('downgrade-signed-version', art);
  assert.equal(m.version, '9.9.9');
  assert.equal(m.platforms['darwin-aarch64'].signature, 'SIG-V1');
  assert.equal(m.platforms['darwin-aarch64'].url, art.v1.url);
});

test('downgrade-legacy-signature pairs 9.9.9 with the legacy-signed 0.0.1 artifact', () => {
  const m = generate('downgrade-legacy-signature', art);
  assert.equal(m.version, '9.9.9');
  assert.equal(m.platforms['darwin-aarch64'].signature, 'SIG-LEGACY');
  assert.equal(m.platforms['darwin-aarch64'].url, art.legacy.url);
});

test('honest-older announces 0.0.1', () => {
  const m = generate('honest-older', art);
  assert.equal(m.version, '0.0.1');
  assert.equal(m.platforms['darwin-aarch64'].signature, 'SIG-V1');
});

test('tampered keeps the v2 signature but points at the tampered tarball', () => {
  const m = generate('tampered', art);
  assert.equal(m.version, '0.0.2');
  assert.equal(m.platforms['darwin-aarch64'].signature, 'SIG-V2');
  assert.equal(m.platforms['darwin-aarch64'].url, art.tampered.url);
});

test('wrong-key announces 0.0.2 with the wrong-key signature', () => {
  const m = generate('wrong-key', art);
  assert.equal(m.version, '0.0.2');
  assert.equal(m.platforms['darwin-aarch64'].signature, 'SIG-WRONG');
});

test('unknown scenario throws', () => assert.throws(() => generate('nope', art)));
