// GalaxyAIEngine: runs the language model for Cosmos AI on this PC. No network; the only files written are "state" and "--experts" below.
//
//   GalaxyAIEngine <model.gguf> [--threads N] [--ctx N] [--file requests.jsonl] [--plain] [--from-disk 1] [--experts file]
//
// --from-disk 1: for a mixture-of-experts model that is larger than the free memory (expert-cache.patch).
// --experts: a second file that goes with it, with each expert in one piece and in the layout this processor reads
// fastest. It is written from the model file if it isn't there and the disk has room; {"prepare":0.5} tells how far it is.
// --npu <folder>: only in the version built with ENGINE_NPU. Qualcomm's ggml-hexagon.dll from that folder computes the parts of
// the model that are always used; the experts stay on the processor and in its cache. --log <file>: what llama.cpp reports.
// --mmproj <file>: the part of the model that sees pictures. It is only loaded when the first picture comes.
// --gpu 1: only in the version built with ENGINE_GPU. The graphics card computes the model, as far as its memory goes.
// One JSON object per line. In:  {"id":1,"system":"…","user":"…","max":800,"temp":0.0,"seed":1}   {"cancel":1}
//                      or {"id":1,"parts":[["text",false],["<turn|>\n",true],…],"until":"<tool_call|>",…}: the whole prompt in
//                         pieces, where only pieces marked true may hold control tokens. The answer then shows its
//                         control tokens too, and ends after the token "until". Used by the agent (src/agent).
//                         {"image":"path"} among the pieces is a picture, as a binary PPM file (P6, 8 bits).
//                         With "max":0 it only reads. "state":"path" goes with that: what the model remembers after reading
//                         is kept in this file, and the next start takes it from there instead of reading again.
//                           Out: {"ready":true,"load_ms":…}  {"id":1,"read":0.5}  {"id":1,"t":"text"}
//                                {"id":1,"done":"stop|length|cancel|long|error","in":…,"in_s":…,"out":…,"out_s":…}
// With --file it answers the requests in that file and ends (for measuring). Otherwise it
// ends when stdin closes, so it can't outlive Cosmos AI. A process of its own keeps the model's memory out of
// the app: ending it gives everything back, and a crash here doesn't take the window along.
#include "ggml-backend.h"
#include "ggml-cpu.h"
#include "ggml-moe-ssd.h"
#include "gguf.h"
#include "llama.h"
#include "mtmd.h"
#include "mtmd-helper.h"
#include "nlohmann/json.hpp"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <deque>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#include <psapi.h>
#include <fcntl.h>
#include <io.h>
#elif defined(ENGINE_NPU)
#include <dlfcn.h>
#endif

using json = nlohmann::ordered_json;
using Clock = std::chrono::steady_clock;

static double since(Clock::time_point t) { return std::chrono::duration<double>(Clock::now() - t).count(); }

static void send(const json & j) {
    const std::string s = j.dump(-1, ' ', false, json::error_handler_t::replace) + "\n";
    fwrite(s.data(), 1, s.size(), stdout);
    fflush(stdout);
}

// ---- requests: read on their own thread, so a cancel gets through while the model is working ----
static std::mutex g_lock;
static std::condition_variable g_wake;
static std::deque<json> g_queue;
static std::atomic<bool> g_closed{false};
static bool g_only_file = false;
static std::atomic<long long> g_cancel{-1}; // every request up to this id is cancelled
static std::atomic<long long> g_current{0};

static void reader(std::istream & from) {
    std::string line;
    while (std::getline(from, line)) {
        json j = json::parse(line, nullptr, false);
        if (!j.is_object()) continue;
        if (j.contains("cancel")) {
            g_cancel = j.value("cancel", 0LL);
            continue;
        }
        std::lock_guard<std::mutex> l(g_lock);
        g_queue.push_back(std::move(j));
        g_wake.notify_one();
    }
    g_closed = true;
    g_wake.notify_one();
}

static uint32_t g_look = 280; // how many tokens a picture may take: more shows small text better, but takes longer
static bool stopped(void *) { return g_closed || g_cancel >= g_current; }

// ---- which cores to use ----
// The fast cores only: with the slow ones of a mixed chip in the team, the fast ones wait for them at every step.
// Where all cores are equal, Windows places the threads. Eight at most by itself: the memory, not the cores,
// limits the writing speed (more is not measured yet; --threads tries it).
static int g_poll = 50; // how long a thread that has nothing to do keeps looking before it sleeps (0 to 100)
static void pick_cores(ggml_threadpool_params & p, int wanted) {
    std::vector<int> fast; // one logical processor for each of the fastest cores
    bool place = false;
#ifdef _WIN32
    DWORD len = 0;
    GetLogicalProcessorInformationEx(RelationProcessorCore, nullptr, &len);
    std::vector<char> buf(len);
    if (len && GetLogicalProcessorInformationEx(RelationProcessorCore, (PSYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX) buf.data(), &len)) {
        int best = -1;
        for (DWORD o = 0; o < len;) {
            auto * i = (PSYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX) (buf.data() + o);
            o += i->Size;
            const int cls = i->Processor.EfficiencyClass;
            const KAFFINITY m = i->Processor.GroupMask[0].Mask;
            if (best >= 0 && cls != best) place = true;    // mixed cores
            if (i->Processor.Flags & LTP_PC_SMT) place = true; // two threads on one core slow each other down
            if (cls > best) { best = cls; fast.clear(); }
            if (cls != best || i->Processor.GroupMask[0].Group != 0 || !m) continue;
            int c = 0;
            while (!(m >> c & 1)) c++;
            fast.push_back(c);
        }
    }
#endif
    int n = fast.empty() ? std::max(1, (int) std::thread::hardware_concurrency() / 2) : (int) fast.size();
    n = wanted > 0 ? wanted : std::min(n, 8);
    if (place && n <= (int) fast.size()) for (int k = 0; k < n; k++) p.cpumask[fast[k]] = true;
    p.n_threads = n;
    p.poll = g_poll;
}

