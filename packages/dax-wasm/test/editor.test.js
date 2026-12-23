import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {init, DaxDocument} from '@daxparse/wasm';

await init();
function cases(name) {
    return readFileSync(new URL(`../../../fixtures/editor-${name}.tsv`, import.meta.url), 'utf8')
        .trimEnd().split(/\r?\n/).map(line => line.replaceAll('\\r\\n', '\r\n').split('\t'));
}

test('caret gaps', () => {
    const doc = new DaxDocument('');
    try {
        for (const [marked, confidence, expected] of cases('calls')) {
            const source = marked.replace('|', '');
            doc.update(source);
            const c = doc.cursor(marked.indexOf('|'));
            const result = c.calls();
            assert.equal(result.confidence, confidence);
            const rows = result.value.map(({callee: {start, length}, position, slot}) =>
                `${source.slice(start, start+length)}:${position}:${slot ?? '-'}`);
            assert.equal(rows.join(',') || '-', expected);
            for (let i = 0; i <= source.length; i++) {
                if (source.codePointAt(i-1) > 0xffff) assert.throws(() => doc.cursor(i), {code: 'InvalidRange'});
                else doc.cursor(i).neighbors();
            }
            doc.update(source);
            assert.throws(() => c.calls(), {code: 'StaleRevision'});
        }
    } finally { doc.free(); }
});
