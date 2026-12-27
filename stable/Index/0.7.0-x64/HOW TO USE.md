# Cosmos Index: on-device AI search

Cosmos Index lets the Cosmos apps find photos by what's in them ("cat on a tree", "Katze auf einem Baum",
"sunset at the beach", "receipt Edeka"). It also writes short summaries of PDFs. It has no window. It runs
as a background **worker** that indexes, plus a **query server** that the apps (Taskbar search, Gallery,
Files, Desktop) start when you search.

## Privacy

Everything runs on this PC. Photos, documents, OCR text, summaries and search queries never leave it.
The only network traffic is the model download that you start yourself (from huggingface.co, plus
nuget.org / Qualcomm for the optional GPU/DSP runtimes). It never downloads on a metered connection
(phone hotspot) unless you add `--force-metered`.

## Quick start

1. **Download AI search** (one time, about 2.1 GB, Wi-Fi only):
   `GalaxyIndex.exe --install-models recommended`
2. **Turn it on**: `GalaxyIndex.exe --autostart on`, then `GalaxyIndex.exe --worker`.
3. **Search** from the taskbar, Gallery or Files. While the PC is plugged in and you aren't using it, photos
   and PDFs get ready in the background. `GalaxyIndex.exe --status` shows one plain line like
   "1 240 photos and 85 documents ready to search."

While it indexes, the taskbar's Now Bar shows "Getting photos ready · 120 / 1 340" with a **Pause** button.
Pause stops it for an hour.

That's all most people need. Everything below is under **Advanced**.

For Cosmos Settings, the simple page should be: a status line (the `simple.line` from `status`), one
**Download AI search** button (or **Remove**), and three switches:
- **Index while charging** (the worker with autostart)
- **AI summaries** (the llm-small pack)
- **Use phone data for downloads** (allow_metered)

Everything else (backend, speed vs. heat, OCR, folders, bigger summary model, GPU/NPU runtimes, benchmark) goes
under one **More settings** entry.

# Advanced

## 1. Install the AI models (one time)

