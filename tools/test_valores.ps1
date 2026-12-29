# test_valores.ps1 - suite de regresion por VALOR (no por "no dio error").
#
# El arnes de compatibilidad (test_ahkv2_gui_compat.ps1) marca "SI" cuando el
# script no lanza error. Eso deja pasar defectos silenciosos: un `if` de una
# linea que parsea y no ejecuta nada, un built-in que devuelve cadena vacia, un
# radio que no se excluye. Esta suite ejecuta el script, lee lo que escribio y
# compara con el valor esperado; ademas vigila el proceso (watchdog) para
# distinguir "GUI viva" de "parser/proceso colgado".
#
# Uso:
#   powershell -ExecutionPolicy Bypass -File tools\test_valores.ps1
#   powershell ... -File tools\test_valores.ps1 -Exe target\debug\ark.exe
#
# Salida: una linea por caso y un resumen. Exit 1 si algo falla.

param(
    [string]$Exe = "",
    [string]$OutDir = "",
    [int]$TimeoutMs = 8000
)

$ErrorActionPreference = "Stop"

if ($Exe -eq "") {
    $Exe = Join-Path (Split-Path $PSScriptRoot -Parent) "target\release\ark.exe"
}
if ($OutDir -eq "") {
    $OutDir = Join-Path (Split-Path $PSScriptRoot -Parent) "target\valores"
}
if (-not (Test-Path $Exe)) {
    Write-Output "FALTA el binario: $Exe"
    exit 2
}
if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$Exe = (Resolve-Path $Exe).Path
$OutDir = (Resolve-Path $OutDir).Path

