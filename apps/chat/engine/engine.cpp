// GalaxyAIEngine: runs the language model for Cosmos AI on this PC. No network, no files written.
//
//   GalaxyAIEngine <model.gguf> [--threads N] [--ctx N] [--file requests.jsonl] [--plain]
//
// One JSON object per line. In:  {"id":1,"system":"…","user":"…","max":800,"temp":0.0,"seed":1}   {"cancel":1}
//                           Out: {"ready":true,"load_ms":…}  {"id":1,"read":0.5}  {"id":1,"t":"text"}
//                                {"id":1,"done":"stop|length|cancel|long|error","in":…,"in_s":…,"out":…,"out_s":…}
// With --file it answers the requests in that file and ends (for measuring). Otherwise it
// ends when stdin closes, so it can't outlive Cosmos AI. A process of its own keeps the model's memory out of
// the app: ending it gives everything back, and a crash here doesn't take the window along.
#include "ggml-cpu.h"
#include "llama.h"
#include "nlohmann/json.hpp"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <deque>
#include <fstream>
#include <iostream>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#include <fcntl.h>
#include <io.h>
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

static bool stopped(void *) { return g_closed || g_cancel >= g_current; }

// ---- which cores to use ----
// The fast cores only: with the slow ones of a mixed chip in the team, the fast ones wait for them at every step.
// Where all cores are equal, Windows places the threads. Eight at most by itself: the memory, not the cores,
// limits the writing speed (more is not measured yet; --threads tries it).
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
    p.poll = 50;
}

