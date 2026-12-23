# Cosmos Suite 2026.12.23.2

All 23 apps of the Cosmos Suite for Windows 11, for both kinds of PC.

| Your PC | Everything in one file |
|---|---|
| **x64** (Intel or AMD with AVX2) | `Cosmos-Suite-Setup-2026.12.23.2-x64.zip` (setup with 20 apps) or `Cosmos-Suite-2026.12.23.2-x64.zip` (all 23, just unpack) |
| **ARM64** (Snapdragon laptops) | `Cosmos-Suite-2026.12.23.2-arm64.zip` (all 23, just unpack) |

Lounge, Music and Move aren't in the setup.

**Good to know**
- File names still start with `Galaxy`, see [docs/NAMES.md](https://github.com/DevCatLink/cosmos-suite/blob/main/docs/NAMES.md).
- No update server is built in, so these builds don't update themselves.
- The programs aren't signed. Windows may warn at the first start, and Microsoft Defender has removed some earlier builds as `Bearfoos.A!ml`, a guess by its machine learning. It's probably a false alarm, but Microsoft hasn't confirmed that. Please leave Defender on.
- These builds were started under Wine only, not yet on a real Windows PC. The ARM64 builds have not been started at all.
- `THIRD-PARTY-LICENSES.txt` beside each program names the libraries in it and their licences.
- `SHA256SUMS.txt` has the checksums. The source of the GPL programs (Share, Taskbar, Play) is [this repository at commit ff53e26](https://github.com/DevCatLink/cosmos-suite/tree/ff53e26ac0eea3206c39f888d7768ac3b9f70af6).
