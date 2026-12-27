// GalaxyAIEngineNPU: the same job and the same lines in and out as engine.cpp, but through Qualcomm's GenieX, which
// runs the model on the NPU of a Snapdragon X. If anything goes wrong here, Cosmos AI starts engine.cpp instead.
//
//   GalaxyAIEngineNPU <model.gguf> --sdk <folder with geniex.dll> [--device npu|hybrid|gpu|cpu] [--ctx N]
//                     [--ubatch N] [--power 0..7] [--file requests.jsonl] [--log] [--limit seconds]
// With --file it answers the requests in that file and ends (for measuring), and --limit ends it after that time or
// when memory runs out. Otherwise it ends when stdin closes. For measuring there are also, per request: "raw" (the whole
// prompt with its control tokens), "piece" (reads the prompt in pieces of that many characters, with "pause" ms between
// them) and "keep" (goes on from what it has read). --journal <file> writes every step to the disk before it begins,
// so that it is still there after a sudden restart of the PC.
//
// The agent's requests ("parts", "until", "max":0, see engine.cpp) work here too. "state" is not needed: reading the
// fixed part again takes the NPU two seconds.
#define NOMINMAX
#include <windows.h>
#include <psapi.h>
#include <fcntl.h>
#include <io.h>
#include "geniex.h"
#include "nlohmann/json.hpp"

#include <atomic>
#include <chrono>
#include <csignal>
#include <condition_variable>
#include <deque>
#include <exception>
#include <fstream>
#include <iostream>
#include <mutex>
#include <string>
#include <thread>

using json = nlohmann::ordered_json;
using Clock = std::chrono::steady_clock;
static double since(Clock::time_point t) { return std::chrono::duration<double>(Clock::now() - t).count(); }

static void send(const json & j) {
    const std::string s = j.dump(-1, ' ', false, json::error_handler_t::replace) + "\n";
    fwrite(s.data(), 1, s.size(), stdout);
    fflush(stdout);
}

static HANDLE g_journal = INVALID_HANDLE_VALUE;
static void note(const json & j) {
    if (g_journal == INVALID_HANDLE_VALUE) return;
    const std::string s = j.dump(-1, ' ', false, json::error_handler_t::replace) + "\r\n";
    DWORD n = 0;
    WriteFile(g_journal, s.data(), (DWORD) s.size(), &n, nullptr);
    FlushFileBuffers(g_journal);
}

static std::string utf8(const wchar_t * w) {
    const int n = WideCharToMultiByte(CP_UTF8, 0, w, -1, nullptr, 0, nullptr, nullptr);
    std::string s(n > 0 ? n - 1 : 0, 0);
    WideCharToMultiByte(CP_UTF8, 0, w, -1, s.data(), n, nullptr, nullptr);
    return s;
}

/// The person's text must not be read as control tokens.
static std::string plain(std::string s) {
    for (const char * mark : {"<|", "|>"})
        for (size_t p = 0; (p = s.find(mark, p)) != std::string::npos; p += 3) s.insert(p + 1, " ");
    return s;
}

/// The same for the agent's texts, which may be programs: only what the model really takes for a mark is broken up.
/// These are all control and user-defined tokens of Gemma 4.
static std::string unmarked(std::string s) {
    for (const char * mark : {"<pad>", "<eos>", "<bos>", "<unk>", "<mask>", "<|tool>", "<tool|>", "<|think|>", "<|turn>", "<turn|>", "<|image>", "<|audio>",
        "<|image|>", "<|audio|>", "<image|>", "<audio|>", "<|video|>", "<|tool_call>", "<tool_call|>", "<|tool_response>", "<tool_response|>", "<|\"|>", "<|channel>", "<channel|>"})
        for (size_t p = 0; (p = s.find(mark, p)) != std::string::npos; p += 2) s.insert(p + 1, " ");
    return s;
}

