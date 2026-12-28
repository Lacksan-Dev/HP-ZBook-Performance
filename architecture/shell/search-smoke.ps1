# Disposable runner. Only the child receives the fixture Start Menu roots.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SearchProbe {
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string str);
 [DllImport("user32.dll",EntryPoint="SendMessageW")] public static extern IntPtr Read(IntPtr h,int msg,IntPtr w,IntPtr l);
}
'@
function Wait-State($label,[scriptblock]$condition){
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do {
        if($app.HasExited){throw 'Desktop closed during search test'}
        if(& $condition){return}
        if($watch.ElapsedMilliseconds -gt 5000){throw "Timeout in $label"}
        [Threading.Thread]::Sleep(1)
    }while($true)
}
function Key($h,$code){
    if(![SearchProbe]::PostMessage($h,0x100,[intptr]$code,[intptr]1)){throw 'Key delivery failed'}
}
function Type-Query([string]$value){
    if([SearchProbe]::SendMessage($edit,12,[intptr]::Zero,$value) -eq [intptr]::Zero){throw 'Query delivery failed'}
}
function Find-Row($name){
    return [SearchProbe]::SendMessage($list,0x1a2,[intptr](-1),$name).ToInt32()
}
function List-Value($msg){
    return [SearchProbe]::Read($list,$msg,[intptr]::Zero,[intptr]::Zero).ToInt32()
}
$root=Join-Path $env:TEMP ('SearchLab-'+[guid]::NewGuid())
$rows=[Collections.Generic.List[object]]::new()
$app=$null
try {
    $user=Join-Path $root 'user'
    $common=Join-Path $root 'common'
    $rel='Microsoft\Windows\Start Menu\Programs'
    $dir=Join-Path $user $rel
    $other=Join-Path $common $rel
    $null=New-Item -Type Directory -Path $dir,$other -Force
    foreach($i in 0..511){ [IO.File]::WriteAllText((Join-Path $dir ('Suite {0:D3}.lnk' -f $i)),'') }
    $jp=([string][char]0x6771)+[char]0x4eac
    [IO.File]::WriteAllText((Join-Path $other "$jp.lnk"),'')
    $stale=Join-Path $other 'Obsolete.lnk'
    [IO.File]::WriteAllText($stale,'')
    $marker=Join-Path $root 'selected.ok'
    # A real shortcut and a harmless local target for Enter verification.
    $target=Join-Path $root 'Target.exe'
    Add-Type -OutputAssembly $target -OutputType WindowsApplication -TypeDefinition @'
public class Target {
 public static void Main() {
  System.IO.File.WriteAllText(System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory,"selected.ok"),"ok");
 }
}
'@
    $link=(New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $other 'Select Beta.lnk'))
    $link.TargetPath=$target
    $link.Save()
    [IO.File]::WriteAllText((Join-Path $other 'Select Alpha.lnk'),'')
    $start=New-Object Diagnostics.ProcessStartInfo
    $start.FileName="$PSScriptRoot\desktop.exe"
    $start.Arguments='"'+$root+'"'
    $start.UseShellExecute=$false
    $start.EnvironmentVariables['APPDATA']=$user
    $start.EnvironmentVariables['ProgramData']=$common
    $app=[Diagnostics.Process]::Start($start)
    Wait-State 'folder' { $app.Refresh(); $app.MainWindowTitle -like 'Lacksan | *' }
    $frame=$app.MainWindowHandle
    $list=[SearchProbe]::GetDlgItem($frame,9)
    $edit=[SearchProbe]::GetDlgItem($frame,10)
    Key ([SearchProbe]::GetDlgItem($frame,2)) 13
    Wait-State 'initial index' { (List-Value 0x18b) -eq 516 }
    foreach($trial in 0..20){
        $item='Suite {0:D3}' -f (($trial*113)%512)
        $watch=[Diagnostics.Stopwatch]::StartNew()
        Type-Query $item.ToUpperInvariant()
        Wait-State 'exact match' { (List-Value 0x18b) -eq 1 -and (Find-Row $item) -eq 0 }
        $watch.Stop()
        $rows.Add([pscustomobject]@{trial=$trial;ms=$watch.Elapsed.TotalMilliseconds;status='ok'})
    }
    Type-Query 'missing'
    Wait-State 'empty result' { (List-Value 0x18b) -eq 0 }
    Type-Query $jp.Substring(0,1)
    Wait-State 'Japanese prefix' { (Find-Row $jp) -eq 0 }
    Type-Query 'Obsolete'
    Wait-State 'old item' { (Find-Row 'Obsolete') -eq 0 }
    Remove-Item -LiteralPath $stale
    Key $edit 13
    Wait-State 'stale shortcut' { $app.Refresh(); $app.MainWindowTitle -like '*Missing shortcut*' }
    Key ([SearchProbe]::GetDlgItem($frame,5)) 13
    Wait-State 'refresh' { (List-Value 0x18b) -eq 0 }
    Type-Query 'select'
    Wait-State 'two results' { (List-Value 0x18b) -eq 2 -and (Find-Row 'Select Beta') -eq 1 }
    Key $edit 40
    Wait-State 'arrow selection' { (List-Value 0x188) -eq 1 }
    Key $edit 13
    Wait-State 'shortcut activation' { Test-Path -LiteralPath $marker }
    Key $edit 27
    Wait-State 'clear' { (List-Value 0x18b) -eq 515 }
    Key $edit 27
    Wait-State 'return to folder' { $app.Refresh(); $app.MainWindowTitle -eq "Lacksan | $root" }
    $a=@($rows|Where-Object trial -gt 0|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing search samples'}
    Write-Host "SEARCH PASS index, Unicode, stale refresh, arrow, activation, escape. n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
} catch {
    $rows.Add([pscustomobject]@{trial=$rows.Count;ms=$null;status='failed'})
    throw
} finally {
    $rows|Export-Csv "$PSScriptRoot/search.csv" -NoTypeInformation
    if($app -and !$app.HasExited){$null=$app.CloseMainWindow();if(!$app.WaitForExit(2000)){$app.Kill()}}
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
