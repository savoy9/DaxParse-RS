import { init, parse } from '@daxparse/wasm';
import wasmUrl from '@daxparse/wasm/wasm?url';

const response = await fetch(wasmUrl);
if (!response.ok) throw new Error(`WASM download: ${response.status}`);
await init(await response.arrayBuffer());
const report = parse('SUM(T[X])', { sourceKind: 'Measure' });
document.querySelector('output').textContent = report.valid
    ? 'Valid measure'
    : JSON.stringify(report.diagnostics);
