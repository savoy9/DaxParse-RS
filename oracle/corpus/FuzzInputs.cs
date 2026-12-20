using Semanticus.Dax.Syntax;

namespace Semanticus.Dax.Tests;

// Use the pinned test's private SplitMix64, tables and mutations directly.
// Never let the environment override the size of the differential stream.
public partial class FuzzTests
{
    public static IEnumerable<string> LexInputs()
    {
        var rng = new Rng(Seed);
        for (int i = 0; i < SpecMinimumCount; i++)
            yield return (i % 3) switch
            {
                0 => RandomUtf16(rng),
                1 => MutateSnippet(rng),
                _ => SpliceFragments(rng)
            };
    }
}

public partial class ParserFuzzTests
{
    public static IEnumerable<(string Source, DaxParseOptions Options)> ParseInputs()
    {
        var rng = new Rng(Seed);
        for (int i = 0; i < MinimumCount; i++)
        {
            var source = (i % 3) switch
            {
                0 => RandomUtf16(rng),
                1 => MutateSnippet(rng),
                _ => SpliceFragments(rng)
            };
            yield return (source, Roots[rng.NextInt(Roots.Length)]);
        }
    }
}
