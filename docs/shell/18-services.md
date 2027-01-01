# Services at the shell boundary (Windows 11 build 26200)

## Decision

**Partly yes in ordinary user mode.** Our shell owes a Start launcher and desktop-switch answers. Audio does not require our application-array service: sihost's audio component watches the app-window model directly. The remaining array consumers are NFC, retail demo, and Game DVR. The unused, incomplete `apparray.rs` inventory has been removed. [The broker inventory](15-broker.md) lists other requests; [Windows shell notes](../windows-shell.md) describe the current workaround.

**Seen** below means the named function was read in the copied build-26200 machine code. Private tables and GUIDs need checking on a different build number. The Rust broker refuses an unknown build, regardless of UBR.

## Audio

**Seen:** `sihost.exe!CShellCreationBehavior::RuntimeClassInitialize` includes `{8D9945C3-A621-4F52-8641-6D8B755F42E2}` in its fixed service-component list at `0x1c390`, with a null predicate. `CShellCreationBehavior::ShouldCreateServiceComponent` (`0xd740`) accepts null predicates. `AudioSes.dll!__object_CAudioShellStateTracker_COM` (`0x134e78`) maps that CLSID to `CAudioShellStateTracker`; the local registry's `HKLM\SOFTWARE\Classes\CLSID\{8D9945C3-A621-4F52-8641-6D8B755F42E2}\InProcServer32` names AudioSes.dll. The class is not selected by an optional-component registry key. `AudioSes.dll!CAudioShellStateTracker::SubscribeToServices` (`0x45310`) takes the desktop device-family branch without a feature gate; other device families check the MediaInteractivityState extension. AudioSes is an audio client within sihost, not a shell DLL we need to load.

**Seen:** `CAudioShellStateTracker::ConnectToAudioSrv` (`0x68f1c`) creates the app-model `CLSID_ApplicationTracker`. `SubscribeToWindowManagementServices` (`0x69124`) gets window and display-region statics from sihost. `OnWindowAdded` (`0x45640`), `ShouldWindowBeTracked` (`0x45960`), `ReevaluateInteractivity` (`0xcf15c`) and `ReevaluateHostedInteractivity` (`0xcf040`) classify window-model and hosted windows and report state. They do not request Explorer's application array.

**Seen:** `Windows.UI.Immersive.dll!CPlaybackManager::ApplicationChanged` (`0xea210`) is an Explorer immersive-shell component's sink for its own application objects. `ReportAppInteractivityChange` (`0xec0b4`) sends to audiosrv. Without Explorer, that producer disappears. AudioSes uses another data source and can cover the same UWP and hosted apps, so parallel reports from our shell could conflict. `AudioSrvPolicyManager.dll!PbmReportAppInteractivityChange` (`0x18c80`) identifies the RPC client's session and calls `CApplicationManager::ProcessInteractivityNotification` (`0xd230`). No Microsoft-signature check was seen there; no extra RPC client is needed for the ordinary path.

| App kind | With Explorer | Without a shell, sihost present | Our shell sends |
|---|---|---|---|
| UWP view | Playback manager and AudioSes can observe it | AudioSes watches its window | Nothing |
| Hosted app | Playback manager and AudioSes can observe it | AudioSes hosted path remains | Nothing |
| Desktop window | Ordinary audio process policy applies | Same policy remains | Nothing |

**Seen:** `AudioSrvPolicyManager.dll!CApplication::CApplication` (`0x37f4c`) initializes interactivity to zero. `CApplicationManager::GetSoundLevel` (`0x39500`) returns zero for a noninteractive app unless background-audio, recording, unrestricted-capability, or category exceptions apply. An app never reported is therefore not presumed foreground/audible by application policy; it can be muted. `OnApplicationInteractivityChanged` (`0x9cf0`) also updates process sound and PLM-exemption decisions; `GetPLMExemptionStatus` (`0xbe30`) uses stream and capability state, so lack of a report alone is not a direct suspend command. PLM can later suspend an app without an exemption. **Guess:** a window that AudioSes cannot classify can hit that default; the runtime classification and the app's exemptions decide. This does not justify duplicate reports for every app.

## Application array

**Seen:** `ProximityServicePal.dll!Nfp::GetImmersiveAppState` (`0xd018`) and `ProximityUxHost.exe` use the array to classify interactive NFC targets; absent service loses that classification. `RDXTaskFactory.dll!RetailDemoUserAgent::LaunchAppWithoutForeground` (`0x4965c`) returns the service error on its retail-demo path. `bcastdvruserservice.dll!CaptureHelpers::GetStoreAppWindowFromFrameWindow` (`0x8dc14`) returns a failed service query; a later lookup failure can instead return the original frame HWND. Game DVR may miss a Store app's inner capture window. `CPlaybackManager` is internal to Explorer, so it goes away. A partial array based on top-level HWNDs would give the wrong answer; the future source should be sihost's app-window model.

## Launcher and application manager

