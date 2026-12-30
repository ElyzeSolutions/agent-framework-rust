// A made-up file for the tests of this tool. [Fact] public void InComment() {}
#if NET
using System;
#endif

namespace Sample.Tests
{
    /* [Fact] public void InBlockComment() { */
    public sealed partial class LoopTests<T> : Base<T>, IDisposable where T : class
    {
        private static readonly string[] s_texts = ["{", @"\", @"""{", $"{(true ? "{" : "}")}{{", '{'.ToString(), '\''.ToString()];

        private const string Raw = """
            [Fact] public void InRawString() { "
            """;

        [Fact]
        public void Runs_Once()
        {
            [Fact] void Local() { }
        }

        [Theory(Skip = "a ] b")]
        [InlineData("[Fact]", new[] { 1 })]
        public async Task<List<(int, string)>> UsesHTTPClientAsync<TValue>(TValue value) => await Run(value);

#if NET
        [Fact]
        public void OnlyNew() {
#else
        [Fact]
        public void OnlyOld() {
#endif
        }

        public void NotATest() { }

        [Fact]
        public static (int, List<string>)[] ReturnsTuples() => [(1, [])];

        [Fact]
        (int Left, (int, int) Right) ReturnsTuple() => (1, (2, 3));

        [AIFunctionFactory]
        public void Factory() { }

        private record struct Pair(int Left, int Right);

        public class Inner
        {
            [Trait("a", "b"), Xunit.FactAttribute]
            public void Deep() { }
        }
    }
}