static json use() {
    PROCESS_MEMORY_COUNTERS_EX m{};
    GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *) &m, sizeof m);
    FILETIME a, b, k, u;
    GetProcessTimes(GetCurrentProcess(), &a, &b, &k, &u);
    auto s = [](FILETIME f) { return (double) ((ULONGLONG) f.dwHighDateTime << 32 | f.dwLowDateTime) / 1e7; };
    MEMORYSTATUSEX g{sizeof g};
    GlobalMemoryStatusEx(&g);
    return {{"peak_mb", m.PeakWorkingSetSize >> 20}, {"private_mb", m.PrivateUsage >> 20}, {"cpu_s", s(k) + s(u)}, {"free_mb", g.ullAvailPhys >> 20}};
}

static std::atomic<ULONGLONG> g_low{~0ULL}; // least free memory since the last answer, MB

/// Ends this program if it takes too long or the PC runs out of memory, so that nobody has to.
static DWORD WINAPI watch(void * limit) {
    const auto t0 = Clock::now();
    for (int low = 0;; Sleep(250)) {
        MEMORYSTATUSEX g{sizeof g};
        GlobalMemoryStatusEx(&g);
        const ULONGLONG mb = g.ullAvailPhys >> 20;
        if (mb < g_low) g_low = mb;
        low = mb < 400 ? low + 1 : 0;
        const bool late = since(t0) > (double) (INT_PTR) limit;
        if (late || low >= 16) { send({{"fatal", late ? "time" : "low memory"}, {"free_mb", mb}}); ExitProcess(3); }
    }
}

// ---- requests: read on their own thread, so a cancel gets through while the model is working ----
static std::mutex g_lock;
static std::condition_variable g_wake;
static std::deque<json> g_queue;
static std::atomic<bool> g_closed{false};
static bool g_only_file = false;
static std::atomic<long long> g_cancel{-1}; // every request up to this id is cancelled

static void reader(std::istream & from) {
    for (std::string line; std::getline(from, line);) {
        json j = json::parse(line, nullptr, false);
        if (!j.is_object()) continue;
        if (j.contains("cancel")) { g_cancel = j.value("cancel", 0LL); continue; }
        std::lock_guard<std::mutex> l(g_lock);
        g_queue.push_back(std::move(j));
        g_wake.notify_one();
    }
    std::lock_guard<std::mutex> l(g_lock);
    g_closed = true;
    g_wake.notify_one();
}

// ---- a driver that hangs must not leave the person waiting ----
static std::atomic<int> g_patience{0}; // half seconds left until this counts as hanging; 0: nothing is running