// In "best power efficiency" and with the energy saver on, Windows leaves only about four cores of a Snapdragon X
// awake. Eight threads then wait for each other at every step, and reading takes minutes instead of seconds.
static std::atomic<bool> g_saving{false};
static const int SAVING_THREADS = 4;

static void watch_power() {
#ifdef _WIN32
    using Changed = void (WINAPI *)(int mode, void *);
    using Watch = HRESULT (WINAPI *)(ULONG version, Changed, void *, void ** handle);
    const HMODULE h = LoadLibraryExW(L"powrprof.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32); // the function is there since Windows 10 1809
    static void * handle;
    static HANDLE told = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    // 0: energy saver, 1: best power efficiency, more: faster. Called at once with the present mode, then on every change.
    if (auto f = h ? (Watch) (void *) GetProcAddress(h, "PowerRegisterForEffectivePowerModeNotifications") : nullptr)
        if (SUCCEEDED(f(1, [](int mode, void *) { g_saving = mode <= 1; SetEvent(told); }, nullptr, &handle))) WaitForSingleObject(told, 300);
#endif
}

static std::vector<llama_token> tokens(const llama_vocab * v, const std::string & s, bool special) {
    std::vector<llama_token> t(s.size() + 8);
    const int n = llama_tokenize(v, s.data(), (int) s.size(), t.data(), (int) t.size(), false, special);
    t.resize(std::max(n, 0));
    return t;
}

// ---- pictures ----
// In the list of what was read a picture stands as made-up tokens below -1, which come from its content: so the same
// picture at the same place is recognised and not read again. Some models count its positions differently from its
// tokens, hence `pos`.
struct Picture { size_t at; size_t n; size_t pos; mtmd_input_chunk * chunk; };
struct Pictures {
    std::vector<Picture> all;
    Pictures() = default;
    Pictures(const Pictures &) = delete;
    ~Pictures() { for (auto & p : all) mtmd_input_chunk_free(p.chunk); }
    // The position in the model's memory that belongs to a place in the list.
    llama_pos pos(size_t at) const {
        size_t n = at;
        for (const auto & p : all) if (p.at + p.n <= at) n = n - p.n + p.pos;
        return (llama_pos) n;
    }
    const Picture * begins(size_t at) const { for (const auto & p : all) if (p.at == at) return &p; return nullptr; }
    // The next one after `at`, or the end.
    size_t next(size_t at, size_t end) const { for (const auto & p : all) if (p.at > at) return std::min(end, p.at); return end; }
    // Nothing goes on in the middle of a picture.
    size_t whole(size_t at) const { for (const auto & p : all) if (p.at < at && at < p.at + p.n) return p.at; return at; }
};

// Reads the picture into `in`. False: the file is no picture that can be read.
static bool add_picture(mtmd_context * see, const std::string & path, std::vector<llama_token> & in, Pictures & pics) {
    std::ifstream f(std::filesystem::u8path(path), std::ios::binary);
    std::string kind;
    uint32_t w = 0, h = 0, most = 0;
    if (!(f >> kind >> w >> h >> most) || kind != "P6" || most != 255 || w < 2 || h < 2 || w > 8192 || h > 8192) return false;
    f.get();
    std::vector<unsigned char> rgb((size_t) w * h * 3);
    if (!f.read((char *) rgb.data(), (std::streamsize) rgb.size())) return false;
    uint32_t hash = 2166136261u;
    for (unsigned char c : rgb) hash = (hash ^ c) * 16777619u;

    mtmd_bitmap * b = mtmd_bitmap_init(w, h, rgb.data());
    mtmd_input_chunks * chunks = mtmd_input_chunks_init();
    const std::string mark = mtmd_get_marker(see);
    const mtmd_input_text text = {mark.c_str(), mark.size(), false, true};
    const mtmd_bitmap * list[] = {b};
    const bool ok = b && mtmd_tokenize(see, chunks, &text, list, 1) == 0;
    for (size_t i = 0; ok && i < mtmd_input_chunks_size(chunks); i++) {
        const mtmd_input_chunk * c = mtmd_input_chunks_get(chunks, i);
        if (mtmd_input_chunk_get_type(c) == MTMD_INPUT_CHUNK_TYPE_TEXT) {
            size_t n = 0;
            const llama_token * t = mtmd_input_chunk_get_tokens_text(c, &n);
            in.insert(in.end(), t, t + n);
            continue;
        }
        const size_t n = mtmd_input_chunk_get_n_tokens(c);
        pics.all.push_back({in.size(), n, (size_t) mtmd_input_chunk_get_n_pos(c), mtmd_input_chunk_copy(c)});
        for (size_t k = 0; k < n; k++) in.push_back(-2 - (llama_token) ((hash + i * 7919 + k) & 0x3fffffff));
    }
    mtmd_input_chunks_free(chunks);
    mtmd_bitmap_free(b);
    return ok;
}

// How much of `s` ends on a whole UTF-8 character (a token may hold only part of one).
static size_t whole(const std::string & s) {
    size_t i = s.size();
    for (int back = 0; i > 0 && back < 4; back++) {
        const unsigned char c = s[--i];
        if ((c & 0xC0) == 0x80) continue;
        const size_t need = c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
        return i + need <= s.size() ? s.size() : i;
    }
    return s.size();
}

static std::wstring wide(const std::string & s) {
#ifdef _WIN32
    std::wstring w(s.size() + 1, 0);
    w.resize(std::max(MultiByteToWideChar(CP_UTF8, 0, s.data(), (int) s.size(), w.data(), (int) w.size()), 0));
    return w;
#else
    return std::wstring(s.begin(), s.end());
#endif
}

// Takes what the model read earlier from the file, if it is exactly this text. The memory is empty before.
static bool load_state(llama_context * ctx, const std::string & path, const std::vector<llama_token> & in) {
    std::vector<llama_token> t(in.size());
    size_t n = 0;
    if (llama_state_seq_load_file(ctx, path.c_str(), 0, t.data(), t.size(), &n) && n == in.size() && t == in) return true;
    llama_memory_clear(llama_get_memory(ctx), true);
    return false;
}

// First under another name, so that a half-written file is never taken for a whole one.
static void save_state(llama_context * ctx, const std::string & path, const std::vector<llama_token> & in) {
    const std::string tmp = path + ".part";
    const bool ok = llama_state_seq_save_file(ctx, tmp.c_str(), 0, in.data(), in.size()) > 0;
#ifdef _WIN32
    if (!ok || !MoveFileExW(wide(tmp).c_str(), wide(path).c_str(), MOVEFILE_REPLACE_EXISTING)) DeleteFileW(wide(tmp).c_str());
#else
    if (!ok || rename(tmp.c_str(), path.c_str())) remove(tmp.c_str());
#endif
}

// Models with linear attention (Qwen4) remember in a form that can't go back: to change the end of a chat they would have
// to read all of it again. So that form is kept at a few places: after the fixed part, and where the newest prompts ended.
// On the NPU this holds for Gemma's short-range layers too, which only keep what the next word looks at.
struct Marks {
    struct Mark { size_t at; std::vector<uint8_t> data; };
    std::deque<Mark> all;
    bool needed = false;

    void add(llama_context * ctx, size_t at) {
        forget(at - 1);
        Mark m{at, std::vector<uint8_t>(llama_state_seq_get_size_ext(ctx, 0, LLAMA_STATE_SEQ_FLAGS_PARTIAL_ONLY))};
        if (m.data.empty() || llama_state_seq_get_data_ext(ctx, m.data.data(), m.data.size(), 0, LLAMA_STATE_SEQ_FLAGS_PARTIAL_ONLY) != m.data.size()) return;
        if (all.size() >= 4) all.erase(all.begin() + 1); // the first one is the fixed part
        all.push_back(std::move(m));
    }
    // What was read after this place has changed.
    void forget(size_t at) { while (!all.empty() && all.back().at > at) all.pop_back(); }
    // Goes back to `at`, or as near before it as possible. Says how much the memory then holds.
    size_t back_to(llama_context * ctx, size_t at, const Pictures & pics) {
        const auto mem = llama_get_memory(ctx);
        for (forget(at); !all.empty(); all.pop_back()) {
            const Mark & m = all.back();
            if (llama_state_seq_set_data_ext(ctx, m.data.data(), m.data.size(), 0, LLAMA_STATE_SEQ_FLAGS_PARTIAL_ONLY) == m.data.size()
                && llama_memory_seq_rm(mem, 0, pics.pos(m.at), -1)) return m.at;
        }
        llama_memory_clear(mem, true);
        return 0;
    }
};

static int fail(const char * what) {
    send({{"fatal", what}});
    return 1;
}

// Memory that is free right now; what Windows only keeps for faster reading counts as free.
static size_t free_memory() {
#ifdef _WIN32
    MEMORYSTATUSEX m = {};
    m.dwLength = sizeof m;
    return GlobalMemoryStatusEx(&m) ? (size_t) m.ullAvailPhys : 0;
#else
    const char * e = getenv("GALAXY_MEMINFO"); // for tests
    std::ifstream f(e ? e : "/proc/meminfo");
    for (std::string l; std::getline(f, l);) if (l.rfind("MemAvailable:", 0) == 0) return (size_t) atoll(l.c_str() + 13) * 1024;
    return 0;
#endif
}

// A model that is larger than the memory: the experts it uses most stay here, the others are read from the SSD each time.
// Too large a cache is far worse than a small one, because the rest of the model is then read again for every word. At the
// start 4 GB stay free: 1.6 for what the model has read, 1.4 for its other parts, 1 for other programs. When less
// than 1 GB is left later, the cache shrinks until 2 GB are free. Only between two requests.
static size_t g_cache = 0;
static void fit_cache(size_t file) { // file: the model's size when it starts, 0 later
    const size_t GB = (size_t) 1 << 30, free = free_memory();
    if (!file && (free >= GB || g_cache == 0)) return;
    const size_t keep = file ? 4 * GB : 2 * GB, all = free + ggml_moe_ssd_used();
    size_t n = all > keep + GB / 2 ? all - keep : 0;
    if (file) n = std::min(n, file);
    if (const char * e = getenv("GALAXY_CACHE_MIB")) n = (size_t) atoll(e) << 20; // for tests
    g_cache = n;
    ggml_moe_ssd_set_budget(n);
    send({{"cache_mb", (int) (n >> 20)}});
}

extern "C" bool ggml_cpu_pack_expert(const struct ggml_tensor * as, const void * src, void * dst);

// Writes the experts file, first under another name. It is about as large as the model, so 10 GB stay free for the PC.
static bool write_experts(const std::string & model, const std::string & path) {
    const auto file = std::filesystem::u8path(path), part = std::filesystem::u8path(path + ".part");
    std::error_code no;
    std::filesystem::remove(part, no); // left over when the PC or the program was closed
    std::filesystem::remove(file, no); // written by another processor or for another model
    const auto size = std::filesystem::file_size(std::filesystem::u8path(model), no);
    if (no) return false;
    const auto disk = std::filesystem::space(part.parent_path(), no);
    const uintmax_t spare = getenv("GALAXY_SPARE_MIB") ? (uintmax_t) atoll(getenv("GALAXY_SPARE_MIB")) << 20 : (uintmax_t) 10 << 30; // for tests
    if (no || disk.available < size + spare) return false;

    ggml_context * ctx = nullptr;
    gguf_context * g = gguf_init_from_file(model.c_str(), {true, &ctx});
    if (!g) return false;
    std::vector<ggml_moe_ssd_layer> layers;
    for (int il = 0; il < 1024; il++) {
        ggml_moe_ssd_layer l = {};
        for (const char * name : {"ffn_gate_up_exps", "ffn_up_exps", "ffn_gate_exps", "ffn_down_exps"}) { // in the order of the graph
            const std::string full = "blk." + std::to_string(il) + "." + name + ".weight";
            const int64_t id = gguf_find_tensor(g, full.c_str());
            if (id < 0) continue;
            l.tensors[l.n_tensors] = ggml_get_tensor(ctx, full.c_str());
            l.offsets[l.n_tensors++] = gguf_get_data_offset(g) + gguf_get_tensor_offset(g, id);
        }
        if (l.n_tensors) layers.push_back(l);
    }
    bool ok = !layers.empty() && ggml_moe_ssd_write_experts(model.c_str(), (path + ".part").c_str(), layers.data(), (int) layers.size(), ggml_cpu_pack_expert,
        [](float p) { send({{"prepare", p}}); });
    gguf_free(g);
    ggml_free(ctx);
    if (ok) { std::filesystem::rename(part, file, no); ok = !no; }
    if (!ok) std::filesystem::remove(part, no);
    return ok;
}

#ifdef ENGINE_NPU
// The NPU, or nullptr. The library is Qualcomm's own signed one, built from the same llama.cpp version as this program
// (npu/llama.txt); it finds our ggml-base.dll because that one is already loaded.
static ggml_backend_dev_t open_npu(const std::string & folder) {
    const auto dir = std::filesystem::u8path(folder);
#ifdef _WIN32
    if (!getenv("GGML_HEXAGON_DEVICES")) _putenv_s("GGML_HEXAGON_DEVICES", "1");
    _putenv_s("ADSP_LIBRARY_PATH", folder.c_str());
    const HMODULE h = LoadLibraryExW((dir / "ggml-hexagon.dll").c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    // its folder has another ggml-base.dll: with two of them each side would work on its own objects
    std::vector<HMODULE> all(1024);
    DWORD bytes = 0;
    int bases = 0;
    if (h && K32EnumProcessModules(GetCurrentProcess(), all.data(), (DWORD) (all.size() * sizeof(HMODULE)), &bytes)) for (size_t i = 0; i < std::min(all.size(), bytes / sizeof(HMODULE)); i++) {
        wchar_t name[MAX_PATH];
        if (K32GetModuleBaseNameW(GetCurrentProcess(), all[i], name, MAX_PATH) && !_wcsicmp(name, L"ggml-base.dll")) bases++;
    }
    auto f = bases == 1 ? (ggml_backend_reg_t (*)()) (void *) GetProcAddress(h, "ggml_backend_hexagon_reg") : nullptr;
#else
    void * h = dlopen((dir / "libggml-hexagon.so").c_str(), RTLD_NOW);
    if (!h) fprintf(stderr, "%s\n", dlerror());
    auto f = h ? (ggml_backend_reg_t (*)()) dlsym(h, "ggml_backend_hexagon_reg") : nullptr;
#endif
    ggml_backend_reg_t reg = f ? f() : nullptr;
    if (!reg || ggml_backend_reg_dev_count(reg) == 0) return nullptr;
    ggml_backend_register(reg);
    return ggml_backend_reg_dev_get(reg, 0);
}
#endif

#ifdef ENGINE_GPU
// The graphics card with the most memory of its own, or nullptr.
static ggml_backend_dev_t find_gpu() {
    ggml_backend_dev_t best = nullptr;
    size_t most = 0;
    for (size_t i = 0; i < ggml_backend_dev_count(); i++) {
        const auto d = ggml_backend_dev_get(i);
        size_t free = 0, total = 0;
        ggml_backend_dev_memory(d, &free, &total);
        const auto type = ggml_backend_dev_type(d);
        if ((type == GGML_BACKEND_DEVICE_TYPE_GPU || (type == GGML_BACKEND_DEVICE_TYPE_IGPU && getenv("COSMOS_ANY_GPU"))) && total > most) { best = d; most = total; }
    }
    return best;
}

// Which layers keep their experts in the PC's memory, because the card has no room for them ("" for none), or false if
// even the other parts don't fit. An expert that isn't on the card slows down only the few words that need it.
static bool share_with_card(const std::string & model_path, size_t room, std::string & here) {
    ggml_context * ctx = nullptr;
    gguf_context * g = gguf_init_from_file(model_path.c_str(), {true, &ctx}); // of several files the first: what follows is a table that is read from the SSD
    if (!g) return false;
    size_t rest = 0;
    std::map<int, size_t> experts;
    for (ggml_tensor * t = ggml_get_first_tensor(ctx); t; t = ggml_get_next_tensor(ctx, t)) {
        int layer = -1;
        if (strstr(t->name, "_exps") && sscanf(t->name, "blk.%d.", &layer) == 1) experts[layer] += ggml_nbytes(t); else rest += ggml_nbytes(t);
    }
    gguf_free(g);
    ggml_free(ctx);
    if (rest > room) return false;
    room -= rest;
    for (const auto & [layer, size] : experts) {
        if (size <= room) { room -= size; continue; }
        room = 0;
        here += (here.empty() ? "blk\\.(" : "|") + std::to_string(layer);
    }
    if (!here.empty()) here += ")\\.ffn_.*_exps";
    return true;
}
#endif

static int run(const std::string & model_path, int threads, int n_ctx, bool small_kv, bool from_disk, const std::string & experts, const std::string & npu, bool gpu, const std::string & mmproj, const std::string & log) {
    const auto t0 = Clock::now();
    static FILE * log_file = log.empty() ? nullptr : fopen(log.c_str(), "wb");
    llama_log_set([](ggml_log_level, const char * text, void *) { if (log_file) { fputs(text, log_file); fflush(log_file); } }, nullptr);
    llama_backend_init();
    llama_model_params mp = llama_model_default_params();
    mp.n_gpu_layers = 0;
    if (from_disk) { // the file itself is used as memory: no copy of the weights in another form
        mp.load_mode = LLAMA_LOAD_MODE_MMAP;
        mp.lazy_mode = LLAMA_LAZY_MODE_ON;
        std::ifstream f(std::filesystem::u8path(model_path), std::ios::binary | std::ios::ate);
        fit_cache(f ? std::max<size_t>(1, (size_t) f.tellg()) : 1);
        // without the second file, rearranging the experts each time they are read costs more than it brings
        const bool second = g_cache && !experts.empty() &&
            (ggml_moe_ssd_check_experts(model_path.c_str(), experts.c_str(), ggml_cpu_pack_expert) || write_experts(model_path, experts));
        if (second) ggml_moe_ssd_set_experts_file(experts.c_str());
#ifdef _WIN32
        else _putenv_s("GGML_MOE_PACK", "0");
#else
        else setenv("GGML_MOE_PACK", "0", 1);
#endif
        mp.use_extra_bufts = second; // the parts that are always used, rearranged too: only while the experts stay in the file
    }
#ifdef ENGINE_NPU
    ggml_backend_dev_t devices[2] = {};
    const llama_model_tensor_buft_override experts_here[2] = {{"_exps", ggml_backend_cpu_buffer_type()}, {nullptr, nullptr}};
    if (!npu.empty()) {
        devices[0] = open_npu(npu);
        if (!devices[0]) return fail("npu");
        mp.devices = devices;
        mp.n_gpu_layers = 999;
        mp.tensor_buft_overrides = experts_here;
    }
#endif
#ifdef ENGINE_GPU
    ggml_backend_dev_t card[2] = {};
    std::string here;
    llama_model_tensor_buft_override on_cpu[2] = {{nullptr, nullptr}, {nullptr, nullptr}};
    if (gpu) {
        card[0] = find_gpu();
        if (!card[0]) return fail("gpu");
        size_t free = 0, total = 0;
        ggml_backend_dev_memory(card[0], &free, &total);
        // what the model has read, its working memory, and a little for the other programs
        const size_t other = (size_t) 2048 << 20;
        if (free < other || !share_with_card(model_path, free - other, here)) return fail("gpu memory");
        mp.devices = card;
        mp.use_extra_bufts = false; // what stays here is used straight from the file, not copied into another form
        mp.n_gpu_layers = 999;
        if (!here.empty()) { on_cpu[0] = {here.c_str(), ggml_backend_cpu_buffer_type()}; mp.tensor_buft_overrides = on_cpu; }
    }
#endif
    llama_model * model = llama_model_load_from_file(model_path.c_str(), mp);
    if (!model) return fail("model");

    ggml_threadpool_params tp = ggml_threadpool_params_default(4);
    pick_cores(tp, threads);
    ggml_threadpool_t pool = ggml_threadpool_new(&tp);

    llama_context_params cp = llama_context_default_params();
    cp.n_ctx = n_ctx;
    cp.n_batch = cp.n_ubatch = 256; // also how often a long text can be cancelled and shows its progress
    if (from_disk) cp.n_batch = cp.n_ubatch = 512; // more words at once share what is read from the SSD
    cp.n_threads = cp.n_threads_batch = tp.n_threads;
    cp.swa_full = true; // lets the next request reuse the part of the prompt that stayed the same
    if (small_kv) { // half the memory for what the model has read, for the larger models
        cp.type_k = cp.type_v = GGML_TYPE_Q8_0;
        cp.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_ENABLED;
    }
    if (gpu) cp.n_batch = cp.n_ubatch = 512;
    if (gpu || !npu.empty()) { // the NPU reaches less than 4 GB, so the short-range layers keep only what they still need
        cp.swa_full = false;
        cp.type_k = cp.type_v = GGML_TYPE_F16;
        cp.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_ENABLED;
#ifdef ENGINE_NPU
        cp.n_outputs_max = cp.n_outputs_max_per_seq = 1;
#endif
    }
    cp.abort_callback = stopped;
    llama_context * ctx = llama_init_from_model(model, cp);
    if (!ctx) return fail("memory");
    if (pool) llama_attach_threadpool(ctx, pool, pool);
    const llama_vocab * vocab = llama_model_get_vocab(model);
    llama_memory_t mem = llama_get_memory(ctx);
    send({{"ready", true}, {"load_ms", (int) (since(t0) * 1000)}, {"threads", tp.n_threads}, {"i8mm", ggml_cpu_has_matmul_int8() != 0}
#ifdef ENGINE_GPU
        , {"card", card[0] ? ggml_backend_dev_description(card[0]) : ""}, {"here", here}
#endif
        });

    if (threads == 0) watch_power();
    mtmd_context * see = nullptr;
    mtmd_helper_log_set([](ggml_log_level, const char * text, void *) { if (log_file) { fputs(text, log_file); fflush(log_file); } }, nullptr);
    // True once pictures can be read.
    auto eyes = [&] {
        if (see || mmproj.empty()) return see != nullptr;
        if (g_cache) { // its memory comes out of the cache: its file, and about 0.4 GB while it looks
            std::ifstream f(std::filesystem::u8path(mmproj), std::ios::binary | std::ios::ate);
            const size_t need = f ? (size_t) f.tellg() + ((size_t) 400 << 20) : 0, least = (size_t) 512 << 20;
            g_cache = g_cache > need + least ? g_cache - need : least;
            ggml_moe_ssd_set_budget(g_cache);
            send({{"cache_mb", (int) (g_cache >> 20)}});
        }
        mtmd_context_params p = mtmd_context_params_default();
        p.use_gpu = gpu;
        p.print_timings = false;
        p.warmup = false;
        p.n_threads = tp.n_threads;
        p.image_max_tokens = (int) std::min<uint32_t>(cp.n_ubatch, g_look); // some models have to read a picture in one go
        see = mtmd_init_from_file(mmproj.c_str(), model, p);
        if (see && !mtmd_support_vision(see)) { mtmd_free(see); see = nullptr; }
        return see != nullptr;
    };
    std::vector<llama_token> past; // what the model's memory holds
    Marks marks;
    marks.needed = llama_model_is_hybrid(model) || llama_model_is_recurrent(model) || !npu.empty();
    while (true) {
        json rq;
        {
            std::unique_lock<std::mutex> l(g_lock);
            g_wake.wait(l, [] { return g_closed || g_only_file || !g_queue.empty(); });
            if (g_closed || g_queue.empty()) break;
            rq = std::move(g_queue.front());
            g_queue.pop_front();
        }
        if (from_disk) fit_cache(0);
        const long long id = rq.value("id", 0LL);
        g_current = id;
        const int n_threads = g_saving ? std::min(tp.n_threads, SAVING_THREADS) : tp.n_threads;
        llama_set_n_threads(ctx, n_threads, n_threads);

        // Gemma 4's chat format without thinking. The person's text is never read as control tokens.
        std::vector<llama_token> in;
        if (llama_vocab_get_add_bos(vocab)) in.push_back(llama_vocab_bos(vocab));
        Pictures pics;
        bool blind = false; // a picture couldn't be read
        size_t cut = 0; // where the last piece begins, which is another one next time
        auto add = [&](const std::string & s, bool special) { auto t = tokens(vocab, s, special); in.insert(in.end(), t.begin(), t.end()); };
        const bool raw = rq.contains("parts") && rq["parts"].is_array();
        llama_token until = -1;
        if (raw) {
            for (const auto & p : rq["parts"]) {
                cut = in.size();
                if (p.is_object() && p.contains("image")) { blind = blind || !eyes() || !add_picture(see, p.value("image", ""), in, pics); continue; }
                if (p.is_array() && p.size() == 2 && p[0].is_string() && p[1].is_boolean()) add(p[0].get<std::string>(), p[1].get<bool>());
            }
            const auto t = tokens(vocab, rq.value("until", ""), true);
            if (t.size() == 1) until = t[0];
        } else {
            add("<|turn>system\n", true);
            add(rq.value("system", ""), false);
            add("<turn|>\n<|turn>user\n", true);
            add(rq.value("user", ""), false);
            add("<turn|>\n<|turn>model\n", true);
        }

        const int max_new = rq.value("max", 800);
        if (blind) { send({{"id", id}, {"done", "picture"}, {"in", 0}, {"in_s", 0}, {"out", 0}, {"out_s", 0}}); continue; }
        if ((int) in.size() + std::min(max_new, 256) > n_ctx) {
            send({{"id", id}, {"done", "long"}, {"in", in.size()}, {"limit", n_ctx - 256}});
            continue;
        }

        const std::string state = rq.value("state", "");
        if (max_new == 0 && !state.empty() && past.empty()) {
            const auto t = Clock::now();
            if (load_state(ctx, state, in)) {
                past = in;
                if (marks.needed) marks.add(ctx, past.size());
                send({{"id", id}, {"done", "stop"}, {"in", 0}, {"in_s", since(t)}, {"out", 0}, {"out_s", 0}, {"kept", true}});
                continue;
            }
        }

        size_t keep = 0;
        while (keep < past.size() && keep + 1 < in.size() && past[keep] == in[keep]) keep++;
        keep = pics.whole(keep);
        // without swa_full the short-range layers can only go back as far as they still hold everything the next word looks at
        const bool gone = !cp.swa_full && keep < past.size() && llama_memory_seq_pos_min(mem, 0) > std::max(0, pics.pos(keep) - llama_model_n_swa(model));
        if (gone || !llama_memory_seq_rm(mem, 0, pics.pos(keep), -1)) keep = marks.back_to(ctx, keep, pics);
        else marks.forget(keep);
        past.resize(keep);

        std::string why = "stop";
        auto t = Clock::now();
        for (size_t p = keep; p < in.size();) {
            const Picture * pic = pics.begins(p);
            int n = pic ? (int) pic->n : (int) std::min<size_t>(pics.next(p, in.size()) - p, cp.n_batch);
            if (!pic && marks.needed && cut > p && cut < p + n) n = (int) (cut - p);
            int r = stopped(nullptr) ? 2 : 0;
            if (r == 0 && pic) {
                llama_pos end = 0;
                r = mtmd_encode_chunk(see, pic->chunk) != 0 ? 1 : stopped(nullptr) ? 2 : mtmd_helper_decode_image_chunk(see, ctx, pic->chunk, mtmd_get_output_embd(see), pics.pos(p), 0, cp.n_batch, &end, nullptr, nullptr);
            } else if (r == 0) {
                r = llama_decode(ctx, llama_batch_get_one(in.data() + p, n));
            }
            if (r != 0) { why = r == 2 ? "cancel" : "error"; break; }
            p += n;
            past.insert(past.end(), in.begin() + p - n, in.begin() + p);
            if (marks.needed && (p == cut || (p == in.size() && max_new == 0))) marks.add(ctx, p);
            if (p < in.size()) send({{"id", id}, {"read", (double) (p - keep) / (double) (in.size() - keep)}});
        }
        const double in_s = since(t);
        if (max_new == 0) {
            send({{"id", id}, {"done", why}, {"in", in.size() - keep}, {"in_s", in_s}, {"out", 0}, {"out_s", 0}, {"threads", n_threads}});
            if (why == "stop" && keep == 0 && !state.empty()) save_state(ctx, state, in);
            continue;
        }

        int out = 0;
        t = Clock::now();
        if (why == "stop") {
            llama_sampler * smpl = llama_sampler_chain_init(llama_sampler_chain_default_params());
            const float temp = rq.value("temp", 0.0f);
            if (temp <= 0) {
                llama_sampler_chain_add(smpl, llama_sampler_init_greedy());
            } else {
                llama_sampler_chain_add(smpl, llama_sampler_init_top_k(rq.value("top_k", 64)));
                llama_sampler_chain_add(smpl, llama_sampler_init_top_p(0.95f, 1));
                llama_sampler_chain_add(smpl, llama_sampler_init_temp(temp));
                llama_sampler_chain_add(smpl, llama_sampler_init_dist(rq.value("seed", 1u)));
            }
            std::string text;
            while (true) {
                llama_token tok = llama_sampler_sample(smpl, ctx, -1);
                if (llama_vocab_is_eog(vocab, tok)) break;
                char piece[256];
                const int n = llama_token_to_piece(vocab, tok, piece, sizeof piece, 0, raw);
                if (n > 0) text.append(piece, n);
                out++;
                if (const size_t w = whole(text)) { send({{"id", id}, {"t", text.substr(0, w)}}); text.erase(0, w); }
                if (tok == until) break;
                if (out >= max_new || (int) past.size() + 1 >= n_ctx) { why = "length"; break; }
                const int r = stopped(nullptr) ? 2 : llama_decode(ctx, llama_batch_get_one(&tok, 1));
                if (r != 0) { why = r == 2 ? "cancel" : "error"; break; }
                past.push_back(tok);
            }
            llama_sampler_free(smpl);
        }
        send({{"id", id}, {"done", why}, {"in", in.size() - keep}, {"in_s", in_s}, {"out", out}, {"out_s", since(t)}, {"threads", n_threads}});
    }
    if (see) mtmd_free(see);
    llama_free(ctx);
    llama_model_free(model);
    if (pool) ggml_threadpool_free(pool);
    return 0;
}

#ifdef _WIN32
#ifdef ENGINE_DLL
extern "C" __declspec(dllexport) int engine_main(int argc, wchar_t ** wargv) {
#else
// On ARM the same code is there twice: in this file for every ARM PC, and in a DLL built for processors with the
// i8mm instructions (Snapdragon X), which multiply the model's numbers faster. Older chips would crash on those.
static void try_i8mm(int argc, wchar_t ** wargv) {
#ifdef __aarch64__
    for (int i = 1; i < argc; i++) if (!wcscmp(wargv[i], L"--plain")) return; // for comparing the two
    if (!IsProcessorFeaturePresent(PF_ARM_V82_I8MM_INSTRUCTIONS_AVAILABLE)) return;
    std::vector<wchar_t> path(32768);
    const DWORD n = GetModuleFileNameW(nullptr, path.data(), (DWORD) path.size());
    std::wstring dll(path.data(), n);
    dll = dll.substr(0, dll.find_last_of(L'\\') + 1) + L"GalaxyAIEngine-i8mm.dll";
    const HMODULE h = LoadLibraryExW(dll.c_str(), nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!h) return; // not there: this file can do it too
    if (auto f = (int (*)(int, wchar_t **)) (void *) GetProcAddress(h, "engine_main")) f(argc, wargv);
#endif
}

int wmain(int argc, wchar_t ** wargv) {
    try_i8mm(argc, wargv); // comes back only if there is no such DLL
#endif
    // Windows slows down programs without a window, most of all on battery. Someone is waiting for this one.
    PROCESS_POWER_THROTTLING_STATE full = {PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0};
    SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &full, sizeof full);
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    std::vector<std::string> a;
    for (int i = 0; i < argc; i++) {
        const int n = WideCharToMultiByte(CP_UTF8, 0, wargv[i], -1, nullptr, 0, nullptr, nullptr);
        std::string s(n > 0 ? n - 1 : 0, 0);
        WideCharToMultiByte(CP_UTF8, 0, wargv[i], -1, s.data(), n, nullptr, nullptr);
        a.push_back(std::move(s));
    }
#else
int main(int argc, char ** argv) {
    std::vector<std::string> a(argv, argv + argc);
#endif
    if (a.size() < 2) { fputs("GalaxyAIEngine <model.gguf> [--threads N] [--ctx N] [--small-kv 1] [--from-disk 1] [--experts file] [--file requests.jsonl]\n", stderr); return 2; }
    int threads = 0, n_ctx = 6144;
    bool small_kv = false, from_disk = false, gpu = false;
    std::string experts, npu, mmproj, log;
    std::string file;
    for (size_t i = 2; i + 1 < a.size(); i += 2) {
        if (a[i] == "--threads") threads = atoi(a[i + 1].c_str());
        if (a[i] == "--file") file = a[i + 1];
        if (a[i] == "--ctx") n_ctx = atoi(a[i + 1].c_str());
        if (a[i] == "--small-kv") small_kv = a[i + 1] == "1";
        if (a[i] == "--experts") experts = a[i + 1];
        if (a[i] == "--npu") npu = a[i + 1];
        if (a[i] == "--mmproj") mmproj = a[i + 1];
        if (a[i] == "--look") g_look = (uint32_t) std::max(64, atoi(a[i + 1].c_str()));
        if (a[i] == "--gpu") gpu = a[i + 1] == "1";
        if (a[i] == "--poll") g_poll = atoi(a[i + 1].c_str());
        if (a[i] == "--log") log = a[i + 1];
        if (a[i] == "--limit") std::thread([](int s) { std::this_thread::sleep_for(std::chrono::seconds(s)); _Exit(9); }, atoi(a[i + 1].c_str())).detach(); // for tests
        if (a[i] == "--from-disk") from_disk = a[i + 1] == "1";
    }
    if (file.empty()) {
        std::thread([] { reader(std::cin); }).detach();
    } else {
        std::ifstream f(file);
        reader(f);
        g_closed = false;
        g_only_file = true;
    }
    const int r = run(a[1], threads, n_ctx, small_kv, from_disk, experts, npu, gpu, mmproj, log);
    fflush(stdout);
    _Exit(r); // the reader may still wait for input
}
