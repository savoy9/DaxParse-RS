import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { DaxDocument, diagnosticCatalog, formatDiagnostics, init, lex, parse } from '@daxparse/wasm';

await init();
const catalog = new URL('../../../fixtures/messages.tsv', import.meta.url);
const rows = (await readFile(catalog, 'utf8')).trimEnd().split('\n').slice(1);
const defaults = rows.map(row => {
    const [code, severity, message] = row.split('\t');
    return { code, severity, message };
});

test('catalog matches the pinned defaults and is detached from formatted results', () => {
    const snapshot = diagnosticCatalog();
    assert.deepEqual(snapshot.slice(0, defaults.length), defaults);
    assert.deepEqual(snapshot.slice(defaults.length).map(d => d.code), ['DAXP1207', 'DAXP1208', 'DAXP1209']);
    snapshot[0].message = 'changed';
    const source = '(x: Mystery) => x';
    const result = parse(source, { sourceKind: 'UdfBody' });
    assert.ok(result.valid);
    assert.deepEqual(formatDiagnostics(source, result.diagnostics), [{
        code: 'DAXP1063', severity: 'Warning', message: 'Unrecognized parameter type hint.',
        start: 4, length: 7, line: 1, column: 5, endLine: 1, endColumn: 12, excerpt: null,
    }]);
    assert.deepEqual(diagnosticCatalog().slice(0, defaults.length), defaults);
});

function position(source, offset) {
    const lines = source.slice(0, offset).split(/\r\n|[\r\n\u0085\u2028\u2029]/);
    return [lines.length, lines.at(-1).length + 1];
}

test('all scalar prefixes preserve ordered diagnostics, EOF insertions and UTF-16 ranges', () => {
    const doc = new DaxDocument('');
    try {
        for (const sample of [
            'VAR Revenue = SUM(Sales[Amount])\r\nDIVIDE(Revenue, [Orders])',
            'IF("😀", F(😀, "oops\r\nλ',
            'SUM(\'Sales😀\'[Amount]) + ',
            '/*a\r\nb\u0085\u2028\u2029😀',
        ]) {
            let source = '';
            for (const scalar of ['', ...sample]) {
                source += scalar;
                doc.update(source);
                const raw = doc.diagnostics();
                const expected = parse(source).diagnostics;
                const details = formatDiagnostics(doc.render(), raw, { includeExcerpt: true });
                assert.deepEqual(raw, expected);
                assert.deepEqual(details, expected.map(d => {
                    const [line, column] = position(source, d.start);
                    const [endLine, endColumn] = position(source, d.start + d.length);
                    const message = defaults.find(entry => entry.code === d.code).message;
                    const left = Math.max(0, d.start - 40);
                    return {
                        ...d, line, column, endLine, endColumn, message,
                        excerpt: {
                            start: left, text: source.slice(left, d.start + d.length + 40),
                            highlight: { start: d.start - left, length: d.length },
                        },
                    };
                }), source);
            }
        }
    } finally { doc.free(); }
});

test('bounded lexer excerpts round both cuts inward without truncating the original range', () => {
    const source = '😀' + ' '.repeat(39) + '"' + 'x'.repeat(118) + '😀';
    const details = formatDiagnostics(source, lex(source).diagnostics, { includeExcerpt: true });
    assert.deepEqual(details.map(d => d.code), ['DAXL1001', 'DAXL1002']);
    assert.equal(details[1].length, 121);
    assert.deepEqual(details[1].excerpt, {
        start: 2, text: source.slice(2, -2), highlight: { start: 39, length: 119 },
    });
});

test('formatting rejects invalid ranges and unexpected defaults', () => {
    const [d] = lex('😀').diagnostics;
    for (const override of [{ start: 1, length: 0 }, { length: 1 }, { length: 3 },
        { start: 1, length: 0xffffffff }, { code: 'unknown' }, { severity: 'Warning' }]) {
        assert.throws(() => formatDiagnostics('😀', [{ ...d, ...override }]), RangeError);
    }
    assert.throws(() => formatDiagnostics('\ud800', []), TypeError);
});
