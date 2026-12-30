# Rusty Task Manager

A from-scratch replacement for the Windows Task Manager and Resource Monitor, written in Rust with
**zero crate dependencies**. Every Win32/NT API is declared by hand (`src/ffi.rs`, `raw-dylib`) and
the whole UI is custom-drawn with GDI/GDI+ into a back buffer.

* ~1.2 MB single executable, window on screen in < 100 ms
* ~20 MB private memory, ~0.1 % machine CPU at the default 1 s refresh with 400+ processes
* All collection runs on a background sampler thread; the UI only paints immutable snapshots

## Build

```
cargo build --release
target\release\rusty-taskmanager.exe
```

Run it elevated (or use *Restart as administrator*) for protected processes, handles of all processes
and the ETW kernel trace that powers per-process network and per-file disk activity.

## Pages

| Page | Contents |
|------|----------|
| Processes | Apps / Background / Windows sections (or tree / flat), heat-map CPU, memory, disk, network, GPU and GPU engine columns, grouped child processes, status (suspended, not responding, efficiency mode) |
| Performance | Win11 resource list with sparklines; CPU (overall or per logical processor, kernel time), Memory (composition bar, SMBIOS speed/slots), every Disk, every Network adapter, every GPU (engines, dedicated / shared memory) and a **classic Windows 7 Overview** with LED meters, group boxes and per-device history graphs (per core, RAM in use vs. committed (in a virtual machine also what the host has reserved for it, on the scale of all its memory), per disk, per adapter, GPU 3D / dedicated / shared memory). Virtual network adapters (Hyper-V vEthernet, WSL, Docker, VirtualBox, VMware) and removable USB disks are hidden by default; the toolbar's *Show vEthernets* / *Show removable disks* buttons bring them back |
| GPU | Deep per-adapter view (see below): vendor telemetry, history charts, per-process GPU memory and engines, runtime / model introspection |
| Virtualization | Where memory that no process accounts for goes: Hyper-V / WSL 2 VMs, WSL distributions, Docker / Podman containers, VMware / VirtualBox / QEMU guests (see below) |
| App history | Per-app CPU time, disk, network, peak memory and launches since Rusty Task Manager started |
| Startup apps | Registry Run keys and Startup folders, enable/disable through StartupApproved |
| Users | Sessions with aggregated resource use, disconnect / sign off |
| Details | Classic Details tab with 30+ selectable columns (handles, GDI/USER objects, I/O, page faults, integrity, command line, ...) |
| Services | All Win32 services; start / stop / restart |
| Resource Monitor | Overview / CPU / Memory / Disk / Network tabs with collapsible sections, process check-box filtering, associated handles (with search) and modules, physical memory map, file-level disk activity, per-address network activity, TCP connections, listening ports and a live graph panel |
| Settings | Look presets and every individual option |

**Memory in use vs. allocated.** The Memory column is the private working set, the RAM a process is
using right now. The optional **Memory (allocated)** column (Processes tab; "Memory (allocated, commit
size)" on the Details tab) is the commit charge: private memory the process has allocated, whether it
is in RAM, paged out, or not touched yet. Its header shows the system's commit as a percentage of the
commit limit. Turn it on by right-clicking any column header.

Right-click any process for: end task / end process tree, suspend / resume, priority, affinity,
efficiency mode, create dump file, open file location, search online, properties, copy.

## GPU page

Inspired by [gputaskman](https://github.com/shanselman/gputaskman) ("an htop for what's inside your
GPU"), re-implemented natively in Rusty Task Manager's style. With more than one adapter a sidebar lets you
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

## Virtualization page

The Processes tab never adds up to the memory "In use", and VMs are a big reason. Windows charges WSL 2,
Docker-on-WSL and Windows Sandbox guest RAM to minimal `vmmem` / `vmmemWSL` processes that Task Manager
hides. Hyper-V VMs with physically backed memory (Docker Desktop's Hyper-V backend, classic Hyper-V
VMs) are charged to no process at all.

* **Where your memory is**: "in use" is split into process private working sets, VMs & containers,
  kernel & drivers (paged pool resident, non-paged pool, kernel / driver code), file cache, memory
  compression, modified pages and shared / unattributed memory, next to standby and free, with a
  sentence explaining the gap between the Processes tab and "In use".
* **VMs**: Hyper-V partitions from the `Hyper-V VM Vid Partition`, Dynamic Memory and hypervisor
  virtual-processor counters (host memory, guest-visible memory, pressure, CPU), `vmmem` processes,
  and VMware / VirtualBox / QEMU guests (VM name from the command line).
* **WSL**: the WSL 2 VM, every distribution (from the registry) with its running state and, with
  *Guest details* on, its resident memory and top processes, plus the guest kernel's memory (used,
  page cache, free, swap). Rusty Task Manager gets these by running a read-only POSIX `sh` loop over `/proc`
  in distributions that are already running; it never starts a stopped one. `.wslconfig` limits are
  shown, with a hint when the guest page cache is holding host memory.
