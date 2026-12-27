#!/bin/bash
# Gets the C# compiler that Cosmos AI ships: get.sh <output folder>. Microsoft's Roslyn 5.13.0 (MIT) from nuget.org, only
# the parts that csc.exe needs, unchanged, and beside them our Support.cs and app.manifest.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); out=$1; mkdir -p "$out"; out=$(cd "$out" && pwd)
v=5.13.0 sum=972d6829f790377de74906976fccb1b4bc360c14ea450c0eff8c72d4e0398a6c
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
curl -fsSL --retry 3 -o "$t/r.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.net.compilers.toolset/$v/microsoft.net.compilers.toolset.$v.nupkg"
echo "$sum  $t/r.zip" | sha256sum -c --quiet
for f in csc.exe csc.exe.config Microsoft.CodeAnalysis.dll Microsoft.CodeAnalysis.CSharp.dll System.Buffers.dll System.Collections.Immutable.dll System.Memory.dll System.Numerics.Vectors.dll \
  System.Reflection.Metadata.dll System.Runtime.CompilerServices.Unsafe.dll System.Text.Encoding.CodePages.dll System.Threading.Tasks.Extensions.dll; do
  unzip -qojp "$t/r.zip" "tasks/net472/$f" > "$out/$f"
done
unzip -qojp "$t/r.zip" ThirdPartyNotices.rtf > "$out/ThirdPartyNotices.rtf"
cp "$here/Support.cs" "$here/app.manifest" "$out/"
