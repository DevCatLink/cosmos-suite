// The small C interface between src/fs/rar.rs and UnRAR. Every call catches all C++ exceptions:
// none may reach the Rust side, and a damaged archive must never close the app.
//
// UnRAR only ever decodes here (list and "test" mode). It never gets a destination path, so
// nothing an archive says can make it write a file; rar.rs creates the files itself.
//
// UnRAR source code may be used in any software to handle RAR archives without limitations free
// of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR
// compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
// separate form or as a part of other software is permitted, provided that full text of this
// paragraph, starting from "UnRAR source code" words, is included in license, or in documentation
// if license is not available, and in source code comments of resulting package.

#include "unrar/rar.hpp"

static const unsigned NAME = 4096;

struct GfEntry {
  uint64_t size;
  uint64_t mtime;   // FILETIME, 0 = unknown
  uint32_t flags;   // RHDF_*
  uint32_t redir;   // 0 none, 1-3 symbolic links and junctions, 4 hard link, 5 copy of another file
  wchar_t name[NAME];
  wchar_t target[NAME];
};

extern "C" void *gf_rar_open(const wchar_t *path, int extract, UNRARCALLBACK cb, LPARAM user, uint32_t *flags, int *err) {
  *flags = 0;
  try {
    RAROpenArchiveDataEx d;
    memset(&d, 0, sizeof(d));
    d.ArcNameW = const_cast<wchar_t *>(path);
    // INCSPLIT: also report entries that continue from an earlier part, instead of skipping them
    // by recursion
    d.OpenMode = extract ? RAR_OM_EXTRACT : RAR_OM_LIST_INCSPLIT;
    d.Callback = cb;
    d.UserData = user;
    HANDLE h = RAROpenArchiveEx(&d);
    *flags = d.Flags;
    *err = (int)d.OpenResult;
    if (h != nullptr && d.OpenResult != 0) { RARCloseArchive(h); h = nullptr; }
    if (h == nullptr && *err == 0) *err = ERAR_UNKNOWN;
    return h;
  } catch (...) { *err = ERAR_UNKNOWN; return nullptr; }
}

// 0 = the entry was read, 10 = end of the archive, anything else = error
extern "C" int gf_rar_next(void *h, GfEntry *e) {
  try {
    static thread_local RARHeaderDataEx d;
    memset(&d, 0, sizeof(d));
    e->name[0] = e->target[0] = 0;
    d.FileNameEx = e->name;
    d.FileNameExSize = NAME;
    d.RedirName = e->target;
    d.RedirNameSize = NAME;
    int r = RARReadHeaderEx(h, &d);
    if (r != 0) return r;
    e->size = (uint64_t)d.UnpSizeHigh << 32 | d.UnpSize;
    e->mtime = (uint64_t)d.MtimeHigh << 32 | d.MtimeLow;
    e->flags = d.Flags;
    e->redir = d.RedirType;
    return 0;
  } catch (std::bad_alloc &) { return ERAR_NO_MEMORY; }
  catch (...) { return ERAR_BAD_DATA; }
}

// decode the current entry; its data goes to the callback
extern "C" int gf_rar_decode(void *h) {
  try { return RARProcessFileW(h, RAR_TEST, nullptr, nullptr); }
  catch (std::bad_alloc &) { return ERAR_NO_MEMORY; }
  catch (...) { return ERAR_BAD_DATA; }
}

extern "C" int gf_rar_skip(void *h) {
  try { return RARProcessFileW(h, RAR_SKIP, nullptr, nullptr); }
  catch (std::bad_alloc &) { return ERAR_NO_MEMORY; }
  catch (...) { return ERAR_BAD_DATA; }
}

extern "C" void gf_rar_close(void *h) {
  try { RARCloseArchive(h); } catch (...) {}
}
