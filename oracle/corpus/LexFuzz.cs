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
