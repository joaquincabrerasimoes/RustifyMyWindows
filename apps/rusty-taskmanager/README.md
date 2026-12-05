# TaskMaster

A from-scratch replacement for the Windows Task Manager and Resource Monitor, written in Rust with
**zero crate dependencies**. Every Win32/NT API is declared by hand (`src/ffi.rs`, `raw-dylib`) and
the whole UI is custom-drawn with GDI/GDI+ into a back buffer.

* ~1.2 MB single executable, window on screen in < 100 ms
* ~20 MB private memory, ~0.1 % machine CPU at the default 1 s refresh with 400+ processes
* All collection runs on a background sampler thread; the UI only paints immutable snapshots

## Build

```
cargo build --release
target\release\taskmaster.exe
```

Run it elevated (or use *Restart as administrator*) for protected processes, handles of all processes
and the ETW kernel trace that powers per-process network and per-file disk activity.

## Pages

| Page | Contents |
|------|----------|
| Processes | Apps / Background / Windows sections (or tree / flat), heat-map CPU, memory, disk, network, GPU and GPU engine columns, grouped child processes, status (suspended, not responding, efficiency mode) |
| Performance | Win11 resource list with sparklines; CPU (overall or per logical processor, kernel time), Memory (composition bar, SMBIOS speed/slots), every Disk, every Network adapter, every GPU (engines, dedicated / shared memory) and a **classic Windows 7 Overview** with LED meters and group boxes |
| GPU | Deep per-adapter view (see below): vendor telemetry, history charts, per-process GPU memory and engines, runtime / model introspection |
| App history | Per-app CPU time, disk, network, peak memory and launches since TaskMaster started |
| Startup apps | Registry Run keys and Startup folders, enable/disable through StartupApproved |
| Users | Sessions with aggregated resource use, disconnect / sign off |
| Details | Classic Details tab with 30+ selectable columns (handles, GDI/USER objects, I/O, page faults, integrity, command line, ...) |
| Services | All Win32 services; start / stop / restart |
| Resource Monitor | Overview / CPU / Memory / Disk / Network tabs with collapsible sections, process check-box filtering, associated handles (with search) and modules, physical memory map, file-level disk activity, per-address network activity, TCP connections, listening ports and a live graph panel |
| Settings | Look presets and every individual option |

Right-click any process for: end task / end process tree, suspend / resume, priority, affinity,
efficiency mode, create dump file, open file location, search online, properties, copy.

## GPU page

Inspired by [gputaskman](https://github.com/shanselman/gputaskman) ("an htop for what's inside your
GPU"), re-implemented natively in TaskMaster's style. With more than one adapter a sidebar lets you
pick the GPU; with a single adapter it is selected automatically and the sidebar is hidden.

* **Adapter identity** (D3DKMT, vendor neutral): vendor / device / revision, PCI location, discrete /
  integrated, WDDM version, hardware-accelerated scheduling, BIOS and architecture, engine nodes.
* **Telemetry**: NVML for NVIDIA (loaded at run time, never required: temperature, power and limit,
  fan, SM / memory / video clocks, P-state, throttle reasons, memory activity, encoder / decoder,
  PCIe generation, width and traffic, CUDA version, driver model, compute capability, energy) and
  D3DKMT adapter / node performance data for every vendor (temperature, fan RPM, power %, clocks).
* **Charts**: GPU, clock, VRAM, memory activity, temperature, power, encoder, decoder, PCIe — all at
  once or one at a time (click a chart, the *Charts* button or press `C`). Unreported metrics say N/A.
* **Processes**: VRAM charged to each process (`GPU Process Memory\Local Usage`), shared system memory
  (`Non Local Usage`), committed and a paged-out estimate, per-engine-class load (3D, Compute, Copy,
  Decode, Encode), RAM, CPU, NVIDIA context type. Estimates are marked `~`, NVML values `*`.
* **Introspection** (background thread, only while the page is open): runtimes from loaded modules
  (CUDA, HIP, Vulkan, Direct3D, OpenGL, DirectML, ONNX Runtime, ggml / llama.cpp, PyTorch, ...),
  a kind (AI · LLM, AI, 3D / game, Video, Browser, Compute, Compositor), and the models a process
  holds — from its command line, files mapped into memory and GGUF / safetensors headers
  (architecture, parameters, quantization, layers, context, KV-cache estimate) — plus what local
  servers report (Ollama `/api/ps`, LM Studio `/api/v0/models`, llama.cpp `/props` and `/slots`). A
  model is *Confirmed* when two independent sources agree. Servers are only queried with GET
  requests on ports the process is already listening on.
* **Full / Slim** diagnostics (`M`), **active / all** processes (`A`), sort cycling (`S`) and
  **Copy report** (a plain-text snapshot of every adapter and its processes).

## Looks

Five presets (Settings → Look), each fully adjustable afterwards:

* **Windows 11** – dark/light Fluent, sidebar, title-bar search, filled graphs
* **Windows 10** – light, tabs, yellow heat map
* **Windows 7 Classic** – menu bar, classic tabs and buttons, green phosphor graphs, LED meters, status bar
* **Hybrid** – Windows 11 chrome with the classic green graphs, menu bar and status bar
* **Resource Monitor** – opens straight into the Resource Monitor page with the classic graph panel

Individual options: theme (System, Dark, Light, Classic, Midnight, High contrast), accent colour,
sidebar or tabs, modern or standard title bar, graph style (Modern, Classic, Line), row density,
heat map, smooth (antialiased) graphs, menu bar, status bar, process grouping, update speed,
start page, always on top, per-core CPU graphs, kernel times, ETW and GPU collection.

Settings are stored in `%APPDATA%\TaskMaster\settings.ini`.

## Keyboard

`Ctrl+F` search · `Ctrl+1..9` pages, `Ctrl+0` settings · `Del` end task · `Shift+Del` end process tree · `F5` refresh now ·
`Ctrl+Tab` next page · `Alt+F/O/V/H` menus · arrows / PgUp / PgDn / Home / End in lists ·
`Left/Right` collapse / expand groups

## Command line

```
taskmaster --screenshot out.png [--page N] [--preset N] [--theme dark|light|classic|midnight|contrast]
           [--grouping tree|flat] [--size WxH] [--perf N] [--rmtab N] [--gpu N] [--wait TICKS]
```

Pages: 0 Processes, 1 Performance, 2 GPU, 3 App history, 4 Startup, 5 Users, 6 Details, 7 Services,
8 Resource Monitor, 9 Settings.

`--screenshot` renders off-screen after a few samples, writes a PNG and exits (used for testing).

## Source layout

```
build.rs            manifest (PerMonitorV2, ComCtl6) + procedurally generated icon resource
src/ffi.rs          hand-written Win32 / NT / PDH / ETW / DXGI / GDI+ bindings
src/util.rs         formatting, registry, strings, PNG encoder
src/settings.rs     options, presets, ini persistence
src/sampler.rs      background sampler thread -> Arc<Snapshot>
src/sys/            data sources: processes, system, hardware (disk/net/GPU), services/startup/sessions,
                    ETW kernel trace, handles/modules, GPU telemetry + introspection (sys/gpu.rs)
src/ui/             gfx (GDI/GDI+), theme, virtualized table widget, app shell, pages
```
