import assert from 'node:assert/strict';
import test from 'node:test';
import {
    init, parse, validate, DaxDocument, lex, references, syntaxFacts, stripComments,
    quoteTableName, quoteBracketedName, quoteStringLiteral,
} from '@daxparse/wasm';

await Promise.all([init(), init()]);

test('one-shot invalid options retain their original range errors', () => {
    for (const read of [parse, validate, references]) {
        assert.throws(() => read('1', {maxDepth: '1'}), RangeError);
        assert.throws(() => read('1', {sourceKind: 1}), RangeError);
    }
});

test('one-shot validation and diagnostics match retained documents', () => {
    for (const [source, options] of [
        ['f(g(1))', { maxDepth: 1 }],
        ['(x: scalar val scalar)=> x', { sourceKind: 'UdfBody' }],
        ['# EVALUATE 1', { sourceKind: 'Query' }],
        ['=1', { allowLeadingEquals: true }],
    ]) {
        const doc = new DaxDocument(source, options);
        try {
            assert.equal(validate(source, options), doc.valid());
            assert.deepEqual(parse(source, options), { valid: doc.valid(), diagnostics: doc.diagnostics() });
        } finally { doc.free(); }
    }
});

test('explicit resource management and free share the same document lifetime', () => {
    const doc = new DaxDocument('1');
    doc[Symbol.dispose]();
    assert.throws(() => doc.valid(), /freed/);
    doc.free();
});

test('packed values keep BOMs, empty qualifiers and snapshots across reads and memory growth', () => {
    const source = "[\uFEFFa]]😀] + ''[b] + [c] + 'O''Brien'[a]]b]";
    const doc = new DaxDocument(source);
    const other = new DaxDocument('1 + ');
    const expected = [
        { start: 0, length: 8, kind: 'Measure', name: '\uFEFFa]😀' },
        { start: 11, length: 5, kind: 'Column', name: 'b', qualifier: '' },
        { start: 19, length: 3, kind: 'Measure', name: 'c' },
        { start: 25, length: 16, kind: 'Column', name: 'a]b', qualifier: "O'Brien" },
    ];
    const refs = doc.references();
    const tokens = lex(source).tokens;
    const diagnostics = other.diagnostics();
    try {
        assert.equal(doc.syntaxFacts(0).valueText, '\uFEFFa]😀');
        other.update('SUM(' + '[😀],'.repeat(10000) + '[end])');
        assert.equal(other.references().at(-1).name, 'end');
        assert.deepEqual(other.diagnostics(), []);
        assert.deepEqual(doc.references(), expected);
        doc.update('');
        assert.deepEqual(doc.references(), []);
    } finally {
        doc.free();
        other.free();
    }
    assert.deepEqual(refs, expected);
    assert.deepEqual(tokens.map(t => t.valueText), ['\uFEFFa]😀', '+', '', 'b', '+', 'c', '+', "O'Brien", 'a]b', '']);
    assert.deepEqual(diagnostics, parse('1 + ').diagnostics);
});

test('comment removal fails closed when lexical limits hide remaining comments', () => {
    const src = '// intro\n1//' + 'x'.repeat(1_048_576) + '\n// tail';
    assert.throws(() => stripComments(src), /DAXL1007/);
});

test('only string literals can quote line breaks', () => {
    for (const eol of ['\r', '\n', '\u0085', '\u2028', '\u2029']) {
        const name = `a${eol}b`;
        assert.throws(() => quoteTableName(name), RangeError);
        assert.throws(() => quoteBracketedName(name), RangeError);
        assert.equal(validate(quoteStringLiteral(name)), true);
    }
});

test('diagnostics follow UTF-16 columns and the current document revision', () => {
    const text = '// hi\r\n"😀" + ';
    const diagnostics = [
        { start: 13, length: 0, code: 'DAXP1001', severity: 'Error', line: 2, column: 7 },
    ];
    assert.deepEqual(parse(text), { valid: false, diagnostics });
    const doc = new DaxDocument(text);
    try {
        assert.deepEqual(doc.diagnostics(), diagnostics);
        assert.equal(doc.valid(), false);
        doc.update('=1');
        assert.equal(doc.diagnostics()[0].line, 1);
        assert.equal(validate('=1', { allowLeadingEquals: true }), true);
        doc.update('1');
        assert.equal(doc.valid(), true);
        assert.deepEqual(doc.diagnostics(), []);
        assert.equal(doc.render(), '1');
    } finally {
        doc.free();
    }
    doc.free();
    assert.throws(() => doc.render(), /freed/);
});

