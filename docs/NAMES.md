# Names

The suite was called Galaxy Suite, and before that Galaxy Studio. Everything you see on the screen now says Cosmos.
These technical names stay, because installed copies, paired phones and saved files depend on them:

| What | Example |
|---|---|
| Programs and their folders | `GalaxyFiles\GalaxyFiles.exe`, `GalaxyStudioSetup.exe` |
| Settings and data | `%LOCALAPPDATA%\GalaxyStudio\…`, `HKCU\Software\GalaxyStudio\…` |
| App IDs, window classes, pipes, links | `GalaxyStudio.Files`, `\\.\pipe\GalaxyIndex-…`, `galaxystudio-…:` |
| Entries in Windows for sign-in, default apps and the firewall | `Galaxy Select`, `Galaxy Files`, `Galaxy Share` |
| Folders with your files | `Downloads\Galaxy Share`, `Pictures\Galaxy Select`, `Videos\Galaxy Record` |
| Project files | `.galaxyvideo`, `.galaxyphoto.json`; the newer Cosmos Notes uses `.cosmosnote` |
| Android packages | `com.galaxystudio.link` |
| Crates and source folders | `galaxy_update`, `apps/galaxy-link-proto` |

Two apps have a shown name of their own: `Video` is **Cosmos Studio** and `Chat` is **Cosmos AI**.

Start menu entries move by themselves from the folder "Galaxy Suite" (or "Galaxy Studio") to "Cosmos Suite".

`tools/cosmos_rename.py` makes the same change in a source folder that still has the old names. A line it must
leave alone carries the comment `COSMOS-KEEP`.
