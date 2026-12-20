import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

export const query = { sourceKind: 'Query' };

export function* inputs() {
    yield ['built-in', 'DEFINE VAR x = 2\nEVALUATE ROW("😃", /* keep */ [Price] * x)'];
    const dir = process.env.SPACEPARTS_DIR ?? (process.platform === 'win32'
        ? 'F:\\dax-interact\\tests\\DaxInteract.Tests\\Fixtures'
        : '/mnt/f/dax-interact/tests/DaxInteract.Tests/Fixtures');
    if (!process.env.SPACEPARTS_DIR && !existsSync(dir)) return;
    const files = readdirSync(dir).filter(name => name.endsWith('.dax')).sort();
    if (!files.length) throw new Error(`No DAX fixtures in ${dir}`);
    for (const name of files) yield [name, readFileSync(join(dir, name), 'utf8')];
}

export function rewrite(doc, source) {
    doc.update(source);
    if (!doc.valid()) throw new Error('Invalid original query');
    const ref = doc.references().find(r => r.kind === 'Column' || r.kind === 'Measure');
    if (!ref || doc.nodeAtUtf16(ref.start).containsRecovery) throw new Error('No valid target');
    doc.applyEdits([{ ...ref, replacement: '[NewValue]' }]);
    if (!doc.valid()) throw new Error('Invalid rewritten query');
    return doc.render();
}