# Cada caso: Nombre, Fuente (.ark), Esperado. Modo "valor" (por defecto) compara
# el contenido del .txt que escribe el script; Modo "error" compara el stderr y
# el codigo de salida (comprueba que un error NO se queda colgado).
$casos = @(
    @{ Nombre = "concat_asignacion";          Modo = "valor"; Esperado = "a=Ax1"
       Fuente = "a := `"A`"`na .= `"x`"`na .= 1`nFileWrite(`"a=`" . a, OUT)`n" },
    @{ Nombre = "division_asignacion";        Modo = "valor"; Esperado = "z=2.0"
       Fuente = "z := 10`nz -= 3`nz *= 2`nz /= 7`nFileWrite(`"z=`" . z, OUT)`n" },
    @{ Nombre = "bloque_multilinea_sigue_ok"; Modo = "valor"; Esperado = "x=9"
       Fuente = "x := 0`nif (1 = 1) {`n  x := 9`n}`nFileWrite(`"x=`" . x, OUT)`n" },
    # --- F1 (informe TaskManager) -----------------------------------------
    # P-02/P-03: Map con metodos y con `Count` como propiedad.
    @{ Nombre = "map_api";                    Modo = "valor"
       Esperado = "count=2 a=1 def=dflt has=1 hasz=0 count2=1 hasa=0"
       Fuente = "m := Map()`nm.Set(`"a`", 1)`nm[`"b`"] := 2`nc1 := m.Count`nga := m.Get(`"a`")`ngd := m.Get(`"zz`", `"dflt`")`nhb := m.Has(`"b`")`nhz := m.Has(`"zz`")`nm.Delete(`"a`")`nc2 := m.Count`nha := m.Has(`"a`")`nFileWrite(`"count=`" . c1 . `" a=`" . ga . `" def=`" . gd . `" has=`" . hb . `" hasz=`" . hz . `" count2=`" . c2 . `" hasa=`" . ha, OUT)`n" },
    # P-10: las variables A_Now / A_YYYY / A_WDay / A_YDay / A_YWeek existen
    # y tienen el formato de AHK v2.
    @{ Nombre = "a_now_formato";              Modo = "valor"; Esperado = "ok=1 week=1"
       Fuente = "s := A_Now`nok := (StrLen(s) = 14) and (SubStr(s, 1, 4) = A_YYYY) and (A_WDay >= 1) and (A_WDay <= 7) and (A_YDay >= 1) and (A_YDay <= 366)`nFileWrite(`"ok=`" . ok . `" week=`" . (StrLen(A_YWeek) = 6), OUT)`n" },
    # P-05: `g.Wait(ms)` respeta el presupuesto y devuelve un objeto Event.
    @{ Nombre = "wait_respeta_timeout";       Modo = "valor"; Esperado = "ev=1 rapido=1 corto=1"
       Fuente = "g := Gui(, `"t`")`nt0 := A_TickCount`nev := g.Wait(150)`ndt := A_TickCount - t0`nFileWrite(`"ev=`" . ev.IsTimeout . `" rapido=`" . (dt >= 140) . `" corto=`" . (dt < 1500), OUT)`nExitApp`n" },
    # P-05/P-06: los SetTimer se ejecutan durante la espera de la GUI (antes
    # `tick_timers()` no se llamaba desde ningun sitio) y el Wait despierta por
    # el timer en vez de dormir el presupuesto entero.
    @{ Nombre = "timer_durante_wait";         Modo = "valor"; Esperado = "ev=1 ticks=1"
       Fuente = "if FileExist(`"ticks_timer.txt`")`n    FileDelete(`"ticks_timer.txt`")`ng := Gui(, `"t`")`nSetTimer(Tic, 15)`nev := g.Wait(200)`nSetTimer(Tic, 0)`nn := 0`nif FileExist(`"ticks_timer.txt`")`n    n := StrLen(FileRead(`"ticks_timer.txt`"))`nFileWrite(`"ev=`" . ev.IsTimeout . `" ticks=`" . (n > 0), OUT)`nExitApp`nTic() {`n    FileAppend(`"x`", `"ticks_timer.txt`")`n}`n" },
    # P-11: `#Warn` avisa de una variable leida antes de asignarla, y el script
    # termina con el error de AHK v2.
    @{ Nombre = "warn_variable_sin_definir";  Modo = "error"; Codigo = 1
       Esperado = "has not been assigned a value"
       Fuente = "#Warn`nx := noDefinida`n" },
    # --- F2 (informe TaskManager) -----------------------------------------
    # P-01: DropDownList y ComboBox. La lista compartida (Add/Delete/Choose/
    # GetCount) y el texto funcionan como en un ListBox, pero `Text := "x"`
    # en un DropDownList **selecciona** la opcion, y en un ComboBox es texto
    # libre.
    @{ Nombre = "combo_api";                  Modo = "valor"
       Esperado = "n1=3 v1=2 t1=dos n2=4 v2=1 t2=dos v3=3 t3=azul t4=escrito a mano v4=0 v5=2 t5=tres v6=3"
       Fuente = "g := Gui(, `"t`")`ndd := g.Add(`"DropDownList`", `"x10 y10 w220`", [`"uno`", `"dos`", `"tres`"])`ncb := g.Add(`"ComboBox`", `"x10 y60 w220 r4`", [`"rojo`", `"verde`", `"azul`"])`nn1 := dd.GetCount()`ndd.Choose(2)`nv1 := dd.Value`nt1 := dd.Text`ndd.Add([`"cuatro`"])`nn2 := dd.GetCount()`ndd.Delete(1)`nv2 := dd.Value`nt2 := dd.Text`ncb.Value := 3`nv3 := cb.Value`nt3 := cb.Text`ncb.Text := `"escrito a mano`"`nt4 := cb.Text`nv4 := cb.Value`ndd.Text := `"tres`"`nv5 := dd.Value`nt5 := dd.Text`ndd.Choose(`"cua`")`nv6 := dd.Value`nres := `"n1=`" . n1 . `" v1=`" . v1 . `" t1=`" . t1 . `" n2=`" . n2`nres := res . `" v2=`" . v2 . `" t2=`" . t2`nres := res . `" v3=`" . v3 . `" t3=`" . t3 . `" t4=`" . t4 . `" v4=`" . v4`nres := res . `" v5=`" . v5 . `" t5=`" . t5 . `" v6=`" . v6`nFileWrite(res, OUT)`nExitApp`n" },
    # P-01: el valor de un DropDownList/ComboBox llega a g.Submit() por vNombre.
    @{ Nombre = "combo_submit";               Modo = "valor"; Esperado = "pais=Peru ciudad=libre"
       Fuente = "g := Gui(, `"t`")`np := g.Add(`"DropDownList`", `"xm w200 vPais`", [`"Chile`", `"Peru`"])`nc := g.Add(`"ComboBox`", `"xm w200 vCiudad`", [`"Lima`", `"Cusco`"])`np.Value := 2`nc.Text := `"libre`"`nd := g.Submit()`nFileWrite(`"pais=`" . d.Pais . `" ciudad=`" . d.Ciudad, OUT)`nExitApp`n" },
    # P-04: con `--no-dialog` (lo pasa siempre este arnes) los dialogos
    # devuelven vacio al instante en vez de colgarse esperando a un humano.
    @{ Nombre = "dialogos_suprimidos";        Modo = "valor"; Esperado = "f=[] d=[] m=0"
       Fuente = "f := FileSelect(`"`", A_ScriptDir, `"t`")`nd := DirSelect(`"*`" . A_ScriptDir, 0, `"t`")`nm := FileSelect(`"M`", A_ScriptDir, `"t`")`nFileWrite(`"f=[`" . f . `"] d=[`" . d . `"] m=`" . m.Length, OUT)`n" },
    # P-04: DirList enumera ficheros de verdad (no carpetas) y ordenados. Se usan
    # nombres `zz_probe_*` para no chocar con los .ark de los demas casos, que
    # viven en el mismo directorio.
    @{ Nombre = "dirlist_enumera";            Modo = "valor"; Esperado = "n=2 a=1 b=1"
       Fuente = "FileWrite(`"x`", `"zz_probe_b.ark`")`nFileWrite(`"x`", `"zz_probe_a.ark`")`nFileWrite(`"x`", `"zz_probe_c.txt`")`nl := DirList(`".`", `"zz_probe_*.ark`")`nn := l.Length`nok1 := 0`nok2 := 0`nif (n = 2) {`n    ok1 := InStr(l[1], `"zz_probe_a.ark`") > 0`n    ok2 := InStr(l[2], `"zz_probe_b.ark`") > 0`n}`nFileWrite(`"n=`" . n . `" a=`" . ok1 . `" b=`" . ok2, OUT)`n" },
    # P-08: FormatTime / DateAdd / DateDiff. Se comprueban valores exactos, no
    # solo que no revienten: un mes de mas o un dia corrido se ve aqui.
    @{ Nombre = "fechas_aritmetica";          Modo = "valor"
       Esperado = "fmt=2026-11-10 18:30 add1=20260201000000 add2=20261108183045 diff=365 h=24"
       Fuente = "fmt := FormatTime(`"20261110183045`", `"yyyy-MM-dd HH:mm`")`nadd1 := DateAdd(`"20260131`", 1, `"Days`")`nadd2 := DateAdd(`"20261110183045`", -2, `"Days`")`ndiff := DateDiff(`"20261110183045`", `"20251110183045`", `"Days`")`nh := DateDiff(`"20261110183045`", `"20261109183045`", `"Hours`")`nFileWrite(`"fmt=`" . fmt . `" add1=`" . add1 . `" add2=`" . add2 . `" diff=`" . diff . `" h=`" . h, OUT)`n" },
    # P-08: el nombre del dia sale del calendario y cambia con la fecha (el bug
    # real era un dia corrido por el indice de la tabla del sistema). No se
    # compara con "martes" para que el caso valga en cualquier idioma.
    @{ Nombre = "formattime_dia_correcto";    Modo = "valor"; Esperado = "ok=1 largo=1"
       Fuente = "uno := FormatTime(`"20261110`", `"dddd`")`ndos := FormatTime(`"20261111`", `"dddd`")`nok := (uno != `"dddd`") and (uno != dos) and (StrLen(uno) > 2)`nFileWrite(`"ok=`" . ok . `" largo=`" . (StrLen(uno) > 2), OUT)`n" },
    # P-13: Run devuelve un PID real (no el de un cmd intermedio), ProcessExist
    # lo ve, ProcessWaitClose espera y RunWait devuelve el codigo de salida.
    @{ Nombre = "run_y_process";              Modo = "valor"
       Esperado = "vivo=1 nom=PING.EXE fin=1 muerto=0 cod=3"
       Fuente = "Run(`"ping -n 2 127.0.0.1`", , , &p)`nvivo := ProcessExist(p)`nnombre := ProcessGetName(p)`nfin := ProcessWaitClose(p, 20)`nmuerto := ProcessExist(p)`ncod := RunWait(A_ComSpec . `" /c exit 3`")`nFileWrite(`"vivo=`" . (vivo = p) . `" nom=`" . nombre . `" fin=`" . (fin = 0) . `" muerto=`" . muerto . `" cod=`" . cod, OUT)`n" },
    # P-19: el evento Size se despacha con (MinMax, ancho, alto) y trae el area
    # cliente de verdad: primero la de Show("w320 h220"); el Move da un segundo.
    @{ Nombre = "size_evento_y_show";         Modo = "valor"; Esperado = "ok=1 resize=1"
       Fuente = "g := Gui(, `"t`")`nmarca := g.Add(`"Text`", `"Hidden`", `"`")`ng.OnEvent(`"Size`", Cambio)`ng.Show(`"w320 h220`")`ng.Wait(600)`ng.Wait(600)`ng.Move(50, 50, 500, 400)`ng.Wait(600)`ng.Wait(600)`ng.Wait(600)`ntexto := marca.Text`ng.Destroy()`nFileWrite(`"ok=`" . (InStr(texto, `"0:320x220`") > 0) . `" resize=`" . (InStr(texto, `"0:320x220;0:`") > 0), OUT)`n`nCambio(gui, minmax, ancho, alto) {`n    marca.Text := marca.Text . minmax . `":`" . ancho . `"x`" . alto . `";`"`n}`n" },
    # P-12: FileOpen escribe, lee por lineas, informa de AtEOF/Length y cierra.
    @{ Nombre = "fileopen_lineas";            Modo = "valor"; Esperado = "a=uno b=dos eof=1 largo=8"
       Fuente = "FileWrite(`"`", `"zz_fileopen.txt`")`nf := FileOpen(`"zz_fileopen.txt`", `"w`")`nf.WriteLine(`"uno`")`nf.WriteLine(`"dos`")`nf.Close()`ng := FileOpen(`"zz_fileopen.txt`", `"r`")`na := g.ReadLine()`nb := g.ReadLine()`neof := g.AtEOF`nlargo := g.Length`ng.Close()`nFileWrite(`"a=`" . a . `" b=`" . b . `" eof=`" . eof . `" largo=`" . largo, OUT)`n" },
    # --- F3 (informe TaskManager) -----------------------------------------
    # P-10: SplitPath escribe sus cinco parametros de salida por ByRef real
    # (`&var`), no por valor: antes `&x` se parseaba y se descartaba.
    @{ Nombre = "splitpath_byref";            Modo = "valor"
       Esperado = "n=documento final.txt|d=C:\Users\Ana|e=txt|nn=documento final|dr=C:"
       Fuente = "SplitPath(`"C:\Users\Ana\documento final.txt`", &n, &d, &e, &nn, &dr)`nFileWrite(`"n=`" . n . `"|d=`" . d . `"|e=`" . e . `"|nn=`" . nn . `"|dr=`" . dr, OUT)`n" },
    # P-10: con un parametro intermedio omitido el reparto sigue alineado, y una
    # carpeta con barra final no tiene nombre.
    @{ Nombre = "splitpath_omitidos";         Modo = "valor"; Esperado = "d=C:\datos n=[] dir2=C:\Users\Ana"
       Fuente = "SplitPath(`"C:\datos\b.txt`",, &d)`nSplitPath(`"C:\Users\Ana\`", &n)`nSplitPath(`"C:\Users\Ana\`",, &dir2)`nFileWrite(`"d=`" . d . `" n=[`" . n . `"] dir2=`" . dir2, OUT)`n" },
    # P-10: Chr/Ord y Sort con las opciones de AHK (N numerico, C sensible a
    # mayusculas, U unicos, D delimitador).
    @{ Nombre = "cadenas_chr_ord_sort";       Modo = "valor"
       Esperado = "a=Añ b=65 c=A,b,c d=-4,3,5,13 e=A,B,a,b f=a,b"
       Fuente = "a := Chr(65) . Chr(241)`nb := Ord(`"A`")`nc := Sort(`"b,A,c`", `"D,`")`nd := Sort(`"5,3,13,-4`", `"N D,`")`ne := Sort(`"b,A,a,B`", `"C D,`")`nf := Sort(`"b,a,b`", `"U D,`")`nFileWrite(`"a=`" . a . `" b=`" . b . `" c=`" . c . `" d=`" . d . `" e=`" . e . `" f=`" . f, OUT, `"UTF-8`")`n" },
    # P-11: FileCopy/FileMove/FileGetSize/FileGetTime. Se limpia primero para que
    # el caso sea idempotente (copiar sin sobrescribir falla y hace bien).
    @{ Nombre = "ficheros_copia_mueve";       Modo = "valor"
       Esperado = "tam=10 sello=14 movido=1 sin_copia=1 origen=1"
       Fuente = "if FileExist(`"zz_f3_uno.txt`")`n    FileDelete(`"zz_f3_uno.txt`")`nif FileExist(`"zz_f3_copia.txt`")`n    FileDelete(`"zz_f3_copia.txt`")`nif FileExist(`"zz_f3_movido.txt`")`n    FileDelete(`"zz_f3_movido.txt`")`nFileWrite(`"hola mundo`", `"zz_f3_uno.txt`")`ntam := FileGetSize(`"zz_f3_uno.txt`")`nFileCopy(`"zz_f3_uno.txt`", `"zz_f3_copia.txt`")`nFileMove(`"zz_f3_copia.txt`", `"zz_f3_movido.txt`")`nsello := StrLen(FileGetTime(`"zz_f3_movido.txt`"))`nmovido := FileExist(`"zz_f3_movido.txt`") != `"`"`nsin_copia := FileExist(`"zz_f3_copia.txt`") = `"`"`norigen := FileExist(`"zz_f3_uno.txt`") != `"`"`nFileWrite(`"tam=`" . tam . `" sello=`" . sello . `" movido=`" . movido . `" sin_copia=`" . sin_copia . `" origen=`" . origen, OUT)`n" },
    # P-11: SetWorkingDir cambia de verdad el directorio del proceso (A_WorkingDir
    # y las rutas relativas), y se puede volver. Se restaura antes de escribir la
    # salida, que es relativa al directorio del arnes.
    @{ Nombre = "setworkingdir";              Modo = "valor"; Esperado = "ok=1 rel=1 vuelta=1"
       Fuente = "inicio := A_WorkingDir`nif !DirExist(`"zz_f3_dir`") {`n    DirCreate(`"zz_f3_dir`")`n}`nFileWrite(`"x`", `"zz_f3_dir\dentro.txt`")`nSetWorkingDir(`"zz_f3_dir`")`nok := InStr(A_WorkingDir, `"zz_f3_dir`") > 0`nrel := FileExist(`"dentro.txt`") != `"`"`nSetWorkingDir(inicio)`nvuelta := InStr(A_WorkingDir, `"zz_f3_dir`") = 0`nFileWrite(`"ok=`" . ok . `" rel=`" . rel . `" vuelta=`" . vuelta, OUT)`n" },
    # P-09: RegExMatch devuelve la posicion (1-based) y deja el objeto en &out:
    # m[n], m.Count, m.Pos/m.Len (propiedades) y m.Pos(n)/m.Len(n) (metodos).
    @{ Nombre = "regex_match_objeto";         Modo = "valor"
       Esperado = "pos=1 a=2026 b=11 resto=informe final.txt count=4 pos2=6 len3=2"
       Fuente = "p := RegExMatch(`"2026-11-10 informe final.txt`", `"(\d{4})-(\d{2})-(\d{2})\s+(.+)`", &m)`nFileWrite(`"pos=`" . p . `" a=`" . m[1] . `" b=`" . m[2] . `" resto=`" . m[4] . `" count=`" . m.Count . `" pos2=`" . m.Pos(2) . `" len3=`" . m.Len(3), OUT)`n" },
    # P-09: grupos con nombre, opciones en linea y el caso sin coincidencia.
    @{ Nombre = "regex_nombres_y_vacio";      Modo = "valor"
       Esperado = "q=ANA n=quien p3=0 m3=[] i=3"
       Fuente = "p := RegExMatch(`"Usuario: ANA`", `"(?i)^usuario:\s+(?<quien>\w+)$`", &m)`nq := m[`"quien`"]`nnm := m.Name(1)`np3 := RegExMatch(`"sin numeros`", `"\d+`", &m3)`ni := RegExMatch(`"x Hola y`", `"(?i)hola`")`nFileWrite(`"q=`" . q . `" n=`" . nm . `" p3=`" . p3 . `" m3=[`" . m3 . `"] i=`" . i, OUT)`n" },
    # P-09: RegExReplace con $1, ${nombre}, $$ literal, contador y limite.
    @{ Nombre = "regex_replace";              Modo = "valor"
       Esperado = "r=10/11/2026 t=<Ana> y <Luis> u=precio `$5 euros v=bbaa n=2"
       Fuente = "r := RegExReplace(`"2026-11-10`", `"(\d+)-(\d+)-(\d+)`", `"`$3/`$2/`$1`")`nt := RegExReplace(`"Ana y Luis`", `"(?<q>[A-Z]\w+)`", `"<`${q}>`")`nu := RegExReplace(`"precio 5 euros`", `"(\d+)`", `"`$`$`$1`")`nv := RegExReplace(`"aaaa`", `"a`", `"b`", &n, 2)`nFileWrite(`"r=`" . r . `" t=`" . t . `" u=`" . u . `" v=`" . v . `" n=`" . n, OUT)`n" },
    # P-05: InputBox ya no puede colgarse. Con `--no-dialog` (lo pasa siempre
    # este arnes) devuelve vacio al instante y lo dice por el parametro de
    # estado, en vez de esperar a un humano que no va a venir.
    @{ Nombre = "inputbox_sin_dialogos";      Modo = "valor"; Esperado = "t=[] estado=Cancel"
       Fuente = "t := InputBox(`"pregunta`", `"titulo`", `"T5`", `"defecto`")`nFileWrite(`"t=[`" . t.Value . `"] estado=`" . t.Result, OUT)`n" },
    # P-29/P-30/P-31/P-32/P-34: ExecScript ejecuta varias sentencias, QueryMap da
    # nombres de columna, QueryRow sin filas es un Array vacio, DbNull() es NULL
    # de verdad, Rollback deshace y Prepare/Step reutiliza la sentencia.
    @{ Nombre = "sqlite_saneamiento";         Modo = "valor"
       Esperado = "n=3 x=x null=1 vacia=0 tras=3 total=6 bt=2000"
       Fuente = "if FileExist(`"zz_f3_val.db`")`n    FileDelete(`"zz_f3_val.db`")`ndb := SqliteDB(`"zz_f3_val.db`")`ndb.ExecScript(`"CREATE TABLE t(a TEXT, b INTEGER); INSERT INTO t VALUES('x', 1); INSERT INTO t VALUES('y', 2);`")`ndb.Exec(`"INSERT INTO t(a, b) VALUES(?1, ?2)`", [`"z`", DbNull()])`nm := db.QueryMap(`"SELECT a, b FROM t ORDER BY a`")`nvacia := db.QueryRow(`"SELECT a FROM t WHERE 1=0`")`nnula := db.QueryRow(`"SELECT b IS NULL FROM t WHERE a='z'`")[1]`ndb.Begin()`ndb.Exec(`"INSERT INTO t(a, b) VALUES(?1, ?2)`", [`"tmp`", 9])`ndb.Rollback()`ntras := db.QueryRow(`"SELECT COUNT(*) FROM t`")[1]`nst := db.Prepare(`"INSERT INTO t(a, b) VALUES(?1, ?2)`")`nLoop 3 {`n    st.Bind(1, `"p`" . A_Index)`n    st.Bind(2, A_Index)`n    st.Step()`n    st.Reset()`n}`nst.Finalize()`ntotal := db.QueryRow(`"SELECT COUNT(*) FROM t`")[1]`nbt := db.BusyTimeout(2000)`ndb.Close()`nFileWrite(`"n=`" . m.Length . `" x=`" . m[1][`"a`"] . `" null=`" . nula . `" vacia=`" . vacia.Length . `" tras=`" . tras . `" total=`" . total . `" bt=`" . bt, OUT)`n" },
    # P-35/P-36/P-37: SetHeaders/SetRows dicen lo que hacen, LV_SetTarget fija
    # el ListView de los alias clasicos. Los colores por fila son de .arkui: en un
    # Gui() nativo `col` queda vacio.
    @{ Nombre = "listview_cabeceras_target";  Modo = "valor"
       Esperado = "n=2 c1=2 c2=1 col="
       Fuente = "g := Gui(, `"t`")`nlv := g.Add(`"ListView`", `"xm w320 h120`", [`"A`", `"B`"])`nlv.SetHeaders([`"Nom`", `"Edad`"])`nn := lv.SetRows([[`"Ana`", 28], [`"Luis`", 31]])`nlv2 := g.Add(`"ListView`", `"xm w320 h60`", [`"C`", `"D`"])`nLV_SetTarget(lv2)`nLV_Add(`"`", `"x`", `"y`")`nc2 := LV_GetCount()`nLV_SetTarget(lv)`nc1 := LV_GetCount()`nlv.SetRowColor(1, `"okbg`")`ncol := lv.GetCellColor(1, 1)`ng.Destroy()`nFileWrite(`"n=`" . n . `" c1=`" . c1 . `" c2=`" . c2 . `" col=`" . col, OUT)`n" },
    # Un error de parseo debe salir con codigo 1 y la linea, sin colgarse.
    @{ Nombre = "error_parseo_linea";         Modo = "error"; Esperado = "(2) : ==>"; Codigo = 2
       Fuente = "x := 1`nz := )`n" },
    @{ Nombre = "error_fichero_inexistente";  Modo = "error"; Esperado = "script not found"; Codigo = 2
       Fuente = "" },
    # --- Control 0.1.2 (E-01..E-13): aserciones de VALOR -------------------
    # N-26 de la auditoria independiente: los arneses de "sin excepcion"
    # aprobaban APIs que devolvian datos de otra ventana. Estos casos comparan
    # el VALOR devuelto, no el codigo de salida.
    #
    # E-02: la forma Array de WinGetPos(t) debe respetar el target igual que
    # la forma ByRef. En 0.1.2 devolvia la ventana en primer plano.
    @{ Nombre = "E02_wingetpos_array_target"; Modo = "valor"; Esperado = "ok=1"
       Fuente = "g2 := Gui(, `"ArkPeq`")`ng2.Show(`"w316 h239`")`ng2.Move(100, 100, 316, 239)`ng1 := Gui(, `"ArkGran`")`ng1.Show(`"w800 h600`")`ng1.Move(0, 0, 800, 600)`nt := `"ahk_id `" . g2.Hwnd`nWinGetPos(&bx, &by, &bw, &bh, t)`nok := (bw < 800) and (bh < 600)`nFileWrite(`"ok=`" . ok, OUT)`nExitApp`n" },
    # E-01: CoordMode Window/Client restan el origen de la ventana ACTIVA,
    # como AHK v2 (no devolver siempre las coords de pantalla).
    @{ Nombre = "E01_coordmode_origen";       Modo = "valor"; Esperado = "ok=1"
       Fuente = "CoordMode(`"Mouse`", `"Screen`")`nMouseGetPos(&sx, &sy, &win, &ctl)`nWinGetPos(&wx, &wy, &ww, &wh, `"A`")`nWinGetClientPos(&cx, &cy, &cw, &ch, `"A`")`nCoordMode(`"Mouse`", `"Window`")`nMouseGetPos(&mx, &my)`nCoordMode(`"Mouse`", `"Client`")`nMouseGetPos(&kx, &ky)`nok := ((sx - mx) = wx) and ((sy - my) = wy) and ((sx - kx) = cx) and ((sy - ky) = cy)`nFileWrite(`"ok=`" . ok, OUT)`nExitApp`n" },
    # E-08: `{}` admite indice por clave y Map admite propiedad dinamica.
    @{ Nombre = "E08_objeto_y_map";           Modo = "valor"; Esperado = "o=1 m=7"
       Fuente = "o := Map(`"a`", 1)`nm := Map()`np := `"a`"`nm[p] := 7`nFileWrite(`"o=`" . o[`"a`"] . `" m=`" . m[p], OUT)`nExitApp`n" },
    # E-10: Sort(Array) debe fallar con error de tipo, no devolver "" en silencio.
    @{ Nombre = "E10_sort_array_error";       Modo = "valor"; Esperado = "r=ERR"
       Fuente = "r := `"`"`ntry`n    r := Sort([`"b`", `"a`", `"c`"])`ncatch`n    r := `"ERR`"`nFileWrite(`"r=`" . r, OUT)`nExitApp`n" },
    # E-07: la whitelist FFI incluye GetTickCount (antes daba "not in whitelist").
    @{ Nombre = "E07_dllcall_gettickcount";   Modo = "valor"; Esperado = "ok=1"
       Fuente = "t := DllCall(`"kernel32.dll\GetTickCount`", `"UInt`")`nFileWrite(`"ok=`" . (t > 0), OUT)`nExitApp`n" },
    # E-07 (general FFI): una funcion NO incluida en la whitelist debe resolverse
    # por nombre via LoadLibraryA/GetProcAddress y ejecutarse con los trampolines.
    # lstrlenW no esta en la whitelist: aqui se ejercita el camino general.
    @{ Nombre = "E07_ffi_lstrlenw";           Modo = "valor"; Esperado = "n=4 ok=1"
       Fuente = "n := DllCall(`"kernel32\lstrlenW`", `"WStr`", `"hola`")`nFileWrite(`"n=`" . n . `" ok=`" . (n = 4), OUT)`nExitApp`n" },
    # El mismo caso sin indicar la DLL: se prueba la lista corta de DLL del sistema.
    @{ Nombre = "E07_ffi_sin_dll";            Modo = "valor"; Esperado = "n=2 ok=1"
       Fuente = "n := DllCall(`"lstrlenW`", `"WStr`", `"hi`")`nFileWrite(`"n=`" . n . `" ok=`" . (n = 2), OUT)`nExitApp`n" },
    # Retorno de handles (tipo Ptr) y argumento Ptr nulo: GetModuleHandleW(NULL)
    # devuelve el modulo del ejecutable del proceso actual (no nulo).
    @{ Nombre = "E07_ffi_ptr_retorno";        Modo = "valor"; Esperado = "ok=1"
       Fuente = "h := DllCall(`"kernel32\GetModuleHandleW`", `"Ptr`", 0, `"Ptr`")`nFileWrite(`"ok=`" . (h != 0), OUT)`nExitApp`n" },
    # E-13: WinGetExStyle existe y devuelve los estilos extendidos.
    @{ Nombre = "E13_wingetexstyle";          Modo = "valor"; Esperado = "ok=1"
       Fuente = "g := Gui(`"+AlwaysOnTop`", `"ArkEx`")`ng.Show(`"w200 h100`")`ne := WinGetExStyle(`"ahk_id `" . g.Hwnd)`nFileWrite(`"ok=`" . (e > 0), OUT)`nExitApp`n" },
    # E-11: los timers se bombean tambien con Sleep(), sin bucle de GUI.
    @{ Nombre = "E11_settimer_sin_gui";       Modo = "valor"; Esperado = "ticks=1"
       Fuente = "if FileExist(`"latidos.txt`")`n    FileDelete(`"latidos.txt`")`nSetTimer(Latido, 50)`nSleep(400)`nn := 0`nif FileExist(`"latidos.txt`")`n    n := StrLen(FileRead(`"latidos.txt`"))`nSetTimer(Latido, 0)`nFileWrite(`"ticks=`" . (n > 0), OUT)`nExitApp`nLatido() {`n    FileAppend(`"x`", `"latidos.txt`")`n}`n" },
    # E-09: `--check --strict` diagnostica A_* desconocidas (antes: parsed OK).
    @{ Nombre = "E09_check_avar_desconocida"; Modo = "check"; Codigo = 0; Esperado = "unknown built-in variable"; Fuente = "x := A_EstaNoExiste`n" },
    # ... pero no produce falsos positivos con las A_* implementadas.
    @{ Nombre = "E09_check_avar_conocida";    Modo = "check"; Codigo = 0; Esperado = "0 strict warning(s)"; Fuente = "x := A_Now`n" },
    # E-09: una variable normal leida pero nunca asignada se diagnostica en
    # estatico (antes: silencioso hasta el runtime, o nada).
    @{ Nombre = "E09_check_var_sin_definir";  Modo = "check"; Codigo = 0; Esperado = "read but never assigned"; Fuente = "y := varNuncaDefinida`n" },
    # ... y no da falso positivo cuando la variable SI se asigna (aunque la
    # lectura ocurra en otra linea).
    @{ Nombre = "E09_check_var_definida";     Modo = "check"; Codigo = 0; Esperado = "0 strict warning(s)"; Fuente = "miVar := 5`nz := miVar`n" },
    # E-14 (actualizado con Gui() nativo, como AHK v2): cada control es un HWND
    # hijo propio (c.Hwnd != g.Hwnd) y la ventana oculta necesita
    # DetectHiddenWindows(true). Historia: antes los controles eran VIRTUALES
    # (GDI+ pintado sobre la ventana, sin HWND hijo). ControlGetPos/Text/ClassNN deben
    # resolverse contra `gui_objects`, no contra ventanas reales. Antes (0.1.2/3)
    # devolvian ceros y texto vacio. El script NO llama a g.Show(): la geometria
    # virtual se calcula en g.Add, asi el arnes no abre ventana visible.
    @{ Nombre = "E14_controlgetpos_virtual"; Modo = "valor"; Esperado = "x=10 y=20 w=100 h=30 t=OK nn=Button1 hwok=0";
       Fuente = "DetectHiddenWindows(true)`ng := Gui()`nc := g.Add(`"Button`", `"x10 y20 w100 h30`", `"OK`")`nhwnd := g.Hwnd`nControlGetPos(&x, &y, &w, &h, `"Button1`", `"ahk_id `" . hwnd)`nt := ControlGetText(`"Button1`", `"ahk_id `" . hwnd)`nnn := ControlGetClassNN(`"Button1`", `"ahk_id `" . hwnd)`nch := c.Hwnd`nFileWrite(`"x=`" . x . `" y=`" . y . `" w=`" . w . `" h=`" . h . `" t=`" . t . `" nn=`" . nn . `" hwok=`" . (ch = hwnd), OUT)`nExitApp`n" },
    # E-16: ARK no crea status bars nativos (msctls_statusbar32); los suyos son
    # virtuales, asi que StatusBarGetText sobre la propia ventana devuelve "" de
    # forma segura (sin colgar ni crashear). El arreglo real de E-16 es la
    # lectura CROSS-PROCESO (status_bar_text_remote: VirtualAllocEx +
    # ReadProcessMemory + SendMessageTimeoutW) sobre status bars REALES de OTRO
    # proceso, validada por revision de codigo. Este caso cubre el builtin propio.
    @{ Nombre = "E16_statusbargettext_virtual"; Modo = "valor"; Esperado = "t=Uno|Dos|Tres";
       Fuente = "g := Gui()`nsb := g.Add(`"StatusBar`", `"`", `"Uno|Dos|Tres`")`nhwnd := g.Hwnd`nDetectHiddenWindows(true)`nt := StatusBarGetText(1, `"ahk_id `" . hwnd)`nFileWrite(`"t=`" . t, OUT)`nExitApp`n" },
    # N-26: PixelGetColor lee un pixel real de pantalla y devuelve "0xRRGGBB".
    # El VALOR es no determinista (depende de lo que haya en pantalla), pero el
    # FORMATO si lo es; aqui se valida que sea "0x" + 6 hex. Antes no existia el
    # builtin. (Coord (10,10): esquina superior del monitor primario, siempre
    # legible en entorno con display, incluido el CI windows-latest.)
    @{ Nombre = "N26_pixelgetcolor_formato"; Modo = "valor"; Esperado = "ok=1";
       Fuente = "c := PixelGetColor(10, 10, `"RGB`")`nok := (SubStr(c, 1, 2) = `"0x`") and (StrLen(c) = 8)`nFileWrite(`"ok=`" . ok, OUT)`nExitApp`n" },
    # Gui.MenuBar: MenuBar() es un Menu (Type = "MenuBar") con Show() prohibido,
    # se asigna a una GUI ya creada (antes de Show, como en AHK v2) y `""` la
    # quita. No se abre ventana visible: el HWND existe desde Gui(), asi que el
    # comando SetMenuBar llega al hilo de la GUI igualmente.
    @{ Nombre = "menubar_asigna_y_quita"; Modo = "valor"
       Esperado = "tipo=MenuBar antes=[] asignado=MenuBar despues=[]";
       Fuente = "mb := MenuBar()`nsub := Menu()`nsub.Add(`"Abrir`", (*) => 0)`nmb.Add(`"&Archivo`", sub)`ng := Gui(, `"t`")`ntipo := Type(mb)`nantes := g.MenuBar`ng.MenuBar := mb`nasignado := Type(g.MenuBar)`ng.MenuBar := `"`"`ndespues := g.MenuBar`nFileWrite(`"tipo=`" . tipo . `" antes=[`" . antes . `"] asignado=`" . asignado . `" despues=[`" . despues . `"]`", OUT)`nExitApp`n" },
    # AHK v2: "an exception is thrown if MyMenu is a MenuBar object" (Show).
    @{ Nombre = "menubar_show_prohibido"; Modo = "error"; Codigo = 1
       Esperado = "Invalid menu type."
       Fuente = "mb := MenuBar()`nmb.Show()`n" },
    # control externo 0.1.5 §5: IniWrite era inalcanzable (`inibwrite`) e
    # ignoraba la seccion. Firma AHK v2: Value, Filename, Section, Key.
    @{ Nombre = "iniwrite_secciones"; Modo = "valor"
       Esperado = "a=v1 b=v2 c=v3 d=v2"
       Fuente = "FileWrite(`"`", `"iniwrite_secciones.ini`")`nIniWrite(`"v1`", `"iniwrite_secciones.ini`", `"primera`", `"clave`")`nIniWrite(`"v2`", `"iniwrite_secciones.ini`", `"segunda`", `"clave`")`na := IniRead(`"iniwrite_secciones.ini`", `"primera`", `"clave`", `"NA`")`nb := IniRead(`"iniwrite_secciones.ini`", `"segunda`", `"clave`", `"NA`")`nIniWrite(`"v3`", `"iniwrite_secciones.ini`", `"primera`", `"clave`")`nc := IniRead(`"iniwrite_secciones.ini`", `"primera`", `"clave`", `"NA`")`nd := IniRead(`"iniwrite_secciones.ini`", `"segunda`", `"clave`", `"NA`")`nFileWrite(`"a=`" . a . `" b=`" . b . `" c=`" . c . `" d=`" . d, OUT)`n" },
    # ---- Lote C del control externo 0.1.5 (P1): directivas de carga y A_Args.
    # Se verifica por VALOR, no por "no dio error" (critica §4.7 del informe).
    @{ Nombre = "loteC_a_args_valor"; Modo = "valor"; ArgsExtra = "uno dos"
       Esperado = "n=2 a=uno b=dos"
       Fuente = "n := A_Args.Length`na := A_Args[1]`nb := A_Args[2]`nFileWrite(`"n=`" . n . `" a=`" . a . `" b=`" . b, OUT)`n" },
    # Dos #Include del mismo fichero deben expandirlo UNA sola vez: la lib
    # anade una "x" por expansion, asi que el valor esperado es 1, no 2.
    @{ Nombre = "loteC_include_dedupe"; Modo = "valor"; Esperado = "n=1"
       Setup = @{ "loteC_lib.ark" = "FileAppend(`"x`", `"loteC_marca.txt`")`n"; "loteC_marca.txt" = "" }
       Fuente = "#Include loteC_lib.ark`n#Include loteC_lib.ark`nn := StrLen(FileRead(`"loteC_marca.txt`"))`nFileWrite(`"n=`" . n, OUT)`n" },
    @{ Nombre = "loteC_requires_v1"; Modo = "error"; Codigo = 2
       Esperado = "requires AutoHotkey v1.1"
       Fuente = "#Requires AutoHotkey v1.1`nx := 1`n" },
    @{ Nombre = "loteC_include_faltante"; Modo = "error"; Codigo = 2
       Esperado = "cannot be opened"
       Fuente = "#Include loteC_no_existe.ark`nx := 1`n" }
)

function Invoke-Ark {
    param([string]$ScriptPath, [string]$OutFile, [string]$ExtraArgs = "", [string]$ScriptArgs = "")
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    # Los argumentos del SCRIPT van despues de la ruta: ark.exe los expone
    # como A_Args, mientras que $ExtraArgs son switches del propio ark.exe.
    $psi.Arguments = "--console --no-dialog $ExtraArgs `"$ScriptPath`" $ScriptArgs"
    $psi.WorkingDirectory = $OutDir
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $colgado = $false
    if (-not $p.WaitForExit($TimeoutMs)) {
        $colgado = $true
        try { $p.Kill() } catch { }
        try { $p.WaitForExit(2000) | Out-Null } catch { }
    }
    $err = ""
    try { $err = $p.StandardError.ReadToEnd() } catch { }
    try { $p.StandardOutput.ReadToEnd() | Out-Null } catch { }
    $codigo = -1
    if (-not $colgado) { $codigo = $p.ExitCode }
    return @{ Colgado = $colgado; Codigo = $codigo; Err = $err }
}

$ok = 0
$fail = 0
$fallos = @()

foreach ($c in $casos) {
    $nombre = $c.Nombre
    $script = Join-Path $OutDir "$nombre.ark"
    $salida = Join-Path $OutDir "$nombre.txt"
    # Argumentos posicionales para el script (A_Args), no switches de ark.exe.
    $scriptArgs = ""
    if ($c.ContainsKey("ArgsExtra")) { $scriptArgs = $c.ArgsExtra }
    # No se borra nada: se deja una marca de "stale" que el script tiene que
    # sobrescribir. Asi un fichero viejo no puede dar un falso OK.
    [System.IO.File]::WriteAllText($salida, "<<stale>>")

    # Ficheros auxiliares que el caso necesita ANTES de arrancar (por ejemplo
    # el .ark que expande un #Include, que se resuelve en tiempo de carga).
    if ($c.ContainsKey("Setup")) {
        foreach ($k in $c.Setup.Keys) {
            $ruta = Join-Path $OutDir $k
            $dir = Split-Path -Parent $ruta
            if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
            [System.IO.File]::WriteAllText($ruta, $c.Setup[$k], (New-Object System.Text.UTF8Encoding($false)))
        }
    }

    $fuente = $c.Fuente
    if ($c.Modo -eq "valor") {
        # OUT es el fichero de salida del caso; el script lo escribe a mano.
        $fuente = $fuente.Replace("OUT", "`"$($nombre).txt`"")
    }
    if ($fuente -ne "") {
        [System.IO.File]::WriteAllText($script, $fuente, (New-Object System.Text.UTF8Encoding($false)))
    }

    if ($c.Modo -eq "error" -or $c.Modo -eq "check") {
        # Fichero que no existe: se le pasa una ruta inventada a proposito.
        if ($c.Nombre -eq "error_fichero_inexistente") {
            $script = Join-Path $OutDir ("no_existe_jamas_" + [guid]::NewGuid().ToString("N") + ".ark")
        }
        # Modo "check": solo parsea con `--check --strict` y se inspecciona el
        # stderr, porque el interprete nunca llega a ejecutarse.
        $extra = ""
        if ($c.Modo -eq "check") { $extra = "--check --strict" }
        $r = Invoke-Ark -ScriptPath $script -OutFile $salida -ExtraArgs $extra -ScriptArgs $scriptArgs
        $problema = $null
        if ($r.Colgado) { $problema = "el proceso NO termino (watchdog)" }
        elseif ($r.Codigo -ne $c.Codigo) { $problema = "exit=$($r.Codigo), se esperaba $($c.Codigo)" }
        elseif ($r.Err -notlike "*$($c.Esperado)*") { $problema = "stderr sin '$($c.Esperado)': $($r.Err.Trim())" }
        if ($problema) {
            $fail++
            $fallos += "$nombre : $problema"
            Write-Output ("FALLO  {0,-28} {1}" -f $nombre, $problema)
        } else {
            $ok++
            Write-Output ("ok     {0,-28} exit={1} '{2}'" -f $nombre, $r.Codigo, $c.Esperado)
        }
        continue
    }

    $r = Invoke-Ark -ScriptPath $script -OutFile $salida -ScriptArgs $scriptArgs
    if ($r.Colgado) {
        $fail++
        $fallos += "$nombre : el proceso NO termino (watchdog)"
        Write-Output ("FALLO  {0,-28} el proceso NO termino (watchdog)" -f $nombre)
        continue
    }
    if (-not (Test-Path $salida)) {
        $fail++
        $fallos += "$nombre : no escribio la salida. stderr: $($r.Err.Trim())"
        Write-Output ("FALLO  {0,-28} sin fichero de salida" -f $nombre)
        continue
    }
    $leido = ([System.IO.File]::ReadAllText($salida)).Trim()
    if ($leido -eq "<<stale>>") {
        $fail++
        $fallos += "$nombre : no escribio la salida. stderr: $($r.Err.Trim())"
        Write-Output ("FALLO  {0,-28} sin fichero de salida" -f $nombre)
        continue
    }
    if ($leido -ne $c.Esperado) {
        $fail++
        $fallos += "$nombre : '$leido' != '$($c.Esperado)'"
        Write-Output ("FALLO  {0,-28} '{1}' != '{2}'" -f $nombre, $leido, $c.Esperado)
    } else {
        $ok++
        Write-Output ("ok     {0,-28} {1}" -f $nombre, $leido)
    }
}

Write-Output ""
Write-Output ("RESUMEN: {0} ok, {1} fallos, {2} casos" -f $ok, $fail, $casos.Count)
if ($fail -gt 0) {
    Write-Output "Fallos:"
    foreach ($f in $fallos) { Write-Output "  - $f" }
    exit 1
}
exit 0
