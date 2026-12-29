import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { format, init, validate } from '../dist/index.js';

test('browser entry accepts bundled bytes and can retry after failed initialization', async () => {
    assert.throws(() => validate('1'), /init/);
    await assert.rejects(init(new Uint8Array(0)), WebAssembly.CompileError);
    const bytes = await readFile(new URL(import.meta.resolve('@daxparse/wasm/wasm')));
    await init(bytes);
    assert.equal(validate('SUM([Price])'), true);
    assert.equal(format('sum([Price])', {knownFunctions: ['SUM']}), 'SUM ( [Price] )');
});
