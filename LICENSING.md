# Licences

The author hasn't chosen a licence for their own code yet. Until then all rights are reserved, except where a
licence below says otherwise.

## Under the GPL v3

| Part | Why | Texts |
|---|---|---|
| Cosmos Share (`apps/share`) | Its Quick Share part comes from rquickshare | `apps/share/dist` |
| Cosmos Taskbar (`apps/taskbar`, `apps/taskbar-guard`) with everything compiled into it | Contains Cosmos Share | `apps/share/dist` |
| Cosmos Play (`apps/play`) | Built on moonlight-common-c | `apps/play/LICENSE.txt`, `apps/play/dist` |

The parts of the suite these programs are built from (`apps/common`, `apps/galaxy-update`, `apps/select`,
`apps/record`, `apps/index/client`, `apps/galaxy-link-proto`) may be used under the GPL v3 as part of them. The
source for the programs in the downloads is this repository at the commit named beside them.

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
| GenieX header (`apps/chat/engine/npu/geniex.h`) | BSD-3-Clause | `geniex-LICENSE.txt` there |
| rawloader, a library in Cosmos Photo | LGPL 2.1: you may change it and rebuild Cosmos Photo from this source for that | in `THIRD-PARTY-LICENSES.txt` of the program |
| WebView2 loader (`WebView2Loader.dll`) | Microsoft's WebView2 SDK licence (BSD style) | `docs/licences/webview2.txt` |
| libunwind (`libunwind.dll` beside the programs) | Apache 2.0 with LLVM exception | `docs/licences/llvm.txt` |

The Rust libraries come from crates.io under their own licences, mostly MIT or Apache 2.0. Each app's `Cargo.lock`
lists them. `tools/third_party.py` writes their licence texts to `THIRD-PARTY-LICENSES.txt` beside each program.

## Names

Cosmos Suite is a private project. It isn't made, supported or approved by Samsung, Microsoft, Google, Spotify, Discord,
WhatsApp or any other company whose products it works with. Their names and logos belong to them.
