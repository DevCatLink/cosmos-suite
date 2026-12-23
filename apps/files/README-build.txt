Release build: tools/build-all.sh x64 files (or arm64) in the main folder. It keeps the build machine's
folder names out of the exe. The C++ part (vendor/unrar) is compiled by build.rs with the clang++ of the same llvm-mingw
toolchain (/opt/llvm-mingw, or set LLVM_MINGW); its C++ runtime is linked in, libunwind.dll stays outside.
RAR tests: cargo test runs the small samples in tests/rar. Set GALAXY_RAR_SAMPLES to a folder with bigger,
damaged and hostile archives for the others, and GALAXY_RAR_EXE to test packing with another rar.exe.