/// Counts its own steps, so that a laptop that was asleep in between doesn't count as hanging.
static void hang_guard() {
    for (;; Sleep(500)) {
        int n = g_patience;
        if (n > 0 && g_patience.compare_exchange_strong(n, n - 1) && n == 1) {
            send({{"fatal", "hangs"}});
            TerminateProcess(GetCurrentProcess(), 3);
        }
    }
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

struct Answer { long long id; Clock::time_point start; double first = 0; int pieces = 0; std::string text; bool stopped = false; std::string until, all; bool ended = false; bool quiet = false; };
static bool on_token(const char * t, void * p) {
    auto * a = (Answer *) p;
    g_patience = 40;
    if (g_closed && !g_only_file) a->stopped = true;
    if (g_cancel >= a->id) a->stopped = true;
    if (a->stopped) return false;
    if (!a->pieces++) a->first = since(a->start);
    if (a->quiet) return true;
    a->all += t;
    a->text += t;
    if (const size_t w = whole(a->text)) { send({{"id", a->id}, {"t", a->text.substr(0, w)}}); a->text.erase(0, w); }
    if (!a->until.empty() && a->all.size() >= a->until.size() && a->all.find(a->until, a->all.size() - std::min(a->all.size(), a->until.size() + strlen(t))) != std::string::npos) a->ended = true;
    return !a->ended;
}

int wmain(int argc, wchar_t ** argv) {
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    if (argc < 2) return 2;
    // a crash in the driver's files ends this program without a message box: Cosmos AI goes on with the processor
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    SetUnhandledExceptionFilter([](EXCEPTION_POINTERS *) -> LONG { TerminateProcess(GetCurrentProcess(), 4); return EXCEPTION_EXECUTE_HANDLER; });
    std::set_terminate([] { TerminateProcess(GetCurrentProcess(), 5); });
    signal(SIGABRT, [](int) { TerminateProcess(GetCurrentProcess(), 6); }); // ggml calls abort() on errors
    const std::string model = utf8(argv[1]);
    std::wstring sdk = L".", file;
    std::string device = "npu";
    int n_ctx = 4096, n_ubatch = 256, power = GENIEX_POWER_MODE_BURST, limit = 0;
    bool log = false;
    for (int i = 2; i < argc; i++) {
        const std::wstring o = argv[i];
        if (o == L"--log") { log = true; continue; }
        if (i + 1 >= argc) break;
        const wchar_t * v = argv[++i];
        if (o == L"--sdk") sdk = v;
        if (o == L"--file") file = v;
        if (o == L"--device") device = utf8(v);
        if (o == L"--ctx") n_ctx = _wtoi(v);
        if (o == L"--ubatch") n_ubatch = _wtoi(v);
        if (o == L"--power") power = _wtoi(v);
        if (o == L"--limit") limit = _wtoi(v);
        if (o == L"--journal") g_journal = CreateFileW(v, FILE_APPEND_DATA, FILE_SHARE_READ, nullptr, OPEN_ALWAYS, FILE_FLAG_WRITE_THROUGH, nullptr);
    }
    auto fail = [](const char * what, int code, const char * why = "") { const json j = {{"fatal", what}, {"code", code}, {"why", why ? why : ""}}; send(j); note(j); return 1; };

    std::ifstream f;
    if (file.empty()) {
        std::thread([] { reader(std::cin); }).detach();
        std::thread(hang_guard).detach();
    } else {
        f.open(file.c_str());
        reader(f);
        g_only_file = true;
    }
    g_patience = 90; // for loading the model
    if (limit > 0) CreateThread(nullptr, 0, watch, (void *) (INT_PTR) limit, 0, nullptr);

    wchar_t full[2048];
    if (GetFullPathNameW(sdk.c_str(), 2048, full, nullptr)) sdk = full;
    SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    // the plugins are in folders next to geniex.dll, or in "lib" beside its "bin"
    std::wstring plugins = sdk;
    if (GetFileAttributesW((plugins + L"\\llama_cpp").c_str()) == INVALID_FILE_ATTRIBUTES) plugins = sdk + L"\\..\\lib";
    if (GetFullPathNameW(plugins.c_str(), 2048, full, nullptr)) plugins = full;
    for (const auto & d : {sdk, plugins, plugins + L"\\llama_cpp"}) AddDllDirectory(d.c_str());
    _wputenv_s(L"GENIEX_PLUGIN_PATH", plugins.c_str());
    // GenieX would copy the whole model into memory of its own. Like this, the 1.6 GB lookup table stays in the file.
    _wputenv_s(L"GGML_HEXAGON_HOSTBUF", L"0");
    const HMODULE h = LoadLibraryW((sdk + L"\\geniex.dll").c_str());
    if (!h) return fail("geniex.dll", (int) GetLastError());
#define GET(name) auto p_##name = (decltype(&geniex_##name)) (void *) GetProcAddress(h, "geniex_" #name); if (!p_##name) return fail(#name, (int) GetLastError())
    GET(init); GET(deinit); GET(set_log); GET(set_log_level); GET(get_error_message); GET(version); GET(free);
    GET(get_device_list); GET(resolve_device); GET(llm_create); GET(llm_destroy); GET(llm_reset); GET(llm_generate);
#undef GET
    auto why = [&](int r) { return p_get_error_message((geniex_ErrorCode) r); };

    p_set_log_level(log ? GENIEX_LOG_LEVEL_INFO : GENIEX_LOG_LEVEL_WARN);
    p_set_log([](geniex_LogLevel, const char * s) { fputs(s, stderr); if (*s && s[strlen(s) - 1] != '\n') fputc('\n', stderr); });
    int r = p_init();
    if (r) return fail("init", r, why(r));

    json names = json::array();
    geniex_GetDeviceListInput di{"llama_cpp"};
    geniex_GetDeviceListOutput dl{};
    if (!p_get_device_list(&di, &dl)) for (int i = 0; i < dl.device_count; i++) names.push_back(std::string(dl.device_ids[i]) + ": " + dl.device_names[i]);
    send({{"geniex", p_version()}, {"devices", names}});

    geniex_ResolveDeviceInput ri{};
    ri.plugin_id = "llama_cpp"; ri.mode = device.c_str(); ri.ngl_default = -1;
    geniex_ResolveDeviceOutput ro{};
    r = p_resolve_device(&ri, &ro);
    if (r) return fail("device", r, why(r));
    if (ro.warning) send({{"warning", ro.warning}});

    const auto t0 = Clock::now();
    geniex_LlmCreateInput ci{};
    ci.model_path = model.c_str();
    ci.plugin_id = "llama_cpp";
    ci.device_id = ro.device_id;
    ci.config.n_ctx = n_ctx;
    ci.config.n_ubatch = n_ubatch;
    ci.config.load_mode = "mmap";
    ci.config.lazy_mode = "on";
    ci.config.n_gpu_layers = ro.ngl;
    ci.config.power_mode = (geniex_PowerMode) power;
    geniex_LLM * llm = nullptr;
    r = p_llm_create(&ci, &llm);
    if (r || !llm) return fail("model", r, why(r));
    json ready = {{"ready", true}, {"load_ms", (int) (since(t0) * 1000)}, {"device", device}, {"device_id", ro.device_id ? ro.device_id : ""}, {"ngl", ro.ngl}};
    ready.update(use());
    send(ready);
    note(ready);

    g_patience = 0;
    std::string before; // the last request of the agent and its answer: what the model has read
    while (true) {
        json q;
        {
            std::unique_lock<std::mutex> l(g_lock);
            g_wake.wait(l, [] { return g_closed || !g_queue.empty(); });
            if ((g_closed && !g_only_file) || g_queue.empty()) break;
            q = std::move(g_queue.front());
            g_queue.pop_front();
        }
        const bool parts = q.contains("parts") && q["parts"].is_array();
        std::string joined;
        if (parts) for (const auto & p : q["parts"]) if (p.is_array() && p.size() == 2 && p[0].is_string() && p[1].is_boolean())
            joined += p[1].get<bool>() ? p[0].get<std::string>() : unmarked(p[0].get<std::string>());
        const std::string prompt = parts ? joined : q.contains("raw") ? q.value("raw", "") : "<|turn>system\n" + plain(q.value("system", "")) + "<turn|>\n<|turn>user\n" + plain(q.value("user", "")) + "<turn|>\n<|turn>model\n";
        geniex_SamplerConfig sc{};
        sc.temperature = q.value("temp", 0.0f);
        sc.top_k = 64;
        sc.top_p = 0.95f;
        sc.seed = q.value("seed", 1);
        sc.set_fields = GENIEX_SAMPLER_FIELD_TEMPERATURE;
        geniex_GenerationConfig gc{};
        const int max_new = q.value("max", 800);
        gc.max_tokens = std::max(1, max_new);
        gc.sampler_config = &sc;
        const char * ends[] = {"<turn|>"};
        gc.stop = ends; gc.stop_count = 1;
        bool keep = q.value("keep", false);
        if (parts) {
            // Gemma remembers the nearest words in more detail and forgets those details further back. After dropping more than a
            // few words of what it has read, it has to read everything again.
            size_t same = 0;
            while (same < before.size() && same < prompt.size() && before[same] == prompt[same]) same++;
            keep = same > 0 && before.size() - same < 600;
        }
        if (!keep) p_llm_reset(llm);
        before.clear();
        note({{"begin", q.value("id", 0LL)}, {"name", q.value("name", "")}});
        // a long prompt in pieces: each time a longer beginning of it, of which GenieX reads only the new part
        const auto t1 = Clock::now();
        double paused = 0;
        long long ahead = 0;
        if (const size_t piece = q.value("piece", 0); piece > 0) for (size_t n = piece; n < prompt.size(); n += piece) {
            while (n < prompt.size() && ((unsigned char) prompt[n] & 0xC0) == 0x80) n++;
            const std::string part = prompt.substr(0, n);
            geniex_GenerationConfig g1{};
            g1.max_tokens = 1; g1.sampler_config = &sc;
            geniex_LlmGenerateInput i1{};
            i1.prompt_utf8 = part.c_str(); i1.config = &g1; i1.on_token = [](const char *, void *) { return true; };
            geniex_LlmGenerateOutput o1{};
            g_patience = 60;
            r = p_llm_generate(llm, &i1, &o1);
            g_patience = 0;
            if (o1.full_text) p_free(o1.full_text);
            if (r) { note({{"piece", n}, {"error", r}}); break; }
            ahead += o1.profile_data.prompt_tokens;
            const int ms = q.value("pause", 0);
            Sleep(ms);
            paused += ms / 1000.0;
        }
        const double pieces = since(t1);
        Answer a{q.value("id", 0LL), Clock::now()};
        a.until = q.value("until", "");
        a.quiet = max_new == 0;
        if (g_cancel >= a.id) { send({{"id", a.id}, {"done", "cancel"}}); continue; }
        g_patience = parts ? 180 : 60; // the agent's chats are much longer
        geniex_LlmGenerateInput gi{};
        gi.prompt_utf8 = prompt.c_str(); gi.config = &gc; gi.on_token = on_token; gi.user_data = &a;
        geniex_LlmGenerateOutput go{};
        const double cpu = use()["cpu_s"];
        r = p_llm_generate(llm, &gi, &go);
        const double all = since(a.start);
        g_patience = 0;
        const auto & d = go.profile_data;
        const char * end = a.stopped ? "cancel" : a.ended || (a.quiet && !r) ? "stop" : (r == GENIEX_ERROR_LLM_TOKENIZATION_CONTEXT_LENGTH && !a.pieces) || r == GENIEX_ERROR_LLM_GENERATION_PROMPT_TOO_LONG ? "long"
            : r == GENIEX_ERROR_LLM_TOKENIZATION_CONTEXT_LENGTH || (!r && d.generated_tokens >= gc.max_tokens) ? "length" : r ? "error" : "stop";
        json done = {{"id", a.id}, {"done", end}, {"in", d.prompt_tokens}, {"in_s", a.first}, {"out", d.generated_tokens}, {"out_s", all - a.first}, {"in_per_s", d.prefill_speed}, {"out_per_s", d.decoding_speed}};
        if (r && !a.ended && !a.stopped) done["why"] = why(r);
        if (parts && (!r || a.ended || a.stopped)) before = prompt + a.all;
        done.update(use());
        done["cpu_s"] = (double) done["cpu_s"] - cpu; // processor seconds for this answer: what the NPU takes over
        if (limit > 0) done["low_mb"] = g_low.exchange(~0ULL);
        if (pieces > 0.01) { done["pieces_in"] = ahead; done["pieces_s"] = pieces; done["paused_s"] = paused; }
        send(done);
        done["name"] = q.value("name", ""); done["total_in"] = d.total_prompt_tokens; done["answer"] = go.full_text ? go.full_text : "";
        note(done);
        if (go.full_text) p_free(go.full_text);
    }
    fflush(stdout);
    if (g_only_file) { p_llm_destroy(llm); p_deinit(); return 0; }
    TerminateProcess(GetCurrentProcess(), 0); // nothing is running: this gives the memory back fastest
    return 0;
}
