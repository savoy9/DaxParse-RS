const assert = require('node:assert/strict');
const { test } = require('node:test');
const { highlight } = require('./pkg/downstream_wasm.js');

test('mark only uses of the outer variable in RETURN', () => {
    assert.equal(highlight('VAR x = 1 VAR y = x RETURN X'), '/*use*/X');
    assert.equal(
        highlight('VAR X = 1 RETURN F("😀", VAR x = X + 1 RETURN x,, X)'),
        'F("😀", VAR x = /*use*/X + 1 RETURN x,, /*use*/X)',
    );
});

test('keep division distinct from the inserted comment', () => {
    assert.equal(highlight('VAR x = 1 RETURN 1/x + 2'), '1/ /*use*/x + 2');
});

test('report default diagnostic text', () => {
    assert.throws(() => highlight('VAR x = 1'), /^DAXP1080: RETURN expected after the variable declarations\.$/);
});
