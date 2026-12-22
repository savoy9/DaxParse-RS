import { init, validate, references, applyEdits, parse, formatDiagnostics } from '@daxparse/wasm';

export async function check(bytes) {
    await init(bytes);
    const source = '/*\u{1f600}*/ [x]';
    const [ref] = references(source);
    if (!validate(source) || validate('SUM(') || ref.start !== 7 || ref.length !== 3 ||
        applyEdits(source, [{ ...ref, replacement: '[y]' }]) !== '/*\u{1f600}*/ [y]') {
        throw new Error('Packed module failed syntax or UTF-16 edit check');
    }
    const broken = 'VAR Revenue = SUM(Sales[Amount])\r\nDIVIDE(Revenue, [Orders])';
    const issues = formatDiagnostics(broken, parse(broken).diagnostics, { includeExcerpt: true });
    const missing = issues.find(d => d.code === 'DAXP1080');
    if (!missing?.excerpt || missing.message !== 'RETURN expected after the variable declarations.') {
        throw new Error('Packed module failed diagnostic formatting check');
    }
}