* **Containers**: every Docker / Podman engine found on `\.\pipe\` (Docker Engine API): containers
  grouped by Compose project with memory (usage − inactive file cache, like `docker stats`), limit,
  CPU, network, block I/O and process count. You can start, stop, restart, pause and resume them.
* **Host Compute Service** (when run as administrator): every compute system with its owner, type,
  commit, private working set and CPU.
* **Actions**: end host processes, terminate a WSL distribution, shut down WSL (returns the VM's
  memory to Windows).
* On the Processes tab, *By type* grouping gets a **Virtual machines & containers** section. It has
  a row for VM memory owned by no process, so the tab adds up. `vmmem`-style processes show their
  full working set.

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

Settings are stored in `%APPDATA%\RustyTaskManager\settings.ini`.

If it closes by itself, look in the same folder: `crash.log` has the crash and where it happened (with a minidump beside it when
Windows allows one), and `last-run.log` how far the last start got. If neither is there, the program could not start at all.

## Make it the default task manager

**Settings → Default task manager → Make Rusty Task Manager the default** (asks for administrator permission):

1. copies the running `rusty-taskmanager.exe` to `C:\Program Files\Rusty Task Manager\`, and
2. sets `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options	askmgr.exe` → `Debugger` to that copy
   (the same mechanism Process Explorer's "Replace Task Manager" uses).

From then on Ctrl+Shift+Esc, the taskbar's *Task Manager* item, Ctrl+Alt+Del and any program that starts `taskmgr.exe` open Rusty Task Manager
(`taskmgr /startup` opens the Startup apps page). Windows' own `Taskmgr.exe` is never renamed or modified, so Windows Update and `sfc`
don't undo the install. **Restore Windows Task Manager** removes the registry value (effective immediately) and deletes the installed
copy (at the next restart if it is running). When you run a newer build, the same section offers **Update installed copy**.
The steps also work from an elevated prompt: `rusty-taskmanager --install` / `rusty-taskmanager --uninstall`.

## Keyboard

`Ctrl+F` search · `Ctrl+H` hide current / show all · `Ctrl+1..9` pages, `Ctrl+0` settings · `Del` end task · `Shift+Del` end process tree · `F5` refresh now ·
`Ctrl+Tab` next page · `Alt+F/O/V/H` menus · arrows / PgUp / PgDn / Home / End in lists ·
`Left/Right` collapse / expand groups

**Hide current (`Ctrl+H`):** on Processes or Details, *Hide current* hides every process that is running right now. Then open
an app or run a command and only what started afterwards is listed, children and helper processes included. That makes it easy to
see what an installer, a script or an app really launches. A banner shows the time it was turned on and how many processes are hidden;
*Show all* (or `Ctrl+H` again) brings everything back. Processes are matched by PID *and* start time, so a reused PID still counts as new.

**Type to find:** click a list (Processes, Details, Services, …) and start typing to jump to the next row whose name starts with what you type.
Letters typed within a second of each other form a word (`ste` → Steam); repeating one letter (`s`, `s`, `s`) cycles through the
rows starting with it; `Backspace` shortens the word. The word shows in a small badge over the list.

## Command line

```
rusty-taskmanager --screenshot out.png [--page N] [--preset N] [--theme dark|light|classic|midnight|contrast]
           [--grouping tree|flat] [--size WxH] [--perf N] [--rmtab N] [--gpu N] [--wait TICKS]
```

Pages: 0 Processes, 1 Performance, 2 GPU, 3 Virtualization, 4 App history, 5 Startup, 6 Users,
7 Details, 8 Services, 9 Resource Monitor, 10 Settings.

`--screenshot` renders off-screen after a few samples, writes a PNG and exits (used for testing).

## Source layout

```
build.rs            manifest (PerMonitorV2, ComCtl6) + procedurally generated icon resource
src/ffi.rs          hand-written Win32 / NT / PDH / ETW / DXGI / GDI+ bindings
src/util.rs         formatting, registry, strings, PNG encoder
src/settings.rs     options, presets, ini persistence
src/sampler.rs      background sampler thread -> Arc<Snapshot>
src/sys/            data sources: processes, system, hardware (disk/net/GPU), services/startup/sessions,
                    ETW kernel trace, handles/modules, GPU telemetry + introspection (sys/gpu.rs),
                    VMs / WSL / containers / memory accounting (sys/virt.rs)
src/ui/             gfx (GDI/GDI+), theme, virtualized table widget, app shell, pages
```
