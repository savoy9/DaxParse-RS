import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { init, validate } from '@daxparse/wasm';

test('Node initializes local bytes once without loading fetch and retries on failure', async t => {
    for (const name of ['Request', 'Response']) {
        const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
        t.after(() => {
            if (descriptor) Object.defineProperty(globalThis, name, descriptor);
            else delete globalThis[name];
        });
        Object.defineProperty(globalThis, name, {
            configurable: true,
            get() { throw new Error(`Unexpected ${name} access`); },
        });
    }
    await assert.rejects(init(new Uint8Array()), WebAssembly.CompileError);
    const bytes = await readFile(new URL(import.meta.resolve('@daxparse/wasm/wasm')));
    const pending = init(bytes);
    assert.equal(init(), pending);
    await pending;
    assert.equal(validate('SUM([Price])'), true);
});
