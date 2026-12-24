# Licences

Cosmos Suite, Copyright (C) 2026 DevCatLink, is free software: you can redistribute it and/or modify it under the terms
of the GNU General Public License, version 3, as published by the Free Software Foundation. It comes without any
warranty. The text is in [LICENSE](LICENSE). This covers everything in this repository except the work of others below.

Some parts couldn't have another licence: Cosmos Share (and Cosmos Taskbar, which contains it) builds on rquickshare,
and Cosmos Play on moonlight-common-c. Their notices are in `apps/share/dist` and `apps/play/dist`.

**Additional permission for Cosmos Files**, under section 7 of the GPL v3: you may combine Cosmos Files with RARLAB's
UnRAR code (`apps/files/vendor/unrar`), or a changed version of it, and share the result. The UnRAR licence applies to
that code and the GPL v3 to the rest.

The source for the programs in the downloads is this repository at the commit named beside them.

## Work of others in this repository

| Part | Licence | Text |
|---|---|---|
| UnRAR (`apps/files/vendor/unrar`) | UnRAR licence: free to use for unpacking, not to recreate the RAR packer | `license.txt` there |
| libopus (`apps/play/third_party/opus`) | BSD-3-Clause | `LICENSE_PLEASE_READ.txt` there |
| enet, nanors (in moonlight-common-c) | MIT | in their folders |
| German dictionary (`apps/write/german/de.dic`, `de.aff`) | GPL v2 or v3 | `apps/write/licences` |
| German rules (`apps/write/german/*.bin`) | LGPL 2.1 | `apps/write/licences` |
| gl-transitions (`apps/video/assets/gl`, `apps/motion/assets/gl`) | MIT | `LICENSE-gl-transitions` there |
| Virtual Display Driver (`apps/display/windows/assets/vdd`) | MIT | `LICENSE.txt` there |
| llama.cpp (in the engine of Cosmos AI) | MIT | `apps/chat/LICENSES.txt` |
| Icon motion curves and Store icon ranking in Cosmos Taskbar (`apps/taskbar/src/ui/motion.rs`, `pkgicon.rs`), ported from OpenTaskbar | MIT, Copyright (c) 2026 OpenTaskbar contributors | `docs/licences/MIT.txt` |
| GenieX header (`apps/chat/engine/npu/geniex.h`) | BSD-3-Clause | `geniex-LICENSE.txt` there |
| rawloader, a library in Cosmos Photo | LGPL 2.1 | in `THIRD-PARTY-LICENSES.txt` of the program |
| WebView2 loader (`WebView2Loader.dll`) | Microsoft's WebView2 SDK licence (BSD style) | `docs/licences/webview2.txt` |
| libunwind (`libunwind.dll` beside the programs) | Apache 2.0 with LLVM exception | `docs/licences/llvm.txt` |

The Rust libraries come from crates.io under their own licences, mostly MIT or Apache 2.0. Each app's `Cargo.lock`
lists them. `tools/third_party.py` writes their licence texts to `THIRD-PARTY-LICENSES.txt` beside each program.

## Names

Cosmos Suite is a private project. It isn't made, supported or approved by Samsung, Microsoft, Google, Spotify, Discord,
WhatsApp or any other company whose products it works with. Their names and logos belong to them.
