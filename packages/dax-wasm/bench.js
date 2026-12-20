import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { gzipSync, brotliCompressSync } from 'node:zlib';
import { inputs, query, rewrite } from './test/workload.js';

const start = performance.now();
const { init, DaxDocument } = await import('@daxparse/wasm');
const supplied = process.argv[2] === '--bytes'
    ? readFileSync(new URL('./pkg/dax_wasm_bg.wasm', import.meta.url)) : undefined;
const imported = performance.now();
await init(supplied);
const ready = performance.now();
if (process.argv[2] === '--cold' || supplied) {
    console.log(JSON.stringify([ready - imported, ready - start]));
} else {
    console.log(`Node ${process.version}, ${process.platform} ${process.arch}`);
    const total = [0, 0, 0];
    console.log('asset,raw_bytes,gzip_bytes,brotli_bytes');
    for (const path of ['pkg/dax_wasm_bg.wasm', 'pkg/dax_wasm.js', 'dist/index.js', 'node.js']) {
        const data = readFileSync(new URL(path, import.meta.url));
        const sizes = [data.length, gzipSync(data, { level: 9 }).length, brotliCompressSync(data).length];
        if (path !== 'node.js') sizes.forEach((n, i) => total[i] += n);
        console.log(`${path},${sizes}`);
    }
    console.log(`browser_total,${total}`);
    const measure = mode => Array.from({ length: 15 }, () => JSON.parse(
        execFileSync(process.execPath, [process.argv[1], mode], { encoding: 'utf8' }),
    ));
    const cold = measure('--cold');
    console.log('case,p50_ms,p95_ms');
    report('compile+instantiate', measure('--bytes').map(row => row[0]));
    report('read+init', cold.map(row => row[0]));
    report('import+init', cold.map(row => row[1]));
    for (const [name, source] of inputs()) {
        const doc = new DaxDocument(source, query);
        try {
            for (let i = 0; i < 1200; i++) rewrite(doc, source);
            const samples = new Float64Array(5000);
            for (let i = 0; i < samples.length; i++) {
                const t = performance.now();
                rewrite(doc, source);
                samples[i] = performance.now() - t;
            }
            report(name, samples);
        } finally { doc.free(); }
    }
    console.log('Reported .NET 9 WASM reference (not rerun): 5.34/2.08/1.71 MB, 139 ms init, 0.73–2.09 ms warm.');
}

function report(name, samples) {
    samples.sort((a, b) => a - b);
    const p = fraction => samples[Math.ceil(samples.length * fraction) - 1].toFixed(6);
    console.log(`${name},${p(.5)},${p(.95)}`);
}
