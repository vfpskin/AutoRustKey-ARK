; AutoRustKey.iss - Inno Setup 6
; Genera dist\AutoRustKey-<version>-<arch>-Setup.exe (instalacion por usuario, sin UAC).
;
; El contenido de "staging\<arch>\" lo prepara installer\build_installer.ps1, que
; invoca ISCC con:
;   /DMyArch=x64| x86        arquitectura del payload
;   /DMyArchIs64=1|0         1 = binario de 64 bits
;   /DMyAppVersion=<version> version leida de Cargo.toml
;
; Hay DOS instaladores por version:
;   x64 -> ark.exe de 64 bits, ArchitecturesAllowed=x64compatible
;   x86 -> ark.exe de 32 bits (Win32), ArchitecturesAllowed=x86compatible
; Ambos admiten Windows 7 SP1 o superior y comparten AppId, asi que instalar uno
; sobre el otro actualiza en el sitio en vez de duplicar la entrada.
;
; Compilar a mano: ISCC.exe /DMyArch=x86 /DMyArchIs64=0 installer\AutoRustKey.iss
; (o usar build_installer.ps1, que ademas compila los binarios).

#ifndef MyArch
  #define MyArch "x64"
#endif
#ifndef MyAppVersion
  #define MyAppVersion "0.3.1"
#endif

; La comparacion TIENE que ser de cadenas. Los valores de /D llegan como texto,
; y "#if MyArchIs64" con el valor "0" es CIERTO (una cadena no vacia es verdadera).
; Ese error compilo el setup x86 con ArchitecturesAllowed=x64compatible llevando
; dentro el ark.exe de 32 bits, y Windows 7 x86 lo rechazo con el mensaje
; "Este programa no es compatible con la version de Windows de su equipo"
; (WindowsVersionNotSupported = arquitectura no permitida desde Inno 6.3).
#if MyArch == "x64"
  #define ArchAllowed "x64compatible"
#else
  #define ArchAllowed "x86compatible"
#endif
; En x64 se instala en modo 64 bits. En Win32 la directiva solo actua si el
; sistema es x64 (asi las asociaciones caen en la vista de registro que lee el
; Explorador de 64 bits) y se ignora en un Windows de 32 bits.
#define ArchInstall64 "x64compatible"

; Deja la decision en el log de cada compilacion: si vuelve a salir la
; arquitectura equivocada, se ve aqui antes de publicar el setup.
#pragma message "AutoRustKey " + MyAppVersion + " / " + MyArch + " -> ArchitecturesAllowed=" + ArchAllowed

#define MyAppName "AutoRustKey"
#define MyAppExe "ark.exe"

