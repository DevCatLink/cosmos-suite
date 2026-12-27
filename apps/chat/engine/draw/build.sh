#!/bin/bash
# Builds the engine that draws pictures: build.sh <aarch64|x86_64|gpu> <stable-diffusion.cpp source> <output folder>
# aarch64: GalaxyAIEngineDraw.exe for the Snapdragon X (i8mm); on older chips a picture would take too long.
# x86_64: the same for any PC with AVX2. gpu: GalaxyAIEngineDrawGPU.exe, through Vulkan; it needs VULKAN_KIT, see ../build.sh.
# The source is https://github.com/leejet/stable-diffusion.cpp at f59e0ce23af831ceae58de19a8b96ef4ae48ed46 with its submodule ggml.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); variant=$1; arch=${1/gpu/x86_64}; src=$(cd "$2" && pwd); out=$3; b=${TMPDIR:-/tmp}/draw-$variant
# changes.patch: 4 bit weights in the form that ggml's fastest code for the processor needs (twice as fast), and only the word lists FLUX.2 needs
grep -q cpu_repack_buffer_type "$src/src/model_manager.cpp" || patch -s -d "$src" -p1 < "$here/changes.patch"
file=GalaxyAIEngineDraw.exe; gpu=()
if [ "$variant" = gpu ]; then
  file=GalaxyAIEngineDrawGPU.exe; v=$(cd "${VULKAN_KIT:?}" && pwd)
  gpu=(-DENGINE_GPU=ON -DVulkan_INCLUDE_DIR="$v/include" -DVulkan_LIBRARY="$v/libvulkan-1.a" -DVulkan_GLSLC_EXECUTABLE="$v/glslc" -DSPIRV-Headers_DIR="$v/share/cmake/SPIRV-Headers")
fi
export ENGINE_ARCH=$arch
if [ "$arch" = aarch64 ]; then cpu="-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16+i8mm"; else cpu="-DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON -DGGML_BMI2=ON -DGGML_SSE42=ON"; fi
map="-ffile-prefix-map=$src=sd.cpp -ffile-prefix-map=$here=engine -ffile-prefix-map=$HOME=b"
mkdir -p "$b" "$out"
v=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../../Cargo.toml" | head -1); n=${v//./,},0
cat > "$b/engine.rc" <<R
1 VERSIONINFO
FILEVERSION $n
PRODUCTVERSION $n
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Cosmos Suite"
      VALUE "FileDescription", "Cosmos AI engine for pictures"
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
cmake -S "$here" -B "$b" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$here/../tc.cmake" -DCMAKE_BUILD_TYPE=Release -DSD_CPP="$src" \
  -DGGML_NATIVE=OFF "${gpu[@]}" $cpu -DENGINE_RC="$b/engine.res.o" -DCMAKE_C_FLAGS="$map -D_WIN32_WINNT=0x0A00" -DCMAKE_CXX_FLAGS="$map -D_WIN32_WINNT=0x0A00"
cmake --build "$b" --target engine
cp "$b/engine.exe" "$out/$file"
