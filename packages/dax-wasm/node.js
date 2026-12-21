import { readFile } from 'node:fs/promises';
import { initSync } from './pkg/dax_wasm.js';
import { init as initialize } from './dist/index.js';
export * from './dist/index.js';

let pending;
export function init(bytes) {
    return pending ??= (async () => {
        // Compile asynchronously without triggering wasm-bindgen's Request/Response
        // checks, which load Node's fetch implementation even for local bytes.
        const input = bytes ?? await readFile(new URL('./pkg/dax_wasm_bg.wasm', import.meta.url));
        const module = await WebAssembly.compile(input);
        initSync({ module });
        // The typed wrapper now sees the already initialized bindings.
        await initialize(input);
    })().catch(error => {
        pending = undefined;
        throw error;
    });
}