[Setup]
AppId={{212ACB3A-3821-4E82-94F5-D98117C4A3F6}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion} ({#MyArch})
AppPublisher=AutoRustKey Project
DefaultDirName={localappdata}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
; Windows 7 SP1 o superior, en las dos arquitecturas.
MinVersion=6.1sp1
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchInstall64}
OutputDir=..\dist
OutputBaseFilename=AutoRustKey-{#MyAppVersion}-{#MyArch}-Setup
SetupIconFile=..\imgs\ico\AutoRustKey.ico
UninstallDisplayIcon={app}\{#MyAppExe}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription=AutoRustKey Setup ({#MyArch})

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "asociar"; Description: "Associate .ark files with AutoRustKey"; GroupDescription: "Windows integration:"
Name: "escritorio"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[InstallDelete]
; Ejemplos obsoletos de versiones anteriores: el instalador no borra archivos
; que ya no forman parte del payload, y el control externo detectó que seguían en Ejemplos.
Type: files; Name: "{app}\Ejemplos\18_degradados.ark"
Type: files; Name: "{app}\Ejemplos\19_degradados_pro.ark"
Type: files; Name: "{app}\Ejemplos\19_degradados__pro.ark"
Type: files; Name: "{app}\Ejemplos\20_app_bancaria.ark"
Type: files; Name: "{app}\Ejemplos\30_app_laboratorio.ark"
; El 41 de la 0.2.50 y la 0.2.51 es ahora el 1.
Type: files; Name: "{app}\Ejemplos\41_showcase.*"
; El instalador lleva dos demos: fuera los atajos a los de versiones anteriores.
; Sus archivos quedan en Ejemplos, por si el usuario los modifico.
Type: files; Name: "{group}\Ejemplo *.lnk"
; Nombres en espanol de antes de la 0.3.0. Los demos de la carpeta Ejemplos quedan.
Type: files; Name: "{group}\Inicio (desinstalar).lnk"
Type: files; Name: "{group}\Carpeta de ejemplos.lnk"
Type: files; Name: "{group}\Diseñador visual *.lnk"
Type: files; Name: "{group}\Ark2Exe - compilar .ark.lnk"
Type: files; Name: "{app}\LEEME.md"
Type: files; Name: "{app}\docs\ANCLAJES.md"
Type: files; Name: "{app}\docs\PANELES.md"
Type: files; Name: "{app}\docs\COLORES_LISTVIEW.md"
Type: files; Name: "{app}\docs\COMPATIBILIDAD_*.md"
Type: files; Name: "{app}\docs\IDENTIDAD.md"
Type: files; Name: "{app}\docs\INSTALADOR.md"
Type: files; Name: "{autodesktop}\AutoRustKey - Hola mundo.lnk"

[Files]
Source: "staging\{#MyArch}\{#MyAppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\arkui-designer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\arkskin-designer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\arkmsgbox-designer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\ark2exe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\sqlite3.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "staging\{#MyArch}\Examples\*"; DestDir: "{app}\Examples"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "staging\{#MyArch}\Lib\*"; DestDir: "{app}\Lib"; Flags: ignoreversion
Source: "staging\{#MyArch}\docs\*"; DestDir: "{app}\docs"; Flags: ignoreversion recursesubdirs createallsubdirs
; Fuentes OFL (Inter, Plus Jakarta Sans, JetBrains Mono): ark.exe las
; registra al arrancar desde {app}\fonts.
; AddFontResource deja el .ttf bloqueado hasta cerrar sesion: si ya esta
; en {app}\fonts no se reescribe (evita el dialogo Reintentar/Omitir) y al
; desinstalar se borra en el proximo reinicio si sigue en uso.
; FuenteNoInstalada: si la fuente ya esta instalada en Windows (carpeta de
; fuentes o registro, de la maquina o del usuario) no se copia: GDI+ ya la ve.
Source: "staging\{#MyArch}\fonts\*"; DestDir: "{app}\fonts"; Flags: onlyifdoesntexist uninsrestartdelete; Check: FuenteNoInstalada

[Icons]
Name: "{group}\Uninstall AutoRustKey"; Filename: "{uninstallexe}"
Name: "{group}\Examples folder"; Filename: "{win}\explorer.exe"; Parameters: """{app}\Examples"""; WorkingDir: "{app}"
Name: "{group}\ArkUI Designer"; Filename: "{app}\arkui-designer.exe"; WorkingDir: "{app}"
Name: "{group}\Skin Designer"; Filename: "{app}\arkskin-designer.exe"; WorkingDir: "{app}"
Name: "{group}\MsgBox Designer"; Filename: "{app}\arkmsgbox-designer.exe"; WorkingDir: "{app}"
Name: "{group}\Ark2Exe - compile .ark"; Filename: "{app}\ark2exe.exe"; WorkingDir: "{app}"
Name: "{group}\Showcase"; Filename: "{app}\{#MyAppExe}"; Parameters: """{app}\Examples\1_showcase.ark"""; WorkingDir: "{app}"
Name: "{group}\Desktop"; Filename: "{app}\{#MyAppExe}"; Parameters: """{app}\Examples\2_desktop.ark"""; WorkingDir: "{app}"
Name: "{group}\Manual"; Filename: "{app}\{#MyAppExe}"; Parameters: """{app}\Examples\3_manual.ark"""; WorkingDir: "{app}"
Name: "{group}\Window Spy demo"; Filename: "{app}\{#MyAppExe}"; Parameters: """{app}\Examples\4_windowspy.ark"""; WorkingDir: "{app}"
Name: "{autodesktop}\AutoRustKey Showcase"; Filename: "{app}\{#MyAppExe}"; Parameters: """{app}\Examples\1_showcase.ark"""; WorkingDir: "{app}"; Tasks: escritorio

[Registry]
Root: HKCU; Subkey: "Software\Classes\.ark"; ValueType: string; ValueName: ""; ValueData: "AutoRustKeyScript"; Flags: uninsdeletevalue; Tasks: asociar
Root: HKCU; Subkey: "Software\Classes\AutoRustKeyScript"; ValueType: string; ValueName: ""; ValueData: "AutoRustKey script"; Flags: uninsdeletekey; Tasks: asociar
Root: HKCU; Subkey: "Software\Classes\AutoRustKeyScript\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExe},0"; Flags: uninsdeletekey; Tasks: asociar
Root: HKCU; Subkey: "Software\Classes\AutoRustKeyScript\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExe}"" ""%1"""; Flags: uninsdeletekey; Tasks: asociar

[Run]
Filename: "{win}\explorer.exe"; Parameters: """{app}\Examples"""; Description: "Open the examples folder"; Flags: postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\Examples\utilidades_log.txt"

[Code]
const
  ClaveFuentes = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts';

{ Solo letras y digitos, en minuscula: "Plus Jakarta Sans Bold (TrueType)"
  y "PlusJakartaSans-Bold" quedan iguales. }
function Normalizar(S: String): String;
var
  i: Integer;
  c: Char;
begin
  Result := '';
  S := Lowercase(S);
  for i := 1 to Length(S) do
  begin
    c := S[i];
    if ((c >= 'a') and (c <= 'z')) or ((c >= '0') and (c <= '9')) then
      Result := Result + c;
  end;
end;

function FuenteEnRegistro(Raiz: Integer; Archivo, Clave: String): Boolean;
var
  Nombres: TArrayOfString;
  i: Integer;
  Nombre, Dato: String;
begin
  Result := False;
  if not RegGetValueNames(Raiz, ClaveFuentes, Nombres) then
    exit;
  for i := 0 to GetArrayLength(Nombres) - 1 do
  begin
    Nombre := Nombres[i];
    StringChangeEx(Nombre, '(TrueType)', '', True);
    StringChangeEx(Nombre, '(OpenType)', '', True);
    if Normalizar(Nombre) = Clave then
    begin
      Result := True;
      exit;
    end;
    if RegQueryStringValue(Raiz, ClaveFuentes, Nombres[i], Dato) and
       (CompareText(ExtractFileName(Dato), Archivo) = 0) then
    begin
      Result := True;
      exit;
    end;
  end;
end;

{ Check de [Files]: False si la fuente ya esta instalada en Windows. }
function FuenteNoInstalada: Boolean;
var
  Archivo, Clave: String;
begin
  Result := True;
  Archivo := ExtractFileName(CurrentFileName);
  if (CompareText(ExtractFileExt(Archivo), '.ttf') <> 0) and
     (CompareText(ExtractFileExt(Archivo), '.otf') <> 0) then
    exit;
  Clave := Normalizar(ChangeFileExt(Archivo, ''));
  if FileExists(ExpandConstant('{fonts}\') + Archivo) or
     FileExists(ExpandConstant('{localappdata}\Microsoft\Windows\Fonts\') + Archivo) or
     FuenteEnRegistro(HKLM, Archivo, Clave) or
     FuenteEnRegistro(HKCU, Archivo, Clave) then
  begin
    Log('Fuente ya instalada en Windows, no se copia: ' + Archivo);
    Result := False;
  end;
end;