static std::vector<llama_token> tokens(const llama_vocab * v, const std::string & s, bool special) {
    std::vector<llama_token> t(s.size() + 8);
    const int n = llama_tokenize(v, s.data(), (int) s.size(), t.data(), (int) t.size(), false, special);
    t.resize(std::max(n, 0));
    return t;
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

static int fail(const char * what) {
    send({{"fatal", what}});
    return 1;
}

static int run(const std::string & model_path, int threads, int n_ctx) {
    const auto t0 = Clock::now();
    llama_log_set([](ggml_log_level, const char *, void *) {}, nullptr);
    llama_backend_init();
    llama_model_params mp = llama_model_default_params();
    mp.n_gpu_layers = 0;
    llama_model * model = llama_model_load_from_file(model_path.c_str(), mp);
    if (!model) return fail("model");

    ggml_threadpool_params tp = ggml_threadpool_params_default(4);
    pick_cores(tp, threads);
    ggml_threadpool_t pool = ggml_threadpool_new(&tp);

    llama_context_params cp = llama_context_default_params();
    cp.n_ctx = n_ctx;
    cp.n_batch = cp.n_ubatch = 256; // also how often a long text can be cancelled and shows its progress
    cp.n_threads = cp.n_threads_batch = tp.n_threads;
    cp.swa_full = true; // lets the next request reuse the part of the prompt that stayed the same
    cp.abort_callback = stopped;
    llama_context * ctx = llama_init_from_model(model, cp);
    if (!ctx) return fail("memory");
    if (pool) llama_attach_threadpool(ctx, pool, pool);
    const llama_vocab * vocab = llama_model_get_vocab(model);
    llama_memory_t mem = llama_get_memory(ctx);
    send({{"ready", true}, {"load_ms", (int) (since(t0) * 1000)}, {"threads", tp.n_threads}, {"i8mm", ggml_cpu_has_matmul_int8() != 0}});

    std::vector<llama_token> past; // what the model's memory holds
    while (true) {
        json rq;
        {
            std::unique_lock<std::mutex> l(g_lock);
            g_wake.wait(l, [] { return g_closed || g_only_file || !g_queue.empty(); });
            if (g_closed || g_queue.empty()) break;
            rq = std::move(g_queue.front());
            g_queue.pop_front();
        }
        const long long id = rq.value("id", 0LL);
        g_current = id;

        // Gemma 4's chat format without thinking. The person's text is never read as control tokens.
        std::vector<llama_token> in = {llama_vocab_bos(vocab)};
        auto add = [&](const std::string & s, bool special) { auto t = tokens(vocab, s, special); in.insert(in.end(), t.begin(), t.end()); };
        add("<|turn>system\n", true);
        add(rq.value("system", ""), false);
        add("<turn|>\n<|turn>user\n", true);
        add(rq.value("user", ""), false);
        add("<turn|>\n<|turn>model\n", true);

        const int max_new = rq.value("max", 800);
        if ((int) in.size() + std::min(max_new, 256) > n_ctx) {
            send({{"id", id}, {"done", "long"}, {"in", in.size()}, {"limit", n_ctx - 256}});
            continue;
        }

        size_t keep = 0;
        while (keep < past.size() && keep + 1 < in.size() && past[keep] == in[keep]) keep++;
        if (!llama_memory_seq_rm(mem, 0, (llama_pos) keep, -1)) { llama_memory_clear(mem, true); keep = 0; }
        past.resize(keep);

        std::string why = "stop";
        auto t = Clock::now();
        for (size_t p = keep; p < in.size();) {
            const int n = (int) std::min<size_t>(in.size() - p, cp.n_batch);
            const int r = stopped(nullptr) ? 2 : llama_decode(ctx, llama_batch_get_one(in.data() + p, n));
            if (r != 0) { why = r == 2 ? "cancel" : "error"; break; }
            p += n;
            past.insert(past.end(), in.begin() + p - n, in.begin() + p);
            if (p < in.size()) send({{"id", id}, {"read", (double) (p - keep) / (double) (in.size() - keep)}});
        }
        const double in_s = since(t);

        int out = 0;
        t = Clock::now();
        if (why == "stop") {
            llama_sampler * smpl = llama_sampler_chain_init(llama_sampler_chain_default_params());
            const float temp = rq.value("temp", 0.0f);
            if (temp <= 0) {
                llama_sampler_chain_add(smpl, llama_sampler_init_greedy());
            } else {
                llama_sampler_chain_add(smpl, llama_sampler_init_top_k(64));
                llama_sampler_chain_add(smpl, llama_sampler_init_top_p(0.95f, 1));
                llama_sampler_chain_add(smpl, llama_sampler_init_temp(temp));
                llama_sampler_chain_add(smpl, llama_sampler_init_dist(rq.value("seed", 1u)));
            }
            std::string text;
            while (true) {
                llama_token tok = llama_sampler_sample(smpl, ctx, -1);
                if (llama_vocab_is_eog(vocab, tok)) break;
                char piece[256];
                const int n = llama_token_to_piece(vocab, tok, piece, sizeof piece, 0, false);
                if (n > 0) text.append(piece, n);
                out++;
                if (const size_t w = whole(text)) { send({{"id", id}, {"t", text.substr(0, w)}}); text.erase(0, w); }
                if (out >= max_new || (int) past.size() + 1 >= n_ctx) { why = "length"; break; }
                const int r = stopped(nullptr) ? 2 : llama_decode(ctx, llama_batch_get_one(&tok, 1));
                if (r != 0) { why = r == 2 ? "cancel" : "error"; break; }
                past.push_back(tok);
            }
            llama_sampler_free(smpl);
        }
        send({{"id", id}, {"done", why}, {"in", in.size() - keep}, {"in_s", in_s}, {"out", out}, {"out_s", since(t)}});
    }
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
    if (a.size() < 2) { fputs("GalaxyAIEngine <model.gguf> [--threads N] [--ctx N] [--file requests.jsonl]\n", stderr); return 2; }
    int threads = 0, n_ctx = 6144;
    std::string file;
    for (size_t i = 2; i + 1 < a.size(); i += 2) {
        if (a[i] == "--threads") threads = atoi(a[i + 1].c_str());
        if (a[i] == "--file") file = a[i + 1];
        if (a[i] == "--ctx") n_ctx = atoi(a[i + 1].c_str());
    }
    if (file.empty()) {
        std::thread([] { reader(std::cin); }).detach();
    } else {
        std::ifstream f(file);
        reader(f);
        g_closed = false;
        g_only_file = true;
    }
    const int r = run(a[1], threads, n_ctx);
    fflush(stdout);
    _Exit(r); // the reader may still wait for input
}
