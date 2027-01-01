# Modern app host on Windows 11 build 26200

## Decision

**Partly, in ordinary user mode.** **Seen** in `windows.immersiveshell.serviceprovider.dll!CImmersiveShellController::ComponentsThreadProc`: the controller publishes `CLSID_ImmersiveShell` from its caller's process and constructs the objects selected by `IImmersiveShellCreationBehavior`. **Seen** in `twinui.pcshell.dll!ComponentCreator::ComponentCreator`: three registered creator classes and a direct COM path construct the default components. **Guess:** an unsigned process can supply its own behavior and request the app components without `ShellAppRuntime.exe`; test `host serve` on an empty VM desktop. The obstacles are the still unproved dependency graph for a working UWP view and private build-specific interfaces. No signature check appeared in the inspected startup path. [host.rs](../../apps/Rusty%20Shell/src/host.rs) is an opt-in VM test of that route; it is not ready for users.

**Seen** in `win32kfull.sys!NtUserSetShellWindowEx`, `RegisterShell`, `NtUserAcquireIAMKey`, `NtUserEnableIAMAccess`: a shell window must be top-level and owned by the caller; only one can be registered on a desktop. The registered shell process owns the IAM key. The inspected paths have no Microsoft-signature, package-identity or protected-process check. `NtUserSetShellWindowEx` checks UIPI access (`0x2000`) in one feature branch. This does not grant access to every window band; those checks need a separate trace. **Guess:** an ordinary medium-integrity process can claim an empty desktop; test `SetShellWindow`, `GetShellWindow` and `GetLastError` in a disposable VM. No bypass is proposed.

The observed user effects and existing workaround are in [windows-shell.md](../windows-shell.md). Private method layouts, offsets and component sets are build dependent; even a 26200 update may differ.

## Startup and discovery

