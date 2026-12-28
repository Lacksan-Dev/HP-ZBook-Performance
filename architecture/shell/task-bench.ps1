# Both variants observe the same real WinForms window on a disposable desktop.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class TaskProbe {
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr GetProp(IntPtr h,string key);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string str);
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool QueryProcessCycleTime(IntPtr h,out ulong cycles);
}
'@
$rows=[Collections.Generic.List[object]]::new()
$apps=@{}
$lists=@{}
$fixture=New-Object Windows.Forms.Form
$prefix='Fixture-'+[guid]::NewGuid().ToString('N')
$variants=@('poll','events')
function Sample-Process($key){
    $app=$apps[$key]
    $app.Refresh()
    if ($app.HasExited){throw 'Task probe process exited'}
    $ticks=[uint64]0
    if (![TaskProbe]::QueryProcessCycleTime($app.Handle,[ref]$ticks)){throw 'Missing CPU cycles'}
    $count=[TaskProbe]::GetProp($app.MainWindowHandle,'Lacksan.Test.Scans').ToInt64()
    if ($count -le 0){throw 'Missing scan counter'}
    return @{scans=$count;cpu_ms=$app.TotalProcessorTime.TotalMilliseconds;cycles=$ticks}
}
function Measure-Title([int]$trial,[bool]$burst){
    $target="$prefix-$trial"
    $watch=[Diagnostics.Stopwatch]::StartNew()
    if($burst){foreach($i in 1..50){$fixture.Text="$prefix-temp-$i"}}
    $fixture.Text=$target
    $seen=@{}
    do {
        [Windows.Forms.Application]::DoEvents()
        $order=if($trial%2){'events','poll'}else{'poll','events'}
        foreach($key in $order){
            if (!$seen.ContainsKey($key) -and [TaskProbe]::SendMessage($lists[$key],0x1a2,[intptr](-1),$target).ToInt32() -ge 0){
                $seen[$key]=$watch.Elapsed.TotalMilliseconds
            }
        }
        if($seen.Count -eq 2){break}
        Start-Sleep -Milliseconds 4
    }while($watch.ElapsedMilliseconds -lt 3000)
    foreach($key in $variants){
        $rows.Add([pscustomobject]@{metric='rename_ms';variant=$key;trial=$trial;value=$seen[$key];status=$(if($seen.ContainsKey($key)){'ok'}else{'timeout'})})
    }
    if($seen.Count -ne 2){throw 'A window title failed to converge'}
}
try {
    foreach($key in $variants){
        $app=Start-Process "$PSScriptRoot\$key.exe" -ArgumentList ('"'+$PSScriptRoot+'"') -PassThru
        $apps[$key]=$app
        $clock=[Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 20
            $app.Refresh()
            if($app.HasExited -or $clock.ElapsedMilliseconds -gt 5000){throw 'Missing desktop'}
        }while($app.MainWindowTitle -notlike 'Lacksan | *')
        $lists[$key]=[TaskProbe]::GetDlgItem($app.MainWindowHandle,9)
        $all=[TaskProbe]::GetDlgItem($app.MainWindowHandle,24)
        if (![TaskProbe]::PostMessage($all,0x100,[intptr]13,[intptr]1)){throw 'Failed to open task list'}
    }
    $fixture.Text=$prefix
    $fixture.Show()
    Measure-Title 0 $false
    Start-Sleep -Milliseconds 600
    $before=@{}
    foreach($key in $variants){
        $before[$key]=Sample-Process $key
        $mode=[TaskProbe]::GetProp($apps[$key].MainWindowHandle,'Lacksan.Test.Mode').ToInt32()
        if (($key -eq 'events' -and $mode -ne 2) -or ($key -eq 'poll' -and $mode -ne 1)){
            throw 'Unexpected taskbar mode or event registration fallback'
        }
    }
    foreach($trial in 1..10){
        Start-Sleep -Milliseconds 1000
        foreach($key in $variants){
            $after=Sample-Process $key
            foreach($metric in 'scans','cpu_ms','cycles'){
                $rows.Add([pscustomobject]@{metric=$metric;variant=$key;trial=$trial;value=($after[$metric]-$before[$key][$metric]);status='ok'})
            }
            $before[$key]=$after
        }
    }
    # Spread change times through the 500 ms polling period.
    foreach($trial in 1..20){
        Start-Sleep -Milliseconds (12+(($trial*7)%20)*25)
        Measure-Title $trial $false
    }
    Measure-Title -trial (-1) -burst $true
    foreach($metric in 'rename_ms','scans','cpu_ms','cycles'){
        foreach($key in $variants){
            $expected=if($metric -eq 'rename_ms'){20}else{10}
            $samples=@($rows|Where-Object {$_.metric -eq $metric -and $_.variant -eq $key -and $_.trial -gt 0 -and $_.status -eq 'ok'})
            if (($samples.trial -join ',') -ne ((1..$expected) -join ',')){throw 'Unexpected paired trial IDs'}
            $a=@($samples.value|Sort-Object)
            $median=($a[$a.Count/2-1]+$a[$a.Count/2])/2
            $tail=$a[[int][math]::Ceiling(0.95*$a.Count)-1]
            $sum=($a|Measure-Object -Sum).Sum
            Write-Host "TASKBENCH $metric $key n=$($a.Count) median=$median p95=$tail sum=$sum"
        }
    }
    Write-Host 'TASKBENCH PASS both variants converged after 50 intermediate titles'
} catch {
    $rows.Add([pscustomobject]@{metric='test';variant='pair';trial=-2;value=$null;status='failed'})
    throw
} finally {
    $rows | Export-Csv "$PSScriptRoot/task-comparison.csv" -NoTypeInformation
    $fixture.Dispose()
    foreach($app in $apps.Values){
        if(!$app.HasExited){
            $null=$app.CloseMainWindow()
            if(!$app.WaitForExit(2000)){$app.Kill()}
        }
    }
}
