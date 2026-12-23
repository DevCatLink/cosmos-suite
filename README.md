# Cosmos Suite 2026.12.23.3

All 23 apps of the Cosmos Suite for Windows 11, for both kinds of PC.

| Your PC | Everything in one file |
|---|---|
| **x64** (Intel or AMD with AVX2) | `Cosmos-Suite-Setup-2026.12.23.3-x64.zip` (setup with 20 apps) or `Cosmos-Suite-2026.12.23.3-x64.zip` (all 23, just unpack) |
| **ARM64** (Snapdragon laptops) | `Cosmos-Suite-2026.12.23.3-arm64.zip` (all 23, just unpack) |

Lounge, Music and Move aren't in the setup.

**Good to know**
- File names still start with `Galaxy`, see [docs/NAMES.md](https://github.com/DevCatLink/cosmos-suite/blob/main/docs/NAMES.md).
- Cosmos Update looks for new versions in this repository and installs what you choose. The first updates are still to come.
- The programs aren't signed. Windows may warn at the first start, and Microsoft Defender has removed some earlier builds as `Bearfoos.A!ml`, a guess by its machine learning. It's probably a false alarm, but Microsoft hasn't confirmed that. Please leave Defender on.
- These builds were started under Wine only, not yet on a real Windows PC. The ARM64 builds have not been started at all.
- `THIRD-PARTY-LICENSES.txt` beside each program names the libraries in it and their licences.
- `SHA256SUMS.txt` has the checksums. The suite is under the GPL v3 (`LICENSE.txt` in each folder). Its source is [this repository at commit fd06820](https://github.com/DevCatLink/cosmos-suite/tree/fd06820fbb3446ce49093d73fc66191fa395d046).
