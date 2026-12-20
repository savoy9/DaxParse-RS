/// <reference lib="esnext.disposable" preserve="true" />
import initialize, * as wasm from '../pkg/dax_wasm.js';

let ready = false;

/** Load the bundled module once, or provide the WASM bytes directly. */
export async function init(bytes?: Uint8Array | ArrayBuffer): Promise<void> {
    await initialize({ module_or_path: bytes ?? new URL('../pkg/dax_wasm_bg.wasm', import.meta.url) });
    ready = true;
}

const kinds = [
    'Expression', 'Measure', 'CalculatedColumn', 'CalculatedTable', 'CalculationItem',
    'FormatStringExpression', 'RowLevelSecurity', 'DetailRows', 'DataCoverage', 'UdfBody',
    'Query', 'VisualCalculation', 'FormulaDefinition',
] as const;
export type SourceKind = typeof kinds[number];
export interface ParseOptions {
    sourceKind?: SourceKind;
    allowLeadingEquals?: boolean;
    maxDepth?: number;
}
/** Zero-based UTF-16 code units in the original buffer. */
export interface Span { start: number; length: number }
export interface TextEdit extends Span { replacement: string }
export interface Diagnostic extends Span {
    code: string;
    severity: 'Hidden' | 'Info' | 'Warning' | 'Error';
    /** One-based line and UTF-16 column. */
    line: number;
    column: number;
}
export interface ParseResult { valid: boolean; diagnostics: Diagnostic[] }
export interface Reference extends Span {
    kind: 'Table' | 'Column' | 'Measure' | 'Function' | 'Variable' | 'Parameter';
    name: string;
    qualifier?: string;
}
export interface SyntaxNode extends Span {
    kind: string;
    fullStart: number;
    fullLength: number;
    containsDiagnostics: boolean;
    containsRecovery: boolean;
}
export interface Directive extends Span { text: string }
export interface Token extends Span {
    kind: string;
    kindId: number;
    isTerminated: boolean;
    isTerminalRecovery: boolean;
    valueText: string;
}
export interface LexResult { tokens: Token[]; diagnostics: Diagnostic[] }
export interface SyntaxFacts extends Token {
    isKeyword: boolean;
    isIdentifier: boolean;
    isLiteral: boolean;
    isBinaryOperator: boolean;
    isPrefixUnaryOperator: boolean;
    isRightAssociative: boolean;
    binaryPrecedence: number;
}

function text(value: string): string {
    if (!ready) throw new Error('Call await init() before using DAX');
    // TextEncoder silently replaces lone surrogates, breaking lossless editing.
    if (typeof value !== 'string' || /[\uD800-\uDFFF]/u.test(value)) {
        throw new TypeError('Expected a well-formed UTF-16 string');
    }
    return value;
}

function unit(value: number): number {
    if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) {
        throw new RangeError('Expected an unsigned 32-bit UTF-16 offset or length');
    }
    return value;
}

// wasm-bindgen throws Rust Result::Err(String) as a JS string.
function checked<T>(operation: () => T): T {
    try { return operation(); } catch (error) {
        if (typeof error === 'string') throw new RangeError(error);
        throw error;
    }
}

function pack(edits: readonly TextEdit[], single?: Uint32Array): [Uint32Array, string] {
    if (!Array.isArray(edits)) throw new TypeError('Expected an array of edits');
    const count = edits.length;
    const ranges = count === 1 && single ? single : new Uint32Array(3 * count);
    let replacements = '';
    for (let i = 0; i < count; i++) {
        const { start, length, replacement } = edits[i];
        ranges[3 * i] = unit(start);
        ranges[3 * i + 1] = unit(length);
        replacements += text(replacement);
        ranges[3 * i + 2] = unit(replacements.length);
    }
    return [ranges, replacements];
}

export function applyEdits(source: string, edits: readonly TextEdit[]): string {
    const [ranges, replacements] = pack(edits);
    return checked(() => wasm.apply_edits(text(source), ranges, replacements));
}

function parseArgs(source: string, {
    sourceKind = 'Expression', allowLeadingEquals = false, maxDepth = 256,
}: ParseOptions = {}) {
    const kind = kinds.indexOf(sourceKind);
    if (kind < 0) throw new RangeError('Unknown DAX source kind');
    if (!Number.isInteger(maxDepth) || maxDepth < 0 || maxDepth > 256) {
        throw new RangeError('maxDepth must be an integer in 0..256');
    }
    if (typeof allowLeadingEquals !== 'boolean') throw new TypeError('Expected a boolean');
    return [text(source), kind, allowLeadingEquals, maxDepth] as const;
}

export class DaxDocument {
    #handle?: wasm.DaxDocument;
    #singleEdit?: Uint32Array;

    constructor(source: string, options?: ParseOptions) {
        this.#handle = new wasm.DaxDocument(...parseArgs(source, options));
    }

    get #doc(): wasm.DaxDocument {
        if (!this.#handle) throw new Error('DaxDocument has been freed');
        return this.#handle;
    }
    free(): void {
        this.#handle?.free();
        this.#handle = undefined;
    }
    update(source: string): void { this.#doc.update(text(source)); }
    applyEdits(edits: readonly TextEdit[]): void {
        const [ranges, replacements] = pack(edits, this.#singleEdit);
        if (ranges.length === 3) this.#singleEdit = ranges;
        checked(() => this.#doc.apply_edits(ranges, replacements));
    }
    render(): string { return this.#doc.render(); }
    valid(): boolean { return this.#doc.valid(); }
    diagnostics(): Diagnostic[] { return JSON.parse(this.#doc.diagnostics()); }
    references(): Reference[] { return JSON.parse(this.#doc.references()); }
    nodeAtUtf16(offset: number): SyntaxNode {
        return JSON.parse(checked(() => this.#doc.node_at_utf16(unit(offset))));
    }
    syntaxFacts(offset: number): SyntaxFacts {
        return JSON.parse(checked(() => this.#doc.syntax_facts(unit(offset))));
    }
    precedingDirective(offset: number, marker = '@'): Directive | undefined {
        const result = checked(() => this.#doc.preceding_directive(unit(offset), text(marker)));
        return result === undefined ? undefined : JSON.parse(result);
    }
}

export interface DaxDocument extends Disposable {}
if (Symbol.dispose) DaxDocument.prototype[Symbol.dispose] = DaxDocument.prototype.free;

export function parse(source: string, options?: ParseOptions): ParseResult {
    return JSON.parse(wasm.parse(...parseArgs(source, options)));
}
export function validate(source: string, options?: ParseOptions): boolean {
    return wasm.validate(...parseArgs(source, options));
}
export function references(source: string, options?: ParseOptions): Reference[] {
    const doc = new DaxDocument(source, options);
    try { return doc.references(); } finally { doc.free(); }
}
export function lex(source: string): LexResult { return JSON.parse(wasm.lex(text(source))); }
/** Facts for the first token, or EOF for trivia-only input. */
export function syntaxFacts(source: string): SyntaxFacts {
    return JSON.parse(wasm.syntax_facts(text(source)));
}
export function stripComments(source: string): string { return checked(() => wasm.strip_comments(text(source))); }
function identifier(value: string): string {
    if (/[\r\n\u0085\u2028\u2029]/u.test(text(value))) {
        throw new RangeError('DAX identifiers cannot contain line breaks');
    }
    return value;
}
export function quoteTableName(value: string): string { return wasm.quote_table_name(identifier(value)); }
export function quoteBracketedName(value: string): string { return wasm.quote_bracketed_name(identifier(value)); }
export function quoteStringLiteral(value: string): string { return wasm.quote_string_literal(text(value)); }