**Seen:** `twinui.pcshell.dll!XamlLauncher::QueryService` (`0x142ab0`) offers SID `{6F86E01C-C649-4D61-BE23-F1322DDECA9D}` with IID `{D8D60399-A0F1-F987-5551-321FD1B49864}` or `{5EF7890F-319B-4259-8D0F-36E5FF0916CE}`. First vtable `0x77e078`: slots 3 `ShowStartView(method,flags)`, 4 and 5 `Dismiss(method)`, 6 `DismissSynchronouslyWithoutTransition()`, 7 `IsVisible(BOOL*)`, 8 `OnStartButtonPressed(show,dismiss)`, 9 `SetForeground()`, 10 `ConnectToMonitor(IImmersiveMonitor*)`, 11 `GetMonitor(IImmersiveMonitor**)`, 12 `OnFirstSignAnimationFinished()`, 13 `Prelaunch()`. Second vtable `0x77e140`: slots 3 `SetPositioningAnchorRect(RECT,RECT)`, 4 `Show(HSTRING)`, 5 `Hide()`, 6 `Toggle(HSTRING)`, 7 `IsCortanaShowing(BOOL*)`, 8 `GetCortanaVisibleMonitor(HMONITOR*)`, 9 `ResetCortanaRelaunchCount()`. `shell32.dll!COperationStatusService::_IsLauncherHidden` (`0x3bdb0a`) uses slot 7. `AppResolver.dll!sub_542ac` (`0x543df`) reaches slot 9 and logs failure. `Windows.Cortana.Desktop.dll!TaskbarNotificationManagerStatics::ShowNotificationWithAssociatedToast` (`0x198c2`) asks for the second face. The Rust provider routes Start actions through a handler and reports visibility set by the Start UI. Its Cortana face answers safely but does not start Cortana.

**Seen:** `twinui.pcshell.dll!CApplicationManager` table `0x772480` has 18 slots. Slot 12 is `SwitchToDesktop(POINT const*, option)`; slot 13 is `SwitchToDesktopOnMonitor(IImmersiveMonitor*, option)`. The latter (`0x2af310`) checks caller UI context unless bit `0x20` is set, clears bit `0x40`, then queues activation; bit `4` skips IAM-special-window activation. `AppInstallerPrompt.Desktop.dll!SetForegroundRights` calls slot 12 with `0x20` and skips the switch on error. `SndVol.exe!CDlgSimpleVolume::SwitchToDesktopByWindow` uses slot 13 option `1`; `ExplorerFrame.dll!CBandSite::_SwitchToDesktopIfNecessary` uses slot 13 option `5`; both discard the result. Our shell accepts these three observed options and focuses its registered shell HWND. The old immersive desktop transition is absent in our shell. Slot 7 `SetApplicationPos` has an observed retail-demo caller (`RDXTaskFactory.dll`, `0x4965c`); retail demo is outside this module's ordinary-desktop scope.

## Other services and sequence

**Seen:** `{3DA63696-768A-4297-9CA1-BA5EBB8C2651}` is consumed by `twinapi.dll!CoreApplicationBridgeFactoryImpl` (`0x27f50`, `0x280e4`) and its hosted activation/reconnect paths. That specialized hosted-CoreApplication feature fails without this service; ordinary desktop startup does not call it. `{203E0AF6-3E82-4224-9E81-1CD9A6FE638B}` is queried after an app-owned-HWND check by `ActivationManager.dll!CImmersiveWindowFactory::v_OnAfterSetAppWindow` (`0x99500`) and corresponding above-lock, print, lock and search factories. It calls slot 5 if present but discards its result; ordinary activation continues on absence.

**Seen:** `ActivationManager.dll!ViewActivator::RuntimeClassInitialize` gets process-lifetime control from sihost's `CLSID_ShellServiceHost` `{6B3B8D23-FA8D-40B9-8DBD-B950333E2C52}`. `wpncore.dll!IsModernAppRunning` can request another IID on the same SID. `sihost.exe!CShellCreationBehavior::CreateServiceComponent` (`0x23b0`) constructs its own registered components; that local class is distinct from our `CLSID_ImmersiveShell` provider. `services.rs` keeps its provider alive across calls and refreshes it on `RPC_E_DISCONNECTED` or RPC server unavailable. There is no process-wide recursion gate to reject a second thread.

## VM steps and open values

1. On an empty build-26200 VM desktop, serve the broker for a bounded period. Query launcher visibility and open an install prompt over a full-screen app. Inspect foreground HWND. Risk: private COM layout; way back: end broker or restore snapshot.
2. Register the Start handler, show and dismiss Start through the launcher SID, and compare slot-7 visibility to the window. Risk: focus failure; way back: exit and restore snapshot.
3. Open UWP audio and a hosted picker without Explorer. Inspect AudioSes interactivity and sound. Risk: a missed report can mute audio; way back: restore snapshot.
4. Try Game DVR on a Store app. If inner-window capture fails, implement lookup from the app-window model. Risk: failed capture; way back: stop capture and restore snapshot.

Runtime values still to observe: AudioSes window classification and app audio exemptions, callers of the specialized CoreApplication bridge, and focus outcome for the three desktop-switch options. The branches above state each value's consequence. No driver or Microsoft signature was required in the inspected paths.
