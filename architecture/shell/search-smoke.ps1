# Disposable runner. Only the child receives the fixture Start Menu roots.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies 'Accessibility.dll' -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SearchProbe {
 delegate void Callback(IntPtr hook,uint evt,IntPtr h,int obj,int child,uint thread,uint time);
 [DllImport("user32.dll")] static extern IntPtr SetWinEventHook(uint first,uint last,IntPtr module,Callback cb,uint pid,uint tid,uint flags);
 [DllImport("user32.dll")] static extern bool UnhookWinEvent(IntPtr hook);
 [DllImport("oleacc.dll")] static extern int AccessibleObjectFromWindow(IntPtr h,uint id,ref Guid iid,[MarshalAs(UnmanagedType.Interface)] out Accessibility.IAccessible a);
 static readonly Callback receive=OnChange;
 static IntPtr hook,label;
 public static int Events {get; private set;}
 static void OnChange(IntPtr unused,uint evt,IntPtr h,int obj,int child,uint thread,uint time){
    if(h==label && obj==-4 && child==0)Events++;
 }
 public static void Observe(uint pid,IntPtr frame){
    label=GetDlgItem(frame,36);
    if(pid==0 || label==IntPtr.Zero)throw new Exception("Missing status fixture");
    hook=SetWinEventHook(0x8019,0x8019,IntPtr.Zero,receive,pid,0,0);
    if(hook==IntPtr.Zero)throw new Exception("Live region listener unavailable");
 }
 public static void Stop(){
    if(hook!=IntPtr.Zero)UnhookWinEvent(hook);
    hook=IntPtr.Zero;
 }
 public static string Status(){
    Guid iid=typeof(Accessibility.IAccessible).GUID;
    Accessibility.IAccessible a;
    Marshal.ThrowExceptionForHR(AccessibleObjectFromWindow(label,0xfffffffc,ref iid,out a));
    try{return a.get_accName(0);}
    finally{Marshal.ReleaseComObject(a);}
 }
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string str);
 [DllImport("user32.dll",EntryPoint="SendMessageW")] public static extern IntPtr Read(IntPtr h,int msg,IntPtr w,IntPtr l);
}
'@
function Wait-State($description,[scriptblock]$condition){
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do {
        if($app.HasExited){throw 'Desktop closed during search test'}
        if(& $condition){return}
        if($watch.ElapsedMilliseconds -gt 5000){throw "Timeout in $description"}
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
# Simulate lifecycle messages on the two fixture controls only. The native
# edits still receive every message. Leave installed keyboards unchanged.
function Ime-Message($control,$message,$command=0,$mask=0){
    $null=[SearchProbe]::Read($control,$message,[intptr]$command,[intptr]$mask)
}
function Wait-EditQueue($control){
    # EM_SETSEL as a FIFO fence after posted keys and EN_CHANGE work.
    $null=[SearchProbe]::Read($control,0xb1,[intptr]::Zero,[intptr]::Zero)
    if(![SearchProbe]::PostMessage($control,0xb1,[intptr]::Zero,[intptr]1)){throw 'Edit fence failed'}
    Wait-State 'edit queue' {
        [SearchProbe]::Read($control,0xb0,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 65536
    }
}
function Test-Conversion {
    Type-Query 'Select Beta'
    Wait-State 'IME launch sentinel' { (List-Value 0x18b) -eq 1 -and (Find-Row 'Select Beta') -eq 0 }
    Ime-Message $edit 0x282 5 1
    Key $edit 13
    Wait-EditQueue $edit
    Ime-Message $edit 0x282 4 1
    Type-Query 'Select'
    Wait-State 'IME baseline' { (List-Value 0x18b) -eq 2 -and (List-Value 0x188) -eq 0 }
    foreach($round in 0..20){
        $outcome='failed'
        $timer=[Diagnostics.Stopwatch]::new()
        try {
            $target=if($round%2){'Select'}else{$jp}
            $expected=if($round%2){2}else{1}
            $old=3-$expected
            Ime-Message $edit 0x10d
            Ime-Message $edit 0x282 5 3
            Type-Query 'transient-input'
            Key $edit 40
            Wait-EditQueue $edit
            if((List-Value 0x18b) -ne $old -or (List-Value 0x188) -ne 0){throw 'IME draft leaked to search'}
            Ime-Message $edit 0x282 4 1
            Ime-Message $edit 0x10e
            Type-Query $target
            Wait-EditQueue $edit
            if((List-Value 0x18b) -ne $old){throw 'IME remaining candidate lost protection'}
            $timer.Start()
            Ime-Message $edit 0x282 4 2
            Wait-State 'IME final result' { (List-Value 0x18b) -eq $expected }
            $timer.Stop()
            $first=if($round%2){'Select Alpha'}else{$jp}
            if((Find-Row $first) -ne 0 -or (List-Value 0x188) -ne 0){throw 'IME result identity'}
            $outcome='ok'
        } finally {
            $timer.Stop()
            $updates.Add([pscustomobject]@{trial=$round;metric='ime-close';ms=$timer.Elapsed.TotalMilliseconds;status=$outcome})
        }
    }
    # A cancelled edit restores the previous text and preserves selection.
    Type-Query 'Select'
    Wait-State 'IME cancel baseline' { (List-Value 0x18b) -eq 2 }
    Key $edit 40
    Wait-State 'IME restored arrows' { (List-Value 0x188) -eq 1 }
    Ime-Message $edit 0x282 5 1
    Type-Query $jp
    Wait-EditQueue $edit
    Type-Query 'Select'
    Ime-Message $edit 0x282 4 1
    Wait-EditQueue $edit
    if((List-Value 0x188) -ne 1 -or (Find-Row 'Select Beta') -ne 1){throw 'IME cancellation lost selection'}
    if(Test-Path -LiteralPath $marker){throw 'IME candidate confirmation launched shortcut'}
    $samples=@($updates|Where-Object {$_.metric -eq 'ime-close' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($samples.Count -ne 20){throw 'Incomplete IME trials'}
    Write-Host "IME simulated search n=20 median_ms=$(($samples[9]+$samples[10])/2) p95_ms=$($samples[18])"
}
function Test-AddressConversion {
    $folder=Join-Path $root $jp
    $null=[IO.Directory]::CreateDirectory($folder)
    $address=[SearchProbe]::GetDlgItem($frame,12)
    Key ([SearchProbe]::GetDlgItem($frame,15)) 9
    Wait-EditQueue $address
    if([SearchProbe]::SendMessage($address,12,[intptr]::Zero,$folder) -eq [intptr]::Zero){throw 'IME address delivery'}
    Ime-Message $address 0x282 5 1
    Key $address 13
    Wait-EditQueue $address
    $app.Refresh()
    if($app.MainWindowTitle -ne "Lacksan | $root"){throw 'IME candidate navigated early'}
    Ime-Message $address 0x282 4 1
    Key $address 13
    Wait-State 'IME address commit' { $app.Refresh(); $app.MainWindowTitle -eq "Lacksan | $folder" }
    Write-Host 'IME PASS simulated candidate Enter, cancellation, selection, Japanese search and address commit'
}
function Test-LiveStatus {
    # An out-of-context listener for the disposable process only. Keep the
    # hook out of all original query and file watcher measurement loops.
    [SearchProbe]::Observe($app.Id,$frame)
    try {
        Type-Query 'Suite'
        Wait-State 'live region baseline' {
            [Windows.Forms.Application]::DoEvents()
            [SearchProbe]::Events -gt 0 -and [SearchProbe]::Status() -ceq '512 results'
        }
        foreach($round in 0..20){
            $before=[SearchProbe]::Events
            $target=if($round%2){'Select'}else{'Suite 001'}
            $expected=if($round%2){'2 results'}else{'1 result'}
            $outcome='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try {
                Type-Query $target
                Wait-State 'live region event' {
                    [Windows.Forms.Application]::DoEvents()
                    [SearchProbe]::Events -gt $before -and [SearchProbe]::Status() -ceq $expected
                }
                $timer.Stop()
                if([SearchProbe]::Events -ne ($before+1)){throw 'Duplicate status event'}
                $outcome='ok'
            } finally {
                $timer.Stop()
                $updates.Add([pscustomobject]@{trial=$round;metric='live-region';ms=$timer.Elapsed.TotalMilliseconds;status=$outcome})
            }
        }
        $before=[SearchProbe]::Events
        Type-Query 'Suite 002'
        Wait-State 'unchanged count' { (Find-Row 'Suite 002') -eq 0 }
        [Threading.Thread]::Sleep(350)
        [Windows.Forms.Application]::DoEvents()
        if([SearchProbe]::Events -ne $before){throw 'Identical count announced twice'}
        Type-Query 'missing'
        Wait-State 'zero results' {
            [Windows.Forms.Application]::DoEvents()
            [SearchProbe]::Events -gt $before -and [SearchProbe]::Status() -ceq '0 results'
        }
        $samples=@($updates|Where-Object {$_.metric -eq 'live-region' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($samples.Count -ne 20){throw 'Incomplete live region trials'}
        Write-Host "STATUS PASS search WinEvent and MSAA name, unchanged count and zero results n=20 median_ms=$(($samples[9]+$samples[10])/2) p95_ms=$($samples[18])"
    } finally {
        [SearchProbe]::Stop()
    }
}
$root=Join-Path $env:TEMP ('SearchLab-'+[guid]::NewGuid())
$rows=[Collections.Generic.List[object]]::new()
$updates=[Collections.Generic.List[object]]::new()
$phase='startup'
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
    Wait-State 'stale shortcut' { $app.Refresh(); ($app.MainWindowTitle -like '*Missing shortcut*') -or (List-Value 0x18b) -eq 0 }
    Wait-State 'automatic removal' { (List-Value 0x18b) -eq 0 }
    $phase='watch'
    $src=Join-Path $other 'Select Beta.lnk'
    $nested=Join-Path $dir 'Tools'
    $null=New-Item -ItemType Directory -Path $nested
    Type-Query 'watch'
    Wait-State 'watch query' { (List-Value 0x18b) -eq 0 }
    foreach($trial in 0..20){
        $base=if($trial%2){$nested}else{$other}
        $shortcutName='Watch '+$trial
        $path=Join-Path $base ($shortcutName+'.lnk')
        $watch=[Diagnostics.Stopwatch]::StartNew()
        [IO.File]::Copy($src,$path)
        Wait-State 'automatic addition' { (Find-Row $shortcutName) -eq 0 -and (List-Value 0x18b) -eq 1 }
        $watch.Stop()
        $updates.Add([pscustomobject]@{trial=$trial;metric='add';ms=$watch.Elapsed.TotalMilliseconds;status='ok'})
        $watch.Restart()
        [IO.File]::Delete($path)
        Wait-State 'automatic deletion' { (List-Value 0x18b) -eq 0 }
        $watch.Stop()
        $updates.Add([pscustomobject]@{trial=$trial;metric='remove';ms=$watch.Elapsed.TotalMilliseconds;status='ok'})
    }
    $phase='rename'
    $first=Join-Path $nested 'Watch Before.lnk'
    $second=Join-Path $nested 'Watch After.lnk'
    [IO.File]::Copy($src,$first)
    Wait-State 'rename baseline' { (Find-Row 'Watch Before') -eq 0 }
    [IO.File]::Move($first,$second)
    Wait-State 'automatic rename' { (Find-Row 'Watch After') -eq 0 -and (Find-Row 'Watch Before') -lt 0 }
    if ((List-Value 0x188) -ne -1){throw 'Removed selection changed launch target'}
    [IO.File]::Delete($second)
    Wait-State 'rename cleanup' { (List-Value 0x18b) -eq 0 }
    $phase='ime'
    Test-Conversion
    $phase='selection'
    Type-Query 'select'
    Wait-State 'two results' { (List-Value 0x18b) -eq 2 -and (Find-Row 'Select Beta') -eq 1 }
    Key $edit 40
    Wait-State 'arrow selection' { (List-Value 0x188) -eq 1 }
    $earlier=Join-Path $nested 'Select A.lnk'
    [IO.File]::Copy($src,$earlier)
    Wait-State 'selection moved' { (Find-Row 'Select Beta') -eq 2 -and (List-Value 0x188) -eq 2 }
    [IO.File]::Delete($earlier)
    Wait-State 'selection restored' { (Find-Row 'Select Beta') -eq 1 -and (List-Value 0x188) -eq 1 }
    Key $edit 13
    Wait-State 'shortcut activation' { Test-Path -LiteralPath $marker }
    Key $edit 27
    Wait-State 'clear' { (List-Value 0x18b) -eq 515 }
    $phase='accessibility'
    Test-LiveStatus
    Key $edit 27
    Wait-State 'clear after live region' { (List-Value 0x18b) -eq 515 }
    Key $edit 27
    Wait-State 'return to folder' { $app.Refresh(); $app.MainWindowTitle -eq "Lacksan | $root" }
    $phase='ime-address'
    Test-AddressConversion
    $phase='hidden'
    foreach($i in 1..32){[IO.File]::Copy($src,(Join-Path $nested ("Bulk $i.lnk")))}
    Key ([SearchProbe]::GetDlgItem($frame,2)) 13
    Wait-State 'burst across view change' { (List-Value 0x18b) -eq 547 }
    Type-Query 'bulk'
    Wait-State 'burst parity' { (List-Value 0x18b) -eq 32 }
    Key ([SearchProbe]::GetDlgItem($frame,5)) 13
    Wait-State 'manual refresh' { (List-Value 0x18b) -eq 32 }
    foreach($metric in 'add','remove'){
        $matched=@($updates|Where-Object {$_.metric -eq $metric -and $_.trial -gt 0})
        if(($matched.trial -join ',') -ne ((1..20) -join ',')){throw 'Index update trials incomplete'}
        $times=@($matched.ms|Sort-Object)
        Write-Host "INDEXWATCH $metric n=20 median_ms=$(($times[9]+$times[10])/2) p95_ms=$($times[18])"
    }
    Write-Host 'INDEXWATCH PASS rename, selection identity, removal safety, both roots, nested burst'
    $a=@($rows|Where-Object trial -gt 0|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing search samples'}
    Write-Host "SEARCH PASS index, Unicode, stale refresh, arrow, activation, escape. n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
} catch {
    $updates.Add([pscustomobject]@{trial=$trial;metric=$phase;ms=$null;status='failed'})
    if($phase -eq 'startup'){$rows.Add([pscustomobject]@{trial=$rows.Count;ms=$null;status='failed'})}
    throw
} finally {
    $updates|Export-Csv "$PSScriptRoot/index-updates.csv" -NoTypeInformation
    $rows|Export-Csv "$PSScriptRoot/search.csv" -NoTypeInformation
    if($app -and !$app.HasExited){$null=$app.CloseMainWindow();if(!$app.WaitForExit(2000)){$app.Kill()}}
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
