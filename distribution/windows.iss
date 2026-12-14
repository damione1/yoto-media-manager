#ifndef AppVersion
#error AppVersion must be provided from the validated release version
#endif
#ifndef YotoAppId
#error YotoAppId must be provided from distribution/windows-app-id.txt
#endif
; The AppId never changes: it is what makes this an upgrade of an install made under the
; former names "Yoto" and "YotoMediaManager", and the in-app updater writes to the
; uninstall entry it names.
[Setup]
AppId={{{#YotoAppId}}
AppName=Spool
AppVersion={#AppVersion}
DefaultDirName={code:InstallFolder}
UsePreviousAppDir=no
DefaultGroupName=Spool
UsePreviousGroup=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist\x86_64-pc-windows-msvc
OutputBaseFilename=Spool-{#AppVersion}-x64-setup
SetupIconFile=..\assets\branding\app-icon.ico
UninstallDisplayIcon={app}\yoto-desktop.exe
Compression=lzma2
SolidCompression=yes
[InstallDelete]
; The helpers are replaced as a whole, so none left by an earlier version stays unlisted.
Type: filesandordirs; Name: "{app}\tools"
[Files]
Source: "..\target\x86_64-pc-windows-msvc\release\yoto-desktop.exe"; DestDir: "{app}"
Source: "..\target\x86_64-pc-windows-msvc\release\yoto-mcp.exe"; DestDir: "{app}"
Source: "..\tools\x86_64-pc-windows-msvc\*"; DestDir: "{app}\tools"; Flags: recursesubdirs createallsubdirs
[Icons]
Name: "{group}\Spool"; Filename: "{app}\yoto-desktop.exe"
[Run]
Filename: "{app}\yoto-desktop.exe"; Description: "Ouvrir Spool"; Flags: nowait postinstall skipifsilent
[Code]
var
  PreviousGroup: String;

// A setting of the installed version, read from its uninstall entry ('' when absent).
function PreviousSetting(Name: String): String;
begin
  if not RegQueryStringValue(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{' + '{#YotoAppId}' + '}_is1',
    Name, Result) then
    Result := '';
end;

// The default folders and shortcut groups of the former names, newest first.
function LegacyName(Index: Integer): String;
begin
  if Index = 0 then
    Result := 'YotoMediaManager'
  else
    Result := 'Yoto';
end;

function LegacyFolder(Index: Integer): String;
begin
  Result := ExpandConstant('{localappdata}\Programs\') + LegacyName(Index);
end;

// A default "Programs\Yoto" or "Programs\YotoMediaManager" install moves to
// "Programs\Spool"; a folder the person chose themselves is kept, since it may hold more
// than this app.
function InstallFolder(Param: String): String;
var
  Previous: String;
begin
  Previous := RemoveBackslashUnlessRoot(PreviousSetting('Inno Setup: App Path'));
  if (Previous = '') or SameText(Previous, LegacyFolder(0))
    or SameText(Previous, LegacyFolder(1)) then
    Result := ExpandConstant('{localappdata}\Programs\Spool')
  else
    Result := Previous;
end;

function InitializeSetup: Boolean;
begin
  // Read before this install rewrites the uninstall entry.
  PreviousGroup := PreviousSetting('Inno Setup: Icon Group');
  Result := True;
end;

// Once the new copy is in place, remove the former default folders and shortcut. Only those
// exact folders, and only while they still hold the app, are deleted; the library lives in
// {localappdata}\Yoto and is not touched. A folder still in use is retried next install.
procedure CurStepChanged(CurStep: TSetupStep);
var
  Index: Integer;
  Shortcuts: String;
begin
  if CurStep <> ssPostInstall then
    Exit;
  for Index := 0 to 1 do
  begin
    if not SameText(RemoveBackslashUnlessRoot(ExpandConstant('{app}')), LegacyFolder(Index))
      and FileExists(LegacyFolder(Index) + '\yoto-desktop.exe') then
    begin
      if not DelTree(LegacyFolder(Index), True, True, True) then
        Log('Could not fully remove the former install folder ' + LegacyFolder(Index));
    end;
    if SameText(PreviousGroup, LegacyName(Index)) then
    begin
      Shortcuts := ExpandConstant('{userprograms}\') + LegacyName(Index);
      DeleteFile(Shortcuts + '\' + LegacyName(Index) + '.lnk');
      RemoveDir(Shortcuts);
    end;
  end;
end;
