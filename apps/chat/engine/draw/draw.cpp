// GalaxyAIEngineDraw: draws a picture from a description for Cosmos AI on this PC. No network. It draws one picture and
// ends, which gives all memory back; ending the process stops it.
//
//   GalaxyAIEngineDraw --model <flux.gguf> --reads <qwen3.gguf> --last <decoder.safetensors> [--gpu 1] [--threads N] [--log file]
//
// One JSON object on stdin:  {"prompt":"…","w":768,"h":768,"seed":1,"steps":4,"to":"path.ppm"}
// One per line on stdout:    {"do":"load|read|draw|finish","p":0.5}   {"done":"ok|memory|error"}
// The picture is a binary PPM file (P6, 8 bits), which the app turns into a PNG.
#include "stable-diffusion.h"
#include "json.hpp"

#include <algorithm>
#include <cstdio>
#include <cstdlib>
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
#include <fcntl.h>
#include <io.h>
#endif

using json = nlohmann::ordered_json;

static std::mutex g_out;
static void send(const json & j) {
    std::lock_guard<std::mutex> l(g_out);
    const std::string s = j.dump(-1, ' ', false, json::error_handler_t::replace) + "\n";
    fwrite(s.data(), 1, s.size(), stdout);
    fflush(stdout);
}

// One thread for each of the fastest cores: the arithmetic is the limit here, not the memory.
static int cores() {
    int n = 0;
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
            if (cls > best) { best = cls; n = 0; }
            if (cls == best) n++;
        }
    }
#endif
    return n > 0 ? n : std::max(1, sd_get_num_physical_cores());
}

static bool save(const sd_tensor_t * t, const std::string & to) {
    // [channels, width, height], the first one next to each other
    if (!t || sd_tensor_rank(t) != 3 || sd_tensor_dim(t, 0) != 3 || sd_tensor_type(t) != SD_TENSOR_U8) return false;
    std::ofstream f(std::filesystem::u8path(to), std::ios::binary);
    f << "P6\n" << sd_tensor_dim(t, 1) << " " << sd_tensor_dim(t, 2) << "\n255\n";
    f.write((const char *) sd_tensor_data(t), (std::streamsize) sd_tensor_byte_size(t));
    f.close();
    return !f.fail();
}

static int run(const std::string & model, const std::string & reads, const std::string & last, bool gpu, int threads, const std::string & log) {
    static FILE * log_file = log.empty() ? nullptr : fopen(log.c_str(), "wb");
    sd_set_log_callback([](enum sd_log_level_t, const char * text, void *) { if (log_file) { fputs(text, log_file); fflush(log_file); } }, nullptr, false);
    std::string line;
    if (!std::getline(std::cin, line)) return 2;
    const json rq = json::parse(line, nullptr, false);
    if (!rq.is_object()) return 2;
    std::string prompt = rq.value("prompt", "");
    // the library reads marks such as <image:file> in a description
    prompt.erase(std::remove_if(prompt.begin(), prompt.end(), [](char c) { return c == '<' || c == '>'; }), prompt.end());

    bool ok = true;
    auto with = [&](sd_status_t s) { ok = ok && s == SD_STATUS_OK; };
    sd_ctx_opt_t * co = sd_ctx_opt_create();
    with(sd_opt_set_string(co, "diffusion_model_path", model.c_str()));
    with(sd_opt_set_string(co, "llm_path", reads.c_str()));
    with(sd_opt_set_string(co, "vae_path", last.c_str()));
    with(sd_opt_set_int(co, "n_threads", threads > 0 ? threads : cores()));
    with(sd_opt_set_string(co, "attn_type", "off,diffusion=flash"));
    with(sd_opt_set_bool(co, "run_once", true)); // each part gives its memory back after its work
    if (!gpu) with(sd_opt_set_string(co, "backend", "cpu"));
    sd_ctx_t * ctx = nullptr;
    with(sd_ctx_create(co, &ctx));
    sd_opt_free(co);

    const sd_progress_options_t quiet = {};
    if (ok) with(sd_ctx_set_progress_callback(ctx, [](const sd_generation_progress_t * p, void *) {
        const std::string stage = p->stage ? p->stage : "";
        if (stage != "sampling" && stage != "loading") return;
        static std::string before;
        static int64_t at = -1;
        const int64_t now = p->total > 0 ? p->completed * 100 / p->total : 0;
        if (stage == before && now == at) return;
        before = stage;
        at = now;
        send({{"do", stage == "sampling" ? "draw" : "load"}, {"p", now / 100.0}});
    }, nullptr, &quiet));

    sd_img_gen_opt_t * io = sd_img_gen_opt_create();
    auto side = [&](const char * k) { return std::clamp(rq.value(k, 768), 256, 1536) / 16 * 16; };
    with(sd_opt_set_string(io, "prompt", prompt.c_str()));
    with(sd_opt_set_int(io, "width", side("w")));
    with(sd_opt_set_int(io, "height", side("h")));
    with(sd_opt_set_int(io, "seed", rq.value("seed", 1)));
    with(sd_opt_set_int(io, "sample.steps", rq.value("steps", 4)));
    with(sd_opt_set_float(io, "sample.guidance.txt_cfg", 1.0));
    with(sd_opt_set_string(io, "sample.method", "euler"));
    sd_result_t * r = nullptr;
    const sd_status_t s = ok ? sd_generate_image(ctx, io, &r) : SD_STATUS_INVALID_ARGUMENT;
    const bool there = s == SD_STATUS_OK && sd_result_get_image_count(r) == 1 && save(sd_result_get_image(r, 0), rq.value("to", ""));
    if (!there && log_file) { fputs(sd_get_last_error() ? sd_get_last_error() : "", log_file); fflush(log_file); }
    send({{"done", there ? "ok" : s == SD_STATUS_OUT_OF_MEMORY ? "memory" : "error"}});
    return there ? 0 : 1;
}

#ifdef _WIN32
int wmain(int argc, wchar_t ** wargv) {
    // it takes a while, so everything else on the PC goes first
    SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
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
    std::string model, reads, last, log;
    bool gpu = false;
    int threads = 0;
    for (size_t i = 1; i + 1 < a.size(); i += 2) {
        if (a[i] == "--model") model = a[i + 1];
        if (a[i] == "--reads") reads = a[i + 1];
        if (a[i] == "--last") last = a[i + 1];
        if (a[i] == "--gpu") gpu = a[i + 1] == "1";
        if (a[i] == "--threads") threads = atoi(a[i + 1].c_str());
        if (a[i] == "--log") log = a[i + 1];
    }
    if (model.empty() || reads.empty() || last.empty()) { fputs("GalaxyAIEngineDraw --model f --reads f --last f [--gpu 1] [--threads N]\n", stderr); return 2; }
    int r = 1;
    try { r = run(model, reads, last, gpu, threads, log); } catch (const std::bad_alloc &) { send({{"done", "memory"}}); } catch (...) { send({{"done", "error"}}); }
    fflush(stdout);
    _Exit(r);
}
