// Compiled into every program that Cosmos AI builds. It gives .NET Framework 4.8, which is part of Windows, the small things
// that newer C# code expects, and tells Cosmos AI why a program stopped that it started for a test.
global using System;
global using System.Collections.Generic;
global using System.IO;
global using System.Linq;
global using System.Threading.Tasks;

using System.Runtime.CompilerServices;
using System.Threading;

// without it Windows treats the program like one for .NET Framework 4.0, with old behaviour on sharp screens
#if !HAS_TargetFramework
[assembly: System.Runtime.Versioning.TargetFramework(".NETFramework,Version=v4.8", FrameworkDisplayName = ".NET Framework 4.8")]
#endif

static class CosmosStart
{
    [ModuleInitializer]
    internal static void Init()
    {
        if (Environment.GetEnvironmentVariable("COSMOS_TEST_RUN") != "1") return;
        Environment.SetEnvironmentVariable("COSMOS_TEST_RUN", null); // not for programs that this one starts
        AppDomain.CurrentDomain.UnhandledException += (_, e) =>
        {
            var x = e.ExceptionObject as Exception;
            while (x is System.Reflection.TargetInvocationException or TypeInitializationException && x.InnerException != null) x = x.InnerException;
            try { Console.Error.WriteLine("CRASH " + x); Console.Error.Flush(); } catch { }
            Environment.Exit(70);
        };
    }
}

static class CosmosNewer
{
    extension(Math)
    {
        public static T Clamp<T>(T value, T min, T max) where T : IComparable<T> => value.CompareTo(min) < 0 ? min : value.CompareTo(max) > 0 ? max : value;
    }
    extension(Random)
    {
        public static Random Shared => shared.Value;
    }
    static readonly ThreadLocal<Random> shared = new(() => new Random(Guid.NewGuid().GetHashCode()));
    extension(Environment)
    {
        public static string ProcessPath => System.Reflection.Assembly.GetEntryAssembly()?.Location;
    }
    extension(ArgumentNullException)
    {
        public static void ThrowIfNull(object argument, string paramName = null) { if (argument is null) throw new ArgumentNullException(paramName); }
    }
    extension(File)
    {
        public static Task<string> ReadAllTextAsync(string path) => Task.Run(() => File.ReadAllText(path));
        public static Task<string[]> ReadAllLinesAsync(string path) => Task.Run(() => File.ReadAllLines(path));
        public static Task<byte[]> ReadAllBytesAsync(string path) => Task.Run(() => File.ReadAllBytes(path));
        public static Task WriteAllTextAsync(string path, string text) => Task.Run(() => File.WriteAllText(path, text));
        public static Task WriteAllLinesAsync(string path, IEnumerable<string> lines) => Task.Run(() => File.WriteAllLines(path, lines));
        public static Task WriteAllBytesAsync(string path, byte[] bytes) => Task.Run(() => File.WriteAllBytes(path, bytes));
    }

    public static bool Contains(this string s, char c) => s.IndexOf(c) >= 0;
    public static bool Contains(this string s, string part, StringComparison how) => s.IndexOf(part, how) >= 0;
    public static bool StartsWith(this string s, char c) => s.Length > 0 && s[0] == c;
    public static bool EndsWith(this string s, char c) => s.Length > 0 && s[s.Length - 1] == c;
    public static string[] Split(this string s, char at, StringSplitOptions how) => s.Split(new[] { at }, how);
    public static string[] Split(this string s, string at, StringSplitOptions how = StringSplitOptions.None) => s.Split(new[] { at }, how);
    public static V GetValueOrDefault<K, V>(this IDictionary<K, V> d, K key, V other = default) => d.TryGetValue(key, out var v) ? v : other;
    public static bool TryAdd<K, V>(this IDictionary<K, V> d, K key, V value) { if (d.ContainsKey(key)) return false; d.Add(key, value); return true; }
    public static void Deconstruct<K, V>(this KeyValuePair<K, V> p, out K key, out V value) { key = p.Key; value = p.Value; }
    public static T MaxBy<T, K>(this IEnumerable<T> all, Func<T, K> by) => all.OrderByDescending(by).FirstOrDefault();
    public static T MinBy<T, K>(this IEnumerable<T> all, Func<T, K> by) => all.OrderBy(by).FirstOrDefault();
}

namespace System
{
#if !HAS_Index
    readonly struct Index : IEquatable<Index>
    {
        readonly int at;
        public Index(int value, bool fromEnd = false) { if (value < 0) throw new ArgumentOutOfRangeException(nameof(value)); at = fromEnd ? ~value : value; }
        public static Index Start => new(0);
        public static Index End => new(0, true);
        public int Value => at < 0 ? ~at : at;
        public bool IsFromEnd => at < 0;
        public int GetOffset(int length) => IsFromEnd ? length - Value : Value;
        public static implicit operator Index(int value) => new(value);
        public bool Equals(Index other) => at == other.at;
        public override bool Equals(object other) => other is Index i && Equals(i);
        public override int GetHashCode() => at;
    }
#endif

#if !HAS_Range
    readonly struct Range(Index start, Index end)
    {
        public Index Start { get; } = start;
        public Index End { get; } = end;
        public static Range StartAt(Index start) => new(start, Index.End);
        public static Range EndAt(Index end) => new(Index.Start, end);
        public static Range All => new(Index.Start, Index.End);
        public (int Offset, int Length) GetOffsetAndLength(int length)
        {
            int a = Start.GetOffset(length), b = End.GetOffset(length);
            if ((uint)b > (uint)length || (uint)a > (uint)b) throw new ArgumentOutOfRangeException(nameof(length));
            return (a, b - a);
        }
    }
#endif
}

namespace System.Runtime.CompilerServices
{
#if !HAS_ModuleInitializerAttribute
    [AttributeUsage(AttributeTargets.Method)] sealed class ModuleInitializerAttribute : Attribute { }
#endif
#if !HAS_IsExternalInit
    static class IsExternalInit { }
#endif
#if !HAS_RequiredMemberAttribute
    [AttributeUsage(AttributeTargets.All)] sealed class RequiredMemberAttribute : Attribute { }
#endif
#if !HAS_CompilerFeatureRequiredAttribute
    [AttributeUsage(AttributeTargets.All, AllowMultiple = true)] sealed class CompilerFeatureRequiredAttribute(string featureName) : Attribute { public string FeatureName { get; } = featureName; public bool IsOptional { get; set; } }
#endif
#if !HAS_CallerArgumentExpressionAttribute
    [AttributeUsage(AttributeTargets.Parameter)] sealed class CallerArgumentExpressionAttribute(string parameterName) : Attribute { public string ParameterName { get; } = parameterName; }
#endif
#if !HAS_RuntimeHelpers
    static class RuntimeHelpers
    {
        public static T[] GetSubArray<T>(T[] array, Range range)
        {
            var (at, n) = range.GetOffsetAndLength(array.Length);
            var part = new T[n];
            Array.Copy(array, at, part, 0, n);
            return part;
        }
    }
#endif
}

namespace System.Diagnostics.CodeAnalysis
{
#if !HAS_SetsRequiredMembersAttribute
    [AttributeUsage(AttributeTargets.Constructor)] sealed class SetsRequiredMembersAttribute : Attribute { }
#endif
}