test('a variation is inspectable without adding a measure reference', () => {
    const src = "TOTALYTD([Sales], 'Date'[Date].[Date])";
    const doc = new DaxDocument(src);
    try {
        assert.deepEqual(doc.diagnostics(), []);
        const dot = src.indexOf('.');
        assert.equal(doc.nodeAtUtf16(dot).kind, 'VariationExpression');
        assert.equal(doc.syntaxFacts(dot + 1).valueText, 'Date');
        assert.deepEqual(doc.references(), [
            { start: 0, length: 8, kind: 'Function', name: 'TOTALYTD' },
            { start: 9, length: 7, kind: 'Measure', name: 'Sales' },
            { start: 18, length: 12, kind: 'Column', name: 'Date', qualifier: 'Date' },
        ]);
        assert.deepEqual(references(src), doc.references());
    } finally { doc.free(); }
});

test('inspection uses original spans, decoded names and attached comments', () => {
    const src = "// @filter\r\nSUM('😃'[Cost])";
    const doc = new DaxDocument(src);
    try {
        assert.deepEqual(doc.references(), [
            { start: 12, length: 3, kind: 'Function', name: 'SUM' },
            { start: 16, length: 10, kind: 'Column', name: 'Cost', qualifier: '😃' },
        ]);
        assert.deepEqual(references(src), doc.references());
        assert.deepEqual(doc.nodeAtUtf16(13), {
            kind: 'IdentifierName', start: 12, length: 3, fullStart: 0, fullLength: 15,
            containsDiagnostics: false, containsRecovery: false,
        });
        assert.equal(doc.nodeAtUtf16(src.length).kind, 'ExpressionCompilationUnit');
        assert.deepEqual(doc.precedingDirective(12, '@filter'), { start: 0, length: 10, text: '// @filter' });
        assert.equal(doc.precedingDirective(12, '@other'), undefined);
        assert.equal(doc.syntaxFacts(20).valueText, 'Cost');
        for (const offset of [18, -1, 28, NaN, Infinity, 2 ** 32, 1.5]) {
            assert.throws(() => doc.nodeAtUtf16(offset), RangeError);
            assert.throws(() => doc.precedingDirective(offset), RangeError);
            assert.throws(() => doc.syntaxFacts(offset), RangeError);
        }
        doc.update('');
        assert.equal(doc.nodeAtUtf16(0).containsRecovery, true);
        assert.equal(doc.syntaxFacts(0).kind, 'EndOfFileToken');
        assert.deepEqual(doc.references(), []);
    } finally { doc.free(); }
});

test('lexing, quoting and stripping preserve escaped values and non-comment text', () => {
    const value = '😀"\u0001\t\\//x';
    assert.equal(quoteTableName("It's"), "'It''s'");
    assert.equal(quoteBracketedName('a]b'), '[a]]b]');
    assert.equal(quoteStringLiteral('a"b'), '"a""b"');
    const src = quoteStringLiteral(value);
    assert.equal(stripComments(`/*😃*/${src}// tail`), src);
    const result = lex(`${src} + [a]]b]`);
    assert.deepEqual(result.diagnostics, []);
    assert.equal(result.tokens[0].valueText, value);
    assert.equal(result.tokens[2].start, src.length + 3);
    assert.equal(result.tokens[2].valueText, 'a]b');
    assert.equal(lex('"x').diagnostics[0].code, 'DAXL1002');
    assert.equal(lex('"x').tokens[0].isTerminated, false);
    assert.equal(syntaxFacts('^').isRightAssociative, true);
    assert.equal(syntaxFacts('VAR').isKeyword, true);
    assert.throws(() => lex('\ud800'), TypeError);
    assert.throws(() => parse('\udfff'), TypeError);
    assert.throws(() => parse('1', { sourceKind: 'Other' }), RangeError);
    assert.throws(() => parse('1', { maxDepth: 257 }), RangeError);
    assert.ok(parse('('.repeat(500) + '1' + ')'.repeat(500)).diagnostics.some(d => d.code === 'DAXP1007'));
});
