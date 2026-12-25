; Hark per-user Windows installer (Inno Setup 7).
;
; Design (confirmed with the user 2026-07-17):
;   - Per-user install to %LOCALAPPDATA%\Programs\Hark, NO admin / NO UAC.
;     PrivilegesRequired=lowest makes {autopf} resolve there instead of
;     Program Files.
;   - Seed HKCU Run on first install only. Hark reconciles it on startup and
;     Save. An upgrade need not launch Hark, so preserve the user's choice.
;   - User data (%APPDATA%\hark: config.toml + hark.db) is intentionally
;     left in place on uninstall.
;
; CI (release.yml) invokes:
;   iscc /DAppVersion=<x.y.z> /DSourceExe=<path to SIGNED hark-app.exe> \
;        /DSign "/Shark=<signtool command ending in $f>" installer\hark.iss
; producing installer\Output\Hark-<ver>-windows-x64-setup.exe, which CI then
; verifies. The bundled exe is already signed before this runs.
;
; Signing MUST happen inside ISCC (SignTool below), not on the finished
; setup.exe afterwards. Setup.exe is only a loader: at run time it extracts the
; real setup engine to %TEMP%\is-XXXXX.tmp\<name>.tmp and executes that. A
; post-compile signature covers the loader alone, so the extracted .tmp is
; unsigned and Smart App Control blocks it ("Part of this app has been
; blocked ... Hark-<ver>-windows-x64-setup.tmp"), which breaks every install
; and every in-app update. That shipped in 0.60.5 and earlier. With SignTool
; set, ISCC signs the engine before embedding it, plus the uninstaller and the
; final setup.exe.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceExe
  ; Local default so `iscc installer\hark.iss` works after a local
  ; `cargo build --release -p hark-app`, without passing /D.
  #define SourceExe "..\target\release\hark-app.exe"
#endif

#define AppName "Hark"
#define AppPublisher "BoardPandas"
#define AppExeName "Hark.exe"
#define AppUrl "https://github.com/BoardPandas/Hark"
#define RunValueName "Hark"

[Setup]
; AppId keys upgrades and uninstall. NEVER change it.
AppId={{8F2A6C31-7B4E-4E2A-9D1C-3A5B6E8F0A21}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user, no elevation.
PrivilegesRequired=lowest
; The exe is x64; refuse 32-bit Windows where it cannot run.
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=Output
OutputBaseFilename=Hark-{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
; An autostarted Hark is likely running during an upgrade; let the Restart
; Manager close it so its exe can be replaced. It relaunches via the [Run]
; step (interactive) or at next login (autostart).
CloseApplications=yes
RestartApplications=no
SetupMutex=HarkSetupMutex
#ifdef Sign
; "hark" is defined on the ISCC command line (/Shark=...), so the signing
; command and its paths live in release.yml and a local unsigned build needs
; neither. SignedUninstaller is the default once SignTool is set; it is spelled
; out because it is what signs the extracted .tmp and unins000.exe.
SignTool=hark
SignedUninstaller=yes
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExeName}"; Flags: ignoreversion
; LAME (LGPL) is linked into the exe for meeting MP3s; its notice ships beside it.
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
; Seed launch-at-login (default on). Data mirrors hark-autostart's format
; exactly: "<exe>" --hidden, path quoted so a space in the dir cannot split
; the command at login.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: string; ValueName: "{#RunValueName}"; \
    ValueData: """{app}\{#AppExeName}"" --hidden"; \
    Flags: createvalueifdoesntexist; Check: ShouldSeedAutostart
; Register cleanup even when the app creates the value later.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: none; ValueName: "{#RunValueName}"; Flags: uninsdeletevalue

[Run]
; No --hidden here: a fresh install's first launch should show the window
; (onboarding, since no STT key is configured yet). skipifsilent keeps
; unattended installs headless.
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; \
    Flags: nowait postinstall skipifsilent

; The in-app updater's relaunch. It runs this installer with /SILENT, which
; makes the entry above skipifsilent itself out -- so without this one an
; update would end with Hark closed by the Restart Manager and nothing
; starting it again. Gated on our own /relaunch=yes so a genuinely unattended
; install (a scripted rollout) stays headless, which is what skipifsilent is
; there to protect.
;
; --hidden, unlike the interactive entry: an update should put Hark back in
; the tray it was living in, not throw a window in front of whatever the user
; was doing. --relaunched-after-update makes the new process wait out the
; single-instance lock rather than lose the race and exit; Setup has closed the
; old process by now, but the lock can outlive it by a moment.
;
; Both flags are pinned against hark-update by a test there. If you rename one,
; that test fails rather than the update silently ending with no Hark running.
Filename: "{app}\{#AppExeName}"; Parameters: "--hidden --relaunched-after-update"; \
    Flags: nowait; Check: RelaunchRequested

[Code]
var
  FreshInstall: Boolean;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  // By the time [Registry] runs, Setup has already copied Hark.exe.
  if CurStep = ssInstall then
    FreshInstall := not FileExists(ExpandConstant('{app}\{#AppExeName}'));
end;

function ShouldSeedAutostart: Boolean;
begin
  // An uninstall keeps the config. Only Hark should interpret it on reinstall.
  Result := FreshInstall and not FileExists(ExpandConstant('{userappdata}\hark\config.toml'));
end;

// True when Hark's own updater invoked this installer and wants the app
// started again afterwards (see [Run] above).
function RelaunchRequested: Boolean;
begin
  Result := CompareText(ExpandConstant('{param:relaunch|no}'), 'yes') = 0;
end;
