#!/bin/bash
# Builds GalaxyAIEngine.exe: build.sh <aarch64|x86_64|i8mm> <llama.cpp source> <output folder>
# i8mm: GalaxyAIEngine-i8mm.dll, the ARM engine for the Snapdragon X; the ARM exe loads it where the chip can.
# llama.cpp comes from the llama-cpp-python 0.3.38 source package on PyPI (vendor/llama.cpp).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); variant=$1; arch=${1/i8mm/aarch64}; src=$(cd "$2" && pwd); out=$3; b=${TMPDIR:-/tmp}/engine-$variant
file=GalaxyAIEngine.exe; dll=OFF; type=0x1
if [ "$variant" = i8mm ]; then file=GalaxyAIEngine-i8mm.dll; dll=ON; type=0x2; fi
export ENGINE_ARCH=$arch
# ARM: every Snapdragon since the 8cx (dotprod), or with i8mm; x64: AVX2 (any PC since about 2015, so also the Ryzen)
if [ "$variant" = i8mm ]; then cpu="-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16+i8mm"
elif [ "$arch" = aarch64 ]; then cpu="-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16"; else cpu="-DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON -DGGML_BMI2=ON -DGGML_SSE42=ON"; fi
map="-ffile-prefix-map=$src=llama.cpp -ffile-prefix-map=$here=engine -ffile-prefix-map=$HOME=b"
mkdir -p "$b" "$out"
v=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../Cargo.toml" | head -1); n=${v//./,},0
cat > "$b/engine.rc" <<R
1 VERSIONINFO
FILEVERSION $n
PRODUCTVERSION $n
FILEOS 0x40004
FILETYPE $type
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Cosmos Suite"
      VALUE "FileDescription", "Cosmos AI engine"
      VALUE "ProductName", "Cosmos AI"
      VALUE "FileVersion", "$v"
      VALUE "ProductVersion", "$v"
      VALUE "OriginalFilename", "$file"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
R
/opt/llvm-mingw/bin/$arch-w64-mingw32-windres -O coff "$b/engine.rc" -o "$b/engine.res.o"
cmake -S "$here" -B "$b" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$here/tc.cmake" -DCMAKE_BUILD_TYPE=Release -DLLAMA_CPP="$src" \
  -DGGML_NATIVE=OFF -DENGINE_DLL=$dll $cpu -DENGINE_RC="$b/engine.res.o" -DCMAKE_C_FLAGS="$map -D_WIN32_WINNT=0x0A00" -DCMAKE_CXX_FLAGS="$map -D_WIN32_WINNT=0x0A00"
cmake --build "$b" --target engine
cp "$b/$file" "$out/"
