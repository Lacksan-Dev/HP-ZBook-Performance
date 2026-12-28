# Disposable test desktop only. Both applications see the same temporary tree.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Nav {
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string s);
 [DllImport("user32.dll",EntryPoint="SendMessageW")] public static extern IntPtr List(IntPtr h,int m,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr GetProp(IntPtr h,string key);
 public static bool Ready(IntPtr frame,IntPtr list,string title,int count) {
  var s=new StringBuilder(1024);
  GetWindowText(frame,s,s.Capacity);
  return s.ToString()==title && IsWindowVisible(frame) &&
   (list==IntPtr.Zero || List(list,0x18b,IntPtr.Zero,IntPtr.Zero).ToInt32()==count);
 }
}
'@
$apps=@{}
$frames=@{}
$lists=@{}
$updates=[Collections.Generic.List[object]]::new()
$rows=[Collections.Generic.List[object]]::new()
$root=Join-Path $env:TEMP ('FolderLab-'+[guid]::NewGuid())
$child=Join-Path $root 'Child'
$branch=Join-Path $root 'Branch'
function Send-Key($window,[int]$key,[bool]$alt=$false){
    $msg=if($alt){0x104}else{0x100}
    $flags=if($alt){0x20000001}else{1}
    if(![Nav]::PostMessage($window,$msg,[intptr]$key,[intptr]$flags)){throw 'Key delivery failed'}
}
function Await-View($variant,$path,$count){
    $prefix=if($variant -eq 'Rust'){'Lacksan | '}else{'Explorer control | '}
    $frame=$frames[$variant]
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while(![Nav]::Ready($frame,$lists[$variant],($prefix+$path),$count)){
        if($apps[$variant].HasExited){throw "$variant exited with code $($apps[$variant].ExitCode)"}
        if($clock.ElapsedMilliseconds -gt 8000){throw "$variant folder timeout"}
        # Let the native host sample view state independently of its 10ms timer.
        $null=[Nav]::PostMessage($frame,0x8078,[intptr]::Zero,[intptr]::Zero)
        [Threading.Thread]::Sleep(1)
    }
}
function Choose-Folder($name){
    $idx=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)
    if($idx.ToInt32() -lt 0){throw 'Missing folder row'}
    $null=[Nav]::List($lists.Rust,0x186,$idx,[intptr]::Zero)
    Send-Key $lists.Rust 13
}
function Assert-Selection($name){
    $selected=[Nav]::List($lists.Rust,0x188,[intptr]::Zero,[intptr]::Zero)
    if($selected.ToInt32() -lt 0 -or $selected -ne [Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)){throw 'Selection identity lost'}
}
function Measure-Updates {
    $probe=Join-Path $child 'AAA.txt'
    $compare=$true
    $sequence=0
    foreach($round in 0..10){
        foreach($change in 'Create','Delete'){
            $sequence++
            $create=$change -eq 'Create'
            $expected=if($create){65}else{64}
            $rustMs=$refMs=$null
            $timer=[Diagnostics.Stopwatch]::StartNew()
            if($create){[IO.File]::WriteAllText($probe,'')}else{[IO.File]::Delete($probe)}
            do{
                if($compare -and $null -eq $refMs){
                    # A unique request ID excludes delayed replies from the previous change.
                    $null=[Nav]::PostMessage($frames.ExplorerControl,0x8079,[intptr]$expected,[intptr]$sequence)
                    if([Nav]::GetProp($frames.ExplorerControl,'Lacksan.Test.Observed').ToInt32() -eq $sequence){
                        $refMs=$timer.Elapsed.TotalMilliseconds
                    }
                }
                if($null -eq $rustMs -and [Nav]::List($lists.Rust,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq $expected){
                    $rustMs=$timer.Elapsed.TotalMilliseconds
                }
                if($null -ne $rustMs -and (!$compare -or $null -ne $refMs)){break}
                [Threading.Thread]::Sleep(4)
            }while($timer.ElapsedMilliseconds -lt 6000)
            $found=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'AAA.txt').ToInt32() -ge 0
            $status=if($null -eq $rustMs){'timeout'}elseif($found -ne $create){'wrong-name'}else{'ok'}
            $updates.Add([pscustomobject]@{operation=$change;variant='Rust';trial=$round;ms=$rustMs;status=$status})
            if($compare){
                $refStatus=if($null -eq $refMs){'timeout'}else{'ok'}
                $updates.Add([pscustomobject]@{operation=$change;variant='ExplorerControl';trial=$round;ms=$refMs;status=$refStatus})
                if($null -eq $refMs){
                    Write-Warning "FOLDERWATCH ExplorerControl $change timeout trial=$round. Continuing Rust checks."
                    $compare=$false
                }
            }
            if($status -ne 'ok'){throw "Rust $change $status trial=$round"}
            Assert-Selection 'child1.txt'
        }
    }
    foreach($change in 'Create','Delete'){
        foreach($side in 'Rust','ExplorerControl'){
            $a=@($updates|Where-Object {$_.operation -eq $change -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
            if($a.Count -eq 10){
                Write-Host "FOLDERWATCH $change $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
            }
        }
    }
}
function Test-Changes {
    # Same-count rename must clear selection instead of choosing a neighbor.
    $old=Join-Path $child 'child1.txt'
    $new=Join-Path $child 'renamed.txt'
    [IO.File]::Move($old,$new)
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'renamed.txt').ToInt32() -lt 0){
        if($timer.ElapsedMilliseconds -gt 6000){throw 'Rename timeout'}
        [Threading.Thread]::Sleep(5)
    }
    if([Nav]::List($lists.Rust,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne -1){throw 'Selected neighbor on rename'}
    [IO.File]::Move($new,$old)
    foreach($i in 1..32){[IO.File]::WriteAllText((Join-Path $child "burst$i.txt"),'')}
    Await-View Rust $child 96
    foreach($i in 1..32){[IO.File]::Delete((Join-Path $child "burst$i.txt"))}
    Await-View Rust $child 64
    if([Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'child1.txt').ToInt32() -lt 0){throw 'Missing restored path'}
    Write-Host 'FOLDERWATCH PASS selection, rename and 32-file burst'
}
function Close-Host($app){
    if(!$app.HasExited){$null=$app.CloseMainWindow();if(!$app.WaitForExit(2000)){$app.Kill();$app.WaitForExit()}}
}
$trial=-1
$operation='setup'
$variant='Rust'
try{
    $null=New-Item -Type Directory -Path $child,$branch -Force
    foreach($i in 1..126){[IO.File]::WriteAllText((Join-Path $root "parent$i.txt"),'')}
    foreach($i in 1..64){[IO.File]::WriteAllText((Join-Path $child "child$i.txt"),'')}
    foreach($variant in 'Rust','ExplorerControl'){
        $exe=if($variant -eq 'Rust'){'desktop.exe'}else{'explorer-view.exe'}
        $app=Start-Process "$PSScriptRoot\$exe" -ArgumentList ('"'+$root+'" --history') -PassThru
        $apps[$variant]=$app
        $clock=[Diagnostics.Stopwatch]::StartNew()
        do{
            Start-Sleep -Milliseconds 15
            $app.Refresh()
            if($app.HasExited -or $clock.ElapsedMilliseconds -gt 8000){throw "$variant startup failed"}
        }while($app.MainWindowHandle -eq [intptr]::Zero)
        $frames[$variant]=$app.MainWindowHandle
        $lists[$variant]=if($variant -eq 'Rust'){[Nav]::GetDlgItem($app.MainWindowHandle,9)}else{[intptr]::Zero}
        Await-View $variant $root 128
        if($variant -eq 'Rust'){Choose-Folder 'Child'}else{Send-Key $frames[$variant] 13}
        Await-View $variant $child 64
    }
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ExplorerControl'}else{'ExplorerControl','Rust'}
        foreach($operation in 'Back','Forward'){
            $back=$operation -eq 'Back'
            $key=if($back){37}else{39}
            $path=if($back){$root}else{$child}
            $count=if($back){128}else{64}
            foreach($variant in $order){
                $clock=[Diagnostics.Stopwatch]::StartNew()
                Send-Key $frames[$variant] $key $true
                Await-View $variant $path $count
                $clock.Stop()
                if($back -and $variant -eq 'Rust'){Assert-Selection 'Child'}
                $rows.Add([pscustomobject]@{operation=$operation;variant=$variant;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status='ok'})
            }
        }
    }
    $operation='updates'
    $variant='Rust'
    $trial=-1
    $idx=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'child1.txt')
    $null=[Nav]::List($lists.Rust,0x186,$idx,[intptr]::Zero)
    Assert-Selection 'child1.txt'
    Measure-Updates
    Close-Host $apps.ExplorerControl
    Test-Changes
    $variant='Rust'
    $operation='recovery'
    $trial=-1
    Send-Key $lists.Rust 38 $true
    Await-View Rust $root 128
    Assert-Selection 'Child'
    # Up is a new visit, so Back goes into Child. Forward returns to the root.
    Send-Key ([Nav]::GetDlgItem($frames.Rust,6)) 13
    Await-View Rust $child 64
    Send-Key ([Nav]::GetDlgItem($frames.Rust,7)) 13
    Await-View Rust $root 128
    Choose-Folder 'Branch'
    Await-View Rust $branch 0
    Send-Key $lists.Rust 37 $true
    Await-View Rust $root 128
    Rename-Item -LiteralPath $branch -NewName 'Moved'
    Send-Key $lists.Rust 39 $true
    Await-View Rust ($root+' (destination unavailable)') 128
    Send-Key $lists.Rust 116
    Await-View Rust $root 128
    Choose-Folder 'Moved'
    Await-View Rust (Join-Path $root 'Moved') 0
    if([Nav]::IsWindowEnabled([Nav]::GetDlgItem($frames.Rust,7))){throw 'Forward stack survived a new visit'}
    Write-Host 'HISTORY PASS selection, Up, toolbar, missing destination, F5 and branch replacement'
    foreach($operation in 'Back','Forward'){
        foreach($variant in 'Rust','ExplorerControl'){
            $samples=@($rows|Where-Object {$_.trial -gt 0 -and $_.variant -eq $variant -and $_.operation -eq $operation})
            if(($samples.trial -join ',') -ne ((1..10) -join ',')){throw 'Incomplete navigation pairs'}
            $a=@($samples.ms|Sort-Object)
            Write-Host "NAVBENCH $operation $variant n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
        }
    }
}catch{
    $rows.Add([pscustomobject]@{operation=$operation;variant=$variant;trial=$trial;ms=$null;status='failed'})
    throw
}finally{
    $updates|Export-Csv "$PSScriptRoot/folder-updates.csv" -NoTypeInformation
    $rows|Export-Csv "$PSScriptRoot/navigation.csv" -NoTypeInformation
    foreach($app in $apps.Values){Close-Host $app}
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
