using System.Collections.Concurrent;
using System.Reflection;
using Semanticus.Dax.Syntax;
using Semanticus.Dax.Syntax.Green;
using Semanticus.Dax.Text;
using Xunit;
using Xunit.Sdk;

namespace Semanticus.Dax.Tests;

public sealed record Input(string Source, DaxSourceKind SourceKind = DaxSourceKind.Expression,
    bool AllowLeadingEquals = false, int MaxDepth = 256, int MaxElements = 1_000_000,
    int MaxCandidateLen = 1_048_576);

public static class Capture
{
    // Multiple tests intentionally exercise the same input, including in parallel.
    private static readonly ConcurrentDictionary<Input, string> Cases = new();
    private static string suite = "";

    public static IEnumerable<KeyValuePair<Input, string>> Run()
    {
        Cases.Clear();
        var tests = typeof(Capture).Assembly.GetTypes()
            .Where(t => t.IsPublic && t.Name.EndsWith("Tests", StringComparison.Ordinal))
            .OrderBy(t => t.Name, StringComparer.Ordinal);
        foreach (var type in tests)
        {
            suite = type.Name[..^5];
            foreach (var method in type.GetMethods().OrderBy(m => m.Name, StringComparer.Ordinal))
            {
                if (method.GetCustomAttribute<FactAttribute>() is not { } fact) continue;
                // ParserFuzzTests.cs also holds fixed recovery and checkpoint cases.
                if (method.Name is nameof(FuzzTests.Fuzz_tiling_nothrow_progress_determinism_surrogate)
                    or nameof(ParserFuzzTests.Fuzz_totality_progress_round_trip_and_conservation)) continue;
                var rows = fact is TheoryAttribute
                    ? method.GetCustomAttributes<DataAttribute>().SelectMany(d => d.GetData(method)).ToArray()
                    : [Array.Empty<object>()];
                if (rows.Length == 0) throw new InvalidOperationException($"No data: {method.Name}");
                foreach (var row in rows)
                    method.Invoke(Activator.CreateInstance(type), row);
            }
        }
        return Cases.OrderBy(p => p.Value, StringComparer.Ordinal)
            .ThenBy(p => p.Key.Source, StringComparer.Ordinal).ThenBy(p => p.Key.SourceKind)
            .ThenBy(p => p.Key.AllowLeadingEquals).ThenBy(p => p.Key.MaxDepth)
            .ThenBy(p => p.Key.MaxElements).ThenBy(p => p.Key.MaxCandidateLen);
    }

    internal static DaxLexResult Lex(DaxSourceText source, DaxLexOptions? options = null,
        CancellationToken cancellationToken = default) => LexCore(source, options, cancellationToken, null);

    internal static DaxLexResult LexCore(DaxSourceText source, DaxLexOptions? options,
        CancellationToken cancellationToken, Action<int>? observer)
    {
        var result = DaxLexer.LexCore(source, options, cancellationToken, observer);
        options ??= DaxLexOptions.Default;
        Cases.TryAdd(new(source.Text, MaxElements: options.MaximumLexicalElementCount,
            MaxCandidateLen: options.MaximumCandidateLength), suite);
        return result;
    }

    private static void Add(string source, DaxParseOptions options) =>
        Cases.TryAdd(new(source, options.SourceKind, options.AllowLeadingEquals, options.MaximumNestingDepth), suite);

    private static DaxSyntaxTree Observe(DaxSyntaxTree tree)
    {
        Add(tree.Text.Text, tree.Options);
        return tree;
    }

    internal static DaxSyntaxTree Parse(DaxSourceText text, DaxParseOptions? options = null,
        CancellationToken cancellationToken = default) => Observe(DaxSyntaxTree.Parse(text, options, cancellationToken));
    internal static DaxSyntaxTree ParseExpression(string text, DaxParseOptions? options = null,
        CancellationToken cancellationToken = default) => Observe(DaxSyntaxTree.ParseExpression(text, options, cancellationToken));
    internal static DaxSyntaxTree ParseQuery(string text, DaxParseOptions? options = null)
        => Observe(DaxSyntaxTree.ParseQuery(text, options));
    internal static DaxSyntaxTree ParseVisualCalculation(string text, DaxParseOptions? options = null)
        => Observe(DaxSyntaxTree.ParseVisualCalculation(text, options));
    internal static DaxSyntaxTree ParseFormulaDefinition(string text, DaxParseOptions? options = null)
        => Observe(DaxSyntaxTree.ParseFormulaDefinition(text, options));
    internal static DaxSyntaxTree ParseUdfBody(string text, DaxParseOptions? options = null)
        => Observe(DaxSyntaxTree.ParseUdfBody(text, options));

    internal static int FinalDepth(DaxSourceText text, DaxParseOptions options)
    {
        Add(text.Text, options);
        return DaxParser.ParseRootAndReportFinalDepth(text, options);
    }

    internal static GreenSyntaxNode ParseRootCore(DaxSourceText text, DaxParseOptions options,
        CancellationToken cancellationToken, Action<int>? observer, Action<int>? materializationObserver = null)
    {
        var root = DaxParser.ParseRootCore(text, options, cancellationToken, observer, materializationObserver);
        Add(text.Text, options);
        return root;
    }

    // DeepFormulaTests delegates these sources to an external walker executable.
    // Only its source inputs, not constructed green trees or walker callbacks, are fixtures.
    internal static void Probe(string probe, int terms)
    {
        if (probe == "structured-trivia") { Cases.TryAdd(new("1"), suite); return; }
        if (probe == "power") { Cases.TryAdd(new(LexHarness.Repeat("1 ^ ", terms) + "1"), suite); return; }
        var prefix = LexHarness.Repeat("1 + ", terms - 1);
        Cases.TryAdd(new(prefix + (probe is "replace-node" or "rewriter" ? "3" : "1")), suite);
        if (probe == "is-equivalent")
        {
            Cases.TryAdd(new(LexHarness.Repeat("1+ ", terms - 1) + "1"), suite);
            Cases.TryAdd(new(prefix + "2"), suite);
        }
    }

    public static bool IsTerminal(DaxToken token) => token.IsTerminalRecovery;
}