1. **Seen** in `ShellAppRuntime.exe!wWinMain` and `ShellObject::RunShellToCompletion`: the executable checks a debugger setting, handles Cloud PC branding and attempts to restart unelevated when elevated. Its shell object optionally performs legacy shell initialization, sets shutdown order, initializes OLE and runs logon tasks, prepares audio and Start-menu item caching, creates a desktop window and optional task-manager helper, then builds the immersive shell. It signals shell startup, creates a tray substitute and readiness event, and enters a message loop. The startup path also handles packaged startup tasks. These duties need separate ownership in a replacement shell. [apphost.rs](../../apps/Rusty%20Explorer/src/apphost.rs) marks startup tasks as done before launching this executable.
2. **Seen** in `ShellAppRuntime.exe!ShellObject::CreateImmersiveShell`: it creates `CLSID_ImmersiveShellBuilder` `{C71C41F1-DDAD-42DC-A8FC-F5BFC61DF957}` for `IImmersiveShellBuilder` `{1C56B3E4-E6EA-4CED-8A74-73B72C6BD435}`. If configured, it queries `IImmersiveShellBuilder2` `{2EB59B15-1487-40CE-916E-EF65330DD224}` and calls `SetShellScenario(DWORD)`. **Seen** in `twinui.pcshell.dll!CImmersiveShellBuilder::CreateImmersiveShellController`: the builder returns only a controller; it installs either a Winlogon configuration behavior or the built-in behavior. There is no getter for wrapping that behavior.
3. **Seen** in `windows.immersiveshell.serviceprovider.dll!CImmersiveShellController::Start` and its startup worker: a shell window must already belong to the same process. The wrong-owner path returns `0x8001010E`. The worker registers `CLSID_ImmersiveShell` `{C2F03A33-21F5-47FA-B4BB-156362A2F239}` with `CLSCTX_LOCAL_SERVER=4` and registration flags `0x11` (multiple use, agile). An already-registered class object gives `0x800401F6`. It makes a dispatcher queue, proffers `IImmersiveShellDispatcherQueue` `{CF9ADE30-F74A-4D0E-B7C9-5C616887E757}`, builds selected global and per-monitor components, publishes `WNF_SHEL_IMMERSIVE_SHELL_RUNNING`, and runs a message loop. `Stop` signals and joins the worker, which revokes the class object. No independent AppID or `CoInitializeSecurity` call was found in the inspected startup path; other COM security configuration remains untraced.
4. **Seen** in `explorer.exe!CTray::_StartImmersiveShell` and `_StartImmersiveShellAndTaskbar`: Explorer reaches the immersive-shell startup through its tray. **Documented:** [Shell Launcher](https://learn.microsoft.com/windows/configuration/shell-launcher/) provides a supported custom-shell route on Enterprise, Education and IoT editions. Version 2 uses `CustomShellHost.exe` and says a custom desktop shell can launch UWP apps; the page does not document this private controller contract and excludes deployment before OOBE. **Documented:** [Server Core](https://learn.microsoft.com/windows-server/administration/server-core/what-is-server-core) omits the desktop GUI shell and UWP notification support, so it is not evidence that a client UWP view can run without the immersive host.

## Interfaces

Order below is after `IUnknown` slots 0–2. **Seen** in the corresponding `twinui.pcshell.dll` and `windows.immersiveshell.serviceprovider.dll` vtables and call sites. All are private except `IServiceProvider` and `IProfferService`.

| Interface / IID | Methods in vtable order |
|---|---|
| `IImmersiveShellBuilder` `{1C56B3E4-E6EA-4CED-8A74-73B72C6BD435}` | 3 `CreateImmersiveShellController(IImmersiveShellController**)` |
| `IImmersiveShellBuilder2` `{2EB59B15-1487-40CE-916E-EF65330DD224}` | 3 `SetShellScenario(DWORD)` |
| `IImmersiveShellController` `{D6948331-EAF5-4365-86AC-D8D1D03B4600}` | 3 `Start()`, 4 `Stop()`, 5 `SetCreationBehavior(IImmersiveShellCreationBehavior*)` |
| `IImmersiveShellCreationBehavior` `{AC46F07F-3544-48D9-B2D3-F57B388AE361}` | 3 `OnImmersiveShellThreadStart()`, 4 `OnImmersiveShellThreadStop()`, 5 `OnImmersiveShellCreated(IUnknown*)`, 6 `GetMaximumComponentCount(UINT*)`, 7 `CreateComponent(UINT, REFIID, void**)`, 8 `ShouldCreateComponent(UINT, BOOL*, GUID*)`, 9 `GetPerMonitorComponentCount(int, UINT*)`, 10 `CreatePerMonitorComponent(int, UINT, REFIID, void**)`, 11 `ShouldCreatePerMonitorComponent(int, UINT, BOOL*)` |
| `IImmersiveComponentCreator` `{329E4902-AE76-4A2C-A557-E9C4AA2AB9D8}` | 3 `CreateComponent(REFCLSID, REFIID, void**)` |
| `IServiceProvider` `{6D5140C1-7436-11CE-8034-00AA006009FA}` | 3 `QueryService(REFGUID SID, REFIID IID, void**)`. **Documented:** [QueryService](https://learn.microsoft.com/windows/win32/api/servprov/nf-servprov-iserviceprovider-queryservice%28refguid_refiid_void%29). |
| `IProfferService` `{CB728B20-F786-11CE-92AD-00AA00A74CD0}` | 3 `ProfferService(REFGUID SID, IServiceProvider*, DWORD* cookie)`, 4 `RevokeService(DWORD cookie)`. **Documented:** [IProfferService](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-iprofferservice). |

**Seen** in `twinui.pcshell.dll!ComponentCreator::ComponentCreator`, `CoCreateInstanceImmersiveShellComponentCreator::CreateComponent`: `{65A04334-9DD4-4FA2-94DB-A62922B8BA24}` in `twinui.appcore.dll`, `{D2D94E72-DCDD-420A-B779-197EF796CC85}` in `twinui.dll`, and `{1E35B0D0-49F2-4ACB-A9A5-4D2DA8331B02}` in `twinui.pcshell.dll` expose `IImmersiveComponentCreator`. The fourth creator calls `CoCreateInstance(CLSCTX_INPROC_SERVER)`. **Seen** in `CImmersiveShellCreationBehavior::CreateComponent`: table flag `4` chooses appcore, `2` twinui, `8` pcshell, and `0` direct COM. Flag `1` adds a registration check at HKLM `SOFTWARE\Classes\CLSID\{guid}`; offset 12 holds a scenario exclusion mask, offset 16 an optional exclusion function and offset 24 an availability predicate. **Seen** in `CImmersiveShellComponent::RegisterServiceInformation`: components that follow this pattern proffer their SIDs when sited by the controller. A class name alone does not establish its SIDs.

**Seen** in `CImmersiveShellBuilder::SetShellScenario`: `0` and `1` are accepted, other values become `0`. Scenario `1` excludes the table entries whose mask is `1`, subject to their optional predicates: indices 37, 41, 54, 62, 70, 74, 76, 77, 97, 104, 107, 110, 117, 118, 121–123, 127, 132, 133, 135, 137 and 141. It does not omit the hotkey, launcher, snap, virtual desktop or notification components. **Seen** in `ImmersiveShellComponentsConfiguration::FromWinLogon`: HKLM `Software\Microsoft\Windows NT\CurrentVersion\Winlogon`, value `ImmersiveShellConfiguration`, names a configuration containing `Components`, `PerMonitorComponents` and `PerProxyMonitorComponents`. This replaces the default graph but is machine-wide. `ShellComponentFilter::IsComponentEnabledInProfile` calls `Container.Policy.Manager.dll!GetContainerPolicyBoolEx` when available; it is not a general per-user switch. **Seen** in `modernexecserver.dll!IsMinShellPresent`: `HKLM\System\CurrentControlSet\Services\MinShell\IsPresent=1` influences view-manager phaseout, not this component choice.

## Activation and user impact

**Seen** in `ActivationManager.dll!ViewActivator::RuntimeClassInitialize`: it obtains `SID_ProcessLifetimeManagerControl` `{FD6BD19E-E84F-455B-9FC9-1B00953FCA50}` from `CLSID_ShellServiceHost`, then tries `CoCreateInstance(CLSID_ImmersiveShell, CLSCTX_LOCAL_SERVER, IID_IUnknown)`. That first immersive-shell failure is tolerated there. `ViewActivator::TransferForegroundRightsForView` retries this class after a foreground-rights failure and logs unexpected HRESULTs. **Seen** in `twinapi.appcore.dll!GetImmersiveShellApplicationViewBroker`: it instead creates `CLSID_ImmersiveShellBroker` `{228826AF-02E1-4226-A9E0-99A855E455A6}` as a local server and asks for `IApplicationViewBroker`. `CApplicationView::GetViewDataFromImmersiveShell` treats failure as missing view data. **Seen** in `windows.immersiveshell.serviceprovider.dll!ImmersiveShellBrokerHost::PublishServices` and its creator map: global component 21 is the broker host, and it publishes that broker class object. The candidate host includes it.

**Seen** in `twinui.pcshell.dll!CApplicationViewManager::SubscribeToServices`: the view manager makes the following `QueryService(SID, IID)` calls in order. Each failure returns its HRESULT. The providers are in "Which parts are needed". **Guess:** the enterprise notification host (89) may itself display Microsoft notification UI; observe windows in the VM. If that is required for view startup, a zero Microsoft UI graph needs an independent provider for that SID and IID.

| Order | SID | IID |
|---|---|---|
| 1 | `{BF63999F-7411-40DA-861C-DF72C0FFEE84}` app manager | `{A63390E7-2828-46FB-9AF0-FE36EAE5BAE0}` |
| 2 | `{6C6CBABD-6E36-4F9D-A349-C8852D0E7EE5}` classic windows | `{C16C342E-F6F2-4A8E-86C6-74A6AE2A8A84}` |
| 3 | `{55FA44D3-FE5D-40C3-BC17-14DB2012770A}` | same |
| 4 | `{47094E3A-0CF2-430F-806F-CF9E4F0F12DD}` monitor | `{4D4C1E64-E410-4FAA-BAFA-59CA069BFEC2}` |
| 5–9 | `{5F563EEA-A82C-4693-96AB-44F7C4A1262C}`, `{1258A377-0646-40FD-B5FC-B642B81BEFBA}`, `{4AA32B90-A324-4D8B-AA7E-C8A4B13E5B90}`, `{B19132E0-037D-4A7E-ADE3-B7EBDE5310DD}`, `{CD3D4FAE-01E6-473B-AD74-73F37CD2B64B}` | same as SID |
| 10–11 | `{7860C098-FB29-49AA-A512-ADACC0FFEE84}`, `{F42F750A-64A8-4190-951D-C6F7EF4E4BA1}` | same as SID; `{F8A6C78C-9F19-4417-AAF5-C9807F8AEE4F}` respectively |

**Seen** in the same function: after query 5 it uses that interface before query 10, and it queries `{371E4246-3F0A-4EC6-A471-4D35F63B1164}` from the first returned service. That nested call also fails the subscription. **Documented** in [windows-shell.md](../windows-shell.md): Settings and Store stall without a host. **Guess:** a failed view-manager query is the first fatal call in a reduced host; record each callback and HRESULT in the VM. **Seen** in `ApplicationFrame.dll!CApplicationFrame::SetSystemVisual`: frame visual changes can initialize splash resources and fail with `0x8007139F` when a required frame object is absent. Its vtable caller does not reveal which cross-process message dismisses the splash. The sihost wait also remains untraced; static activation call sites do not identify the active feature branch. Packaged Win32 needs a separate activation comparison.

| Missing part | Effect and severity | Basis |
|---|---|---|
| Shell window or `CLSID_ImmersiveShell` class object | Controller rejects startup; discovery fails. Severe for UWP. | **Seen:** controller worker and ActivationManager ViewActivator |
| App, view, classic-window, monitor or layout service | View manager returns failed `QueryService`; no usable immersive view. Severe. | **Seen:** `CApplicationViewManager::SubscribeToServices` |
| Hotkey and launcher | Microsoft's Win-key and launcher handling should disappear. Low if Rusty Explorer supplies them. | **Seen:** parts 16, 18; effect is **Guess**, test in VM |
| Snap, virtual desktops, Task View | The part that places windows doesn't start. Severe. | **Seen:** "Which parts are needed" |
| Notification and ShellExperience managers | Toast UI may stop; delivery might also change. High until measured. | **Seen:** parts 27, 83; effect is **Guess**, test in VM |
| ShellAppRuntime logon/startup tasks | Sign-in apps may not run if no replacement takes responsibility. High. | **Seen:** `ShellObject::RunShellToCompletion`, Rusty Explorer `apphost.rs` |

## Which parts are needed

`rusty-shell host parts` lists all 149 (and the 11 made for each display) from the DLL of the PC it runs on; the list isn't
kept here. The numbers below are places in that list, on this build only.

**Seen**, by following every `SubscribeToServices` of `twinui.pcshell.dll` and `twinui.dll` to the part that offers each
service (`RegisterServiceInformation`, the class maps). A missing service answers `E_NOTIMPL`; some callers accept that, most
give up. The services the application view manager asks for come from: the application manager (4: three of them, and the
nested one), the window size converter (66), the monitor manager (3), window management events (10), the privileged
operations (0: four of them) and the enterprise notification host (89).

Those parts have needs of their own, and the first selection, made by their names, left out several that are fatal:

| Part | Gives up without |
|---|---|
| Application manager (4) | the two window event dispatchers (7, 8), the idle detector (29) |
| Desktop positioner (68) | tablet mode (45), the people pane (98), **the snap component (44)** |
| Shell positioner (67), full screen positioner, back button (102) | tablet mode (45) |
| Rude window manager, per display | its global one (39), which wants **the virtual desktops (79)** |
| Snap component (44) | **Task View (80)**, the tablet positioners (138), raw input (5) |
| Task View (80) | the touchpad settings (90) |

With these the set closes at 44 of 149. In it there is **no** launcher (18), no hotkeys of Start (16), no notification manager
(27), no shell experience manager (83), no volume pop-up (25). The monitor manager accepts that projection (43) and edge
gestures (34) are missing, and the layout manager ignores a missing launcher.

What this means: a host of ours can probably do without Microsoft's Start and pop-ups, but **its snapping, Task View and
virtual desktops come along**. To be rid of their windows they have to be kept from acting (as `snap.rs` does today), or
replaced by small objects of ours that offer the same services through `IProfferService`; the second is later work.

**Guess:** the analysis sees what a part asks for when it starts, not what it asks for later, and a few requests couldn't be
followed (the drop target, 101; the playback manager, 26, which the event dispatchers ask for). The VM test decides.

## VM plan and open questions

1. **Read-only, low risk:** `rusty-shell host` reports shell ownership and processes; `host parts` reads the DLL as data, verifies PE identity and table anchors, then lists entries. Compare the output on each target image. Way back: exit.
2. **Host startup, medium risk:** in a snapshot with no shell window, run `host serve --seconds 30`. It claims a tiny hidden top-level shell window, supplies its own behavior, starts the controller and calls `Stop` at the timer. Observe startup HRESULT, class object discovery and worker exit. An existing shell window causes refusal. Way back: timer or end VM process, then restore Explorer from the VM console.
3. **App test, high risk:** while serving, activate Settings, Store and packaged Win32 separately. Record the first failed SID/IID query, broker creation, view creation and splash completion. Check that Microsoft's Start and toasts do not appear, and what its snapping and Task View do. Add a component only when a traced dependency demands it. Way back: timer and snapshot restore.
4. **Other builds, medium risk:** repeat static extraction and VM tests for Windows 10 and earlier Windows 11 with matching symbols. **Guess:** the controller/behavior scheme exists there because Explorer hosted modern apps before `ShellAppRuntime.exe`; its GUIDs, table and scenario semantics are unverified. The current code refuses a mismatched DLL pair.

**Open:** whether the built-in behavior's shell-hook call in `OnImmersiveShellCreated` is needed; exact ApplicationFrame splash dismissal and sihost/foreground-manager wait; whether the candidate graph can start UWP without separate Microsoft UI processes; per-band access checks beyond shell-window and IAM ownership; Windows 10 contracts. The named static paths establish the graph and several concrete failure points, but not which branches a specific app takes at runtime.
