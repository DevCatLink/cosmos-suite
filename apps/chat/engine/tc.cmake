# llvm-mingw for ARM64 (the laptop) or x64 (the desktop PC): ENGINE_ARCH=aarch64 or x86_64
set(CMAKE_SYSTEM_NAME Windows)
set(ARCH "$ENV{ENGINE_ARCH}")
set(CMAKE_SYSTEM_PROCESSOR ${ARCH})
set(TC /opt/llvm-mingw/bin/${ARCH}-w64-mingw32)
set(CMAKE_C_COMPILER ${TC}-clang)
set(CMAKE_CXX_COMPILER ${TC}-clang++)
set(CMAKE_RC_COMPILER ${TC}-windres)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
