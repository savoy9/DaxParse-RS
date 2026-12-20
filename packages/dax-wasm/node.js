import { readFile } from 'node:fs/promises';
import { init as initialize } from './dist/index.js';
export * from './dist/index.js';

let pending;
export function init(bytes) {
    return pending ??= (async () => {
        await initialize(bytes ?? await readFile(new URL('./pkg/dax_wasm_bg.wasm', import.meta.url)));
    })().catch(error => {
        pending = undefined;
        throw error;
    });
}
