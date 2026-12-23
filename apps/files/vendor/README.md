# UnRAR, RARLAB's own unpacking code

`unrar/` is UnRAR 7.21 beta 1 (22 March 2026) by Alexander Roshal, as packaged in the crate
`unrar-ng-sys` 0.7.7. The files that only the command-line tool needs were left out, among them
the recovery-volume code (`recvol*.cpp`), where CVE-2026-14191 was found. Changes to the code: three Windows
header names in `os.hpp` are lower case, so it also builds on Linux, and `RARReadHeaderEx` in
`dll.cpp` starts without the previous file's error, so one damaged file doesn't stop the rest.
`rar_shim.cpp` is ours.

The licence is in `unrar/license.txt`. Its second paragraph has to go with the program:

> UnRAR source code may be used in any software to handle RAR archives without limitations free
> of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR
> compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
> separate form or as a part of other software is permitted, provided that full text of this
> paragraph, starting from "UnRAR source code" words, is included in license, or in documentation
> if license is not available, and in source code comments of resulting package.
