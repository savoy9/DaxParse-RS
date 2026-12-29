import { DaxDocument, format, init, type FormatOptions } from '@daxparse/wasm';

await init();
const source = 'var x=sum(T[C]) return x+1';
const doc = new DaxDocument(source, {sourceKind: 'Measure'});
try {
    const style: FormatOptions = {knownFunctions: ['SUM'], compactParentheses: true};
    const result = doc.format(style);
    if (result !== 'VAR x = SUM(T[C])\nRETURN\n    x + 1' ||
        result !== format(source, {sourceKind: 'Measure', ...style}) || doc.source !== source) {
        throw new Error('Expected identical formatting without updating the document');
    }
    console.log(result);
} finally { doc.free(); }
