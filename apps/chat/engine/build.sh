#!/bin/bash
# Builds GalaxyAIEngine.exe: build.sh <aarch64|x86_64|i8mm|npu|npu-x86_64|gpu> <llama.cpp source> <output folder>
# i8mm: GalaxyAIEngine-i8mm.dll, the ARM engine for the Snapdragon X; the ARM exe loads it where the chip can.
# npu: GalaxyAIEngineLarge.exe and ggml-base.dll, which share the work with Qualcomm's NPU library. They need exactly the
# llama.cpp that library was built from (npu/llama.txt). npu-x86_64 is only for tests with a stand-in for that library.
# gpu: GalaxyAIEngineGPU.exe for x64, which uses the graphics card through Vulkan. It needs VULKAN_KIT, a folder with
#   include/ (Vulkan and SPIR-V headers), glslc (2025 or newer; an older one leaves out the fast paths), share/cmake/SPIRV-Headers/
#   (its CMake files) and libvulkan-1.a (llvm-dlltool from the names in vulkan_core.h). The PC's driver brings vulkan-1.dll.
# Without npu, llama.cpp comes from the llama-cpp-python 0.3.38 source package on PyPI (vendor/llama.cpp).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); variant=$1; arch=${1/i8mm/aarch64}; npu=OFF
case $variant in npu) arch=aarch64 npu=ON;; npu-*) arch=${variant#npu-} npu=ON;; gpu) arch=x86_64;; esac; gpu=()
src=$(cd "$2" && pwd); out=$3; b=${TMPDIR:-/tmp}/engine-$variant
# our cache for models larger than the free memory
p=$here/expert-cache.patch; [ $npu = OFF ] || p=$here/npu/expert-cache.patch
[ -f "$src/ggml/include/ggml-moe-ssd.h" ] || patch -s -d "$src" -p1 < "$p"
file=GalaxyAIEngine.exe; dll=OFF; type=0x1
if [ "$variant" = i8mm ]; then file=GalaxyAIEngine-i8mm.dll; dll=ON; type=0x2; fi
if [ $npu = ON ]; then file=GalaxyAIEngineLarge.exe; fi
if [ "$variant" = gpu ]; then
  file=GalaxyAIEngineGPU.exe; v=$(cd "${VULKAN_KIT:?}" && pwd)
  gpu=(-DENGINE_GPU=ON -DVulkan_INCLUDE_DIR="$v/include" -DVulkan_LIBRARY="$v/libvulkan-1.a" -DVulkan_GLSLC_EXECUTABLE="$v/glslc" -DSPIRV-Headers_DIR="$v/share/cmake/SPIRV-Headers")
fi
export ENGINE_ARCH=$arch
# ARM: every Snapdragon since the 8cx (dotprod), or with i8mm; x64: AVX2 (any PC since about 2015, so also the Ryzen)
if [ "$variant" = i8mm ] || [ "$variant" = npu ]; then cpu="-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16+i8mm"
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
  -DGGML_NATIVE=OFF -DENGINE_DLL=$dll -DENGINE_NPU=$npu "${gpu[@]}" $cpu -DENGINE_RC="$b/engine.res.o" -DCMAKE_C_FLAGS="$map -D_WIN32_WINNT=0x0A00" -DCMAKE_CXX_FLAGS="$map -D_WIN32_WINNT=0x0A00"
cmake --build "$b" --target engine
cp "$b/$file" "$out/"
if [ $npu = ON ]; then cp "$(find "$b" -name ggml-base.dll | head -1)" "$out/"; fi