Open Terminal in `C:\Cosmos Suite\GalaxyIndex\` and run:

| Command | What it enables | Download | On disk | Licence |
|---|---|---|---|---|
| `GalaxyIndex.exe --install-models vision` | Photo search (CLIP ViT-B/32 + multilingual text encoder, EN/DE and 50+ languages) | 1.15 GB | ~450 MB | MIT (OpenAI CLIP) + Apache-2.0 |
| `GalaxyIndex.exe --install-models text` | PDF search by meaning (multilingual MiniLM-L12) | 480 MB | ~240 MB | Apache-2.0 |
| `GalaxyIndex.exe --install-models llm-small` | AI summaries, Qwen2.5-0.5B-Instruct 4-bit | 500 MB | ~480 MB | Apache-2.0 |
| `GalaxyIndex.exe --install-models llm-base` | Better AI summaries, Qwen2.5-1.5B-Instruct 4-bit (~3× slower) | 1.12 GB | ~1.1 GB | Apache-2.0 |
| `GalaxyIndex.exe --install-models onnx` | *Optional:* image encoder for ONNX Runtime (needed for the graphics chip and the AI chip) | 440 MB | ~440 MB | MIT |
| `GalaxyIndex.exe --install-models runtime` | *Optional:* ONNX Runtime + DirectML DLLs for the graphics chip (from nuget.org) | ~25 MB | ~40 MB | MIT / Microsoft DirectML licence |
| `GalaxyIndex.exe --install-models npu --accept-qualcomm-licence` | *Optional, Snapdragon X only:* the AI chip (see section 5). Also installs **onnx** | 97 MB + 440 MB | ~240 MB + ~440 MB | MIT + Qualcomm licence |

The installer prints the plan first (URLs, sizes, licence), then progress as JSON lines. Every file is checked
against the SHA-256 recorded for it (or the current Hugging Face listing, if the repo was updated since). Small
config files are checked by exact size and by parsing them. Downloads resume if they're interrupted. The models
are converted on the laptop to f16 (the photo pack keeps only the image half of CLIP), and the originals are
deleted. `--remove-models <pack>` uninstalls a pack.

Minimum for photo search: **vision**. Recommended: **vision + text + llm-small**.

## 2. Start the worker

```
GalaxyIndex.exe --autostart on      (starts with Windows; it waits at ~0 % CPU)
GalaxyIndex.exe --worker            (or start it once now)
GalaxyIndex.exe --index-now         (index right away, without waiting until the laptop is idle)
```

When it indexes:

- Only when the laptop is plugged in and you haven't touched it for 2 minutes (`--set idle_minutes=5`).
- In efficiency mode (EcoQoS, below-normal priority, low memory priority). It computes about half the time and
  sleeps the rest so the laptop stays cool (`--set duty_cycle=0.3` makes it gentler).
- It stops within 2 seconds when you touch the keyboard, touchpad or screen, unplug the laptop, or the battery
  drops below 30 %. It also waits while a game, a film or a stream fills the screen. Next time it carries on from where it stopped and never redoes a file that hasn't changed.
- Photos and videos come from Cosmos Gallery's index, so open Gallery once first. The worker uses Gallery's
  cached thumbnails (fast, and it never downloads OneDrive files). Text recognition (OCR) runs on screenshots
  and on photos that CLIP thinks contain text (receipts, letters, signs). `--set ocr=all` or `ocr=off` changes that.
- Documents (PDF, and also .docx/.txt/.md) come from Documents, Downloads and Desktop.
  To change that, in cmd (not PowerShell): `GalaxyIndex.exe --set doc_folders=[\"D:/Uni\",\"E:/Texts\"]`
  Scanned PDF pages are rendered at 150 dpi and read with Windows OCR (up to 20 pages per PDF).
- AI summaries are written while plugged in and idle, never on battery. The **Summarize** button in Galaxy
  Files works anytime, because you asked for it.

### All drives at once

```
GalaxyIndex.exe --index-all start     (now, on every built-in drive)
GalaxyIndex.exe --index-all pause     (stays paused until you start it again, also after a restart)
GalaxyIndex.exe --index-all stop      (ends the run; what was found stays searchable)
```

Cosmos Settings has a button for this. It doesn't wait until the PC is idle, has no folder-depth or file-count limit,
and goes on after a restart as soon as the worker runs. Cosmos Gallery (0.2.7 or newer) looks for the photos, Cosmos Index
reads the documents. Skipped: Windows, installed programs and games, `AppData`, hidden folders and developer folders such
as `node_modules`. USB sticks, network drives and files that are only in OneDrive are left out. Documents on a drive
that is disconnected stay in the index. AI summaries are made only for Documents, Downloads and Desktop; elsewhere
use **Summarize**.

Afterwards Cosmos Index looks for new documents on all drives once a day, when the PC is idle. `--set all_drives=false`
turns that off and forgets the documents outside your document folders.

For other apps: `Index\all-drives.json` holds the progress (format: `src/alldrives.rs`), and
`--models-info recommended` prints which models are missing.

## 3. Search

The Cosmos apps do this for you. From Terminal:

```
GalaxyIndex.exe --search "Katze auf einem Baum"
GalaxyIndex.exe --search "receipt Edeka" --kinds image
GalaxyIndex.exe --summary "%USERPROFILE%\Downloads\Rechnung.pdf"          (instant, extractive)
GalaxyIndex.exe --summary "%USERPROFILE%\Downloads\Rechnung.pdf" --llm    (AI summary)
GalaxyIndex.exe --status
```

## 4. Measure this laptop (please run once)

```
GalaxyIndex.exe --bench --perf
```

This times every backend that is installed. It uses test images, a German letter and a small PDF that are built
into the exe:

- CPU (candle, pure Rust, NEON)
- ONNX Runtime CPU (fp32 and int8)
- DirectML on the graphics chip
- the AI chip (Snapdragon X, see section 5)

It also checks the text encoders (zero-shot test on the built-in images, English↔German similarity), OCR, PDF
reading, LLM tokens/s and search latency. The results go to `%LOCALAPPDATA%\GalaxyStudio\Index\bench.json`.
The backend setting `auto` (the default) then uses the fastest backend that gave correct results.
On a Snapdragon X it also tries several numbers of threads, once at full speed (for search) and once in efficiency mode
(for indexing), and `threads=auto` uses the best ones. The result belongs to this processor: copied to another PC it is ignored, and
`--status` shows `"bench_from_other_pc": true` until you run `--bench` there.
`--set llm=auto` uses the 1.5B model only if it reached ≥ 5 tokens/s.

## Measured on the Galaxy Book S (21 Dec 2026)

| Backend | ms per photo | Matches the reference |
|---|---|---|
| CPU, candle | 113 | reference |
| CPU, ONNX Runtime fp32 | 81 | 0.99999 → **auto picks this** |
| CPU, ONNX Runtime int8 (Xenova) | 33 | 0.857 (too inaccurate, never auto) |
| GPU, DirectML (Adreno 680) | 620 | 0.99999, but 5–8× slower, never auto |
| AI chip | – | not usable on the Book S (see section 5) |

A mixed-int8 model made from your own thumbnails was tried too. On the Book S it matched only 95.5 %, less than the
98 % it needs, so photo search stays on the exact model.

## On the desktop PC (x64 build)

Search works the same way. After **Download AI search**, run these once so photo search can use the Radeon
(otherwise it runs on the CPU). Start each line when the one before has finished:

```
GalaxyIndex.exe --install-models onnx
GalaxyIndex.exe --install-models runtime
GalaxyIndex.exe --bench
```

The speed test compares the CPU and the graphics card, and `auto` then uses the faster one. The PC has no battery,
so indexing only waits until you haven't touched it for 2 minutes. Section 5 is for the laptops only.

## 5. The AI chip

### Galaxy Book4 Edge and other laptops with a Snapdragon X: new, not tested yet

```
GalaxyIndex.exe --install-models npu --accept-qualcomm-licence
GalaxyIndex.exe --bench
```

- The first line downloads Microsoft's package `Microsoft.ML.OnnxRuntime.QNN` 1.24.4 from nuget.org into `Index\npu` and,
  if it's missing, the **onnx** pack. The package contains files from Qualcomm with their own licence. Read
  `Qualcomm_LICENSE.pdf` in the [package](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.QNN/1.24.4) first:
  you may use the files for your own apps, but not pass them on by themselves, and Qualcomm can end the licence.
- The second line prepares the photo model for the chip (this can take a while, but only once), compares it with the
  processor and lets `auto` use the chip only if it is faster and matches the exact model by at least 98 %.
- Only photos use the chip. Documents, summaries and the search words run on the processor.
- If the chip can't be used, or stops in the middle, the processor goes on. If starting it ends the program twice, it is
  left alone until you run the first line again. `--remove-models npu` removes it.
- While these files are installed, the graphics chip (DirectML) isn't available to Cosmos Index.
- "Visual C++ Redistributable is missing": install the ARM64 version from Microsoft, then try again.

### Galaxy Book S (Hexagon 690 DSP): tested, not usable

Final result (21 Dec 2026, Cosmos Index 0.3.0–0.3.3, run as a normal user and as administrator):

- **Driver:** the DSP driver works. Windows opens `\\.\Dsp\cdsprpc-smd` fine.
- **Samsung's FastRPC client library** (`libcdsprpc.dll` in the `qcadsprpc8180` driver package, from 2020) can't start
  a DSP process from an app. Even Samsung's own signed DSP libraries (`libbenchmark_skel`, `libsysmonquery_skel`) fail
  with -1 within a few milliseconds. That stays the same as administrator, with the PD shell pointed at the driver's
  cDSP folder (`SHELL_SO_PATH`), and with `%DriverData%` pointed at a copy of that folder. Nothing on Windows uses this
  path, so it was most likely never set up for apps.
- **Qualcomm's runtime doesn't fit that library:** every public QAIRT release with Windows v66 files (2.32–2.41) needs
  `remote_session_control`, `remote_handle_control` and `remote_register_dma_handle`, which this 2020 library doesn't
  have. Older releases aren't on Qualcomm's public download server (404). So SNPE and QNN can't reach the DSP.
- **Signing:** the cDSP only has the signed `fastrpc_shell_3` (no unsigned shell), and Qualcomm publishes the v66
  libraries only unsigned. Even with a working client, a production DSP would most likely refuse them.

Getting further would need a newer Qualcomm DSP driver/firmware or Windows test-signing. Cosmos Index doesn't do that:
the DSP also runs audio and sensors, and those are what a bad driver would break. Photo search on the Book S runs on the
CPU (fastest measured, see section 4).

`GalaxyIndex.exe --npu-smoke` stays in as a harmless diagnosis tool (**GalaxyIndex NPU test.bat** only runs it; it
installs nothing). Its report is `Index\npu-smoke.txt`. `--install-models npu`, `--probe-qairt`, `--probe-stubs` and
`--fetch-converter` remain for a future driver update.

## Settings (`%LOCALAPPDATA%\GalaxyStudio\Index\settings.json`, or `--set key=value`)

`backend` (auto | candle-cpu | ort-cpu | ort-cpu-int8 | ort-cpu-int8cal | ort-dml | ort-qnn | snpe-dsp | snpe-aip | snpe-gpu | snpe-cpu),
`all_drives` (false), `duty_cycle` (0.5), `threads` (auto), `idle_minutes` (2), `min_battery` (30), `doc_folders` ([]),
`ocr` (auto | all | off), `llm` (auto | small | base | off), `llm_while_indexing` (true), `index_text_files` (true),
`allow_metered` (false).

## Files

`%LOCALAPPDATA%\GalaxyStudio\Index\`: `images.vec`/`images.jsonl` (photo embeddings, f16),
`docs.vec`/`docs.jsonl` (document passages), `text.jsonl` (OCR text, extracted text, summaries),
`summaries.jsonl` (AI summaries), `models\`, `bench.json`, `perf.jsonl`, `worker.log`, `npu-smoke*.json/.txt`, `npu\`, `qnn\`.
Deleting the folder resets everything.

## Licences

The exe is built from open-source Rust crates: candle (MIT/Apache-2.0), tokenizers (Apache-2.0),
ort (MIT/Apache-2.0), pdf-extract and lopdf (MIT), windows-rs (MIT/Apache-2.0), serde (MIT/Apache-2.0),
zip (MIT) and sha2 (MIT/Apache-2.0). No model, ONNX Runtime, DirectML or Qualcomm file ships with it. They are
downloaded on request, and their licences are listed in section 1 and stored in each pack's `pack.json`.

## What's new in 0.4.2
- The exe now carries its real version. It always said 0.2.1 before, so Cosmos Update could think an old version was installed.
- A document whose indexing was interrupted (you touched the laptop during its AI summary) is no longer stored twice.
- A summary you asked for stays saved, even if the PDF is outside the document folders. Until now the next indexing
  pass threw it away. PDFs summarized before they were indexed now also get search by meaning.
- `--set threads=auto` works, a mistyped setting name is reported, and one unreadable value in `settings.json` no longer
  resets all the others. `--set` keeps settings it doesn't know.
- Desktop PC: the status line and the CPU load in `perf.jsonl` fit a PC without a battery and with more than 8 threads.

## What's new in 0.5.0
- **Index all drives**: photos and documents on every built-in drive, with progress, pause and resume. See section 2.
- Very large collections: texts and passages stay on the disk instead of in memory. 100 000 documents with 500 000 passages
  take about 20 MB of memory and open in about a second (measured on the build machine).
- Documents that were read before the document search was downloaded now get search by meaning afterwards.
- Documents on a disconnected drive are no longer forgotten.
- Folders written with forward slashes (`D:/Uni`) work everywhere.
- A script that reads the output of the first search no longer waits until the search server ends.
- Newer shared updater (1.3.1): no private server details are built in, and private downloads with an access code work.

## What's new in 0.5.1 (bug fixes)
- A full disk or a power cut in the middle of saving could mix up the photo index, so that every later photo was found
  under the wrong words. That can no longer happen, and a damaged index file is rebuilt instead of staying empty.
- **Index all drives** now shows an error when the index can't be saved or the photo model stops working. Before, it said
  it was done.
- When the graphics card stops working in the middle (driver update, standby), photos go on with the processor.
- Older text files (Windows-1252, common in German) keep their umlauts. This applies to files read from now on.
- Reading a slow PDF stops at once when you come back, and a PDF that needs more than 2 GB of memory is skipped.
- Empty text files are no longer read again in every pass, and neither are all documents when the model for search by
  meaning is damaged.
- Photos stay in the index while Cosmos Gallery is still putting its list together again.
- Photo search works right after the download, without waiting for the search server to restart.
- "Getting photos ready" no longer stays in the taskbar after the indexer was ended in the middle.
- Photos stored sideways (portrait photos of many phones) can't be squeezed any more before text recognition.
- Two model downloads at the same time no longer damage each other.

## What's new in 0.5.2
- Fixed: on a PC without a photo or document index, indexing stopped at once with "Access is denied. (os error 5)".
  This came with 0.5.1.
- The message for a failed save no longer guesses that the disk is full.
- New check: `GalaxyIndex.exe --check-storage` tests saving with a small index in the temp folder. Your own index isn't touched.

## What's new in 0.7.0
- Files with the searched word itself come first, then those where a word begins with it, then those that only have it
  somewhere inside.
- The same search always gives the same order. Results that fit equally well used to change places each time.
- Indexing waits while something fills the screen: a game, a film or a stream in Cosmos Play.

## What's new in 0.6.0
- For the Galaxy Book4 Edge: photo search can use the laptop's AI chip (section 5). Not tested on the laptop yet.
- A speed test from another PC no longer decides which chip is used here.
- The number of threads follows the number of fast cores, and `--bench` finds the best one on a Snapdragon X.
- Cosmos Index no longer names the Book S's chips on other laptops.

## Instant file search

`GalaxyFind.exe` beside this file finds any file on the built-in drives by its name. Cosmos Taskbar and Cosmos Files
use it in their search. It is off until you turn it on there, or here: `GalaxyFind.exe --install`. Windows asks for an
administrator once, because it runs as a Windows service. `GalaxyFind.exe --uninstall` removes it again.
