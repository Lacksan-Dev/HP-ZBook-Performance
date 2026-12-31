# Hosted copy lab only. Exercise the actual owner-data report and MSAA callback.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'

function Assert-ReportRow([int]$index,[string]$name){
    $zero=[intptr]::Zero
    $top=[Nav]::List($grid,0x1027,$zero,$zero).ToInt32()
    $page=[Nav]::List($grid,0x1028,$zero,$zero).ToInt32()
    if([Nav]::RowName($grid,($index+1)) -cne $name -or
       [Nav]::List($grid,0x1032,$zero,$zero).ToInt32() -ne 1 -or
       [Nav]::List($grid,0x100c,[intptr](-1),[intptr]1).ToInt32() -ne $index -or
       [Nav]::List($grid,0x1042,$zero,$zero).ToInt32() -ne $index -or
       $index -lt $top -or $index -ge ($top+$page)){
        throw "Report name, selection, focus, anchor or visibility failed at $index (top $top page $page)"
    }
}
function Replay-Report([int]$key,$notice,[int]$index,$name){
    Set-RefreshPolicy 2
    Send-HistoryKey $key $grid
    Wait-Status $notice
    Wait-Selection $grid $index
    $null=Read-Refresh 2
    Assert-ReportRow $index $name
}
$dir=Join-Path $Fixture 'VirtualRefresh'
$null=[IO.Directory]::CreateDirectory($dir)
$old=Join-Path $dir 'Alpha'
$next=Join-Path $dir 'Zulu'
[IO.File]::WriteAllText($old,'payload')
foreach($i in 1..2047){
    [IO.File]::WriteAllText((Join-Path $dir ('Middle-{0:D4}' -f $i)),"fixed-$i")
}
Visit-Transfer $dir 2048
$grid=Await-Control $frames.Rust 13
Send-Key $grid 0x24
Wait-Selection $grid 0
foreach($trial in 0..20){
    $order=if($trial%2){'Row','Reload'}else{'Reload','Row'}
    foreach($side in $order){
        $policy=if($side -eq 'Reload'){1}else{2}
        $status='failed'
        $viewMs=$null
        $timer=[Diagnostics.Stopwatch]::new()
        try{
            [Threading.Thread]::Sleep(60)
            Send-Key $grid 0x71
            Wait-Status 'Enter to rename'
            Assert-Address 'Alpha'
            Set-AddressText 'Zulu'
            Set-RefreshPolicy $policy
            $timer.Start()
            Send-Key $address 13
            Wait-Selection $grid 2047
            Await-View Rust $dir 2048
            Assert-Address $dir
            $timer.Stop()
            $viewMs=Read-Refresh $policy
            Assert-ReportRow 2047 'Zulu'
            if([Nav]::RowName($grid,1) -cne 'Middle-0001' -or [IO.File]::Exists($old) -or
               [IO.File]::ReadAllText($next) -cne 'payload'){throw 'Report move parity failed'}
            Replay-Report $undo 'Rename undone' 0 'Alpha'
            if([Nav]::RowName($grid,2048) -cne 'Middle-2047' -or [IO.File]::Exists($next) -or
               [IO.File]::ReadAllText($old) -cne 'payload'){throw 'Report reset parity failed'}
            $status='ok'
        }finally{
            $timer.Stop()
            $Rows.Add([pscustomobject]@{operation='VirtualReady';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            $Rows.Add([pscustomobject]@{operation='VirtualView';variant=$side;trial=$trial;ms=$viewMs;status=$status})
        }
    }
}
Replay-Report $redo 'Rename redone' 2047 'Zulu'
[IO.File]::WriteAllText((Join-Path $dir 'Beta'),'external')
Await-View Rust $dir 2049
Wait-Selection $grid 2048
if([Nav]::RowName($grid,2049) -cne 'Zulu'){throw 'Report watcher lost selection identity'}
# The index stays fixed, so synchronize on the completed edit before reading the label.
$unicode=([char]0x6771).ToString()+[char]0x4eac
Send-Key $grid 0x71
Wait-Status 'Enter to rename'
Assert-Address 'Zulu'
Set-AddressText $unicode
Set-RefreshPolicy 2
Send-Key $address 13
$null=Read-Refresh 2
Wait-Selection $grid 2048
Assert-ReportRow 2048 $unicode
if([IO.File]::Exists($next) -or [IO.File]::ReadAllText((Join-Path $dir $unicode)) -cne 'payload'){
    throw 'Same-index rename parity failed'
}
foreach($i in 1..2047){
    if([IO.File]::ReadAllText((Join-Path $dir ('Middle-{0:D4}' -f $i))) -cne "fixed-$i"){
        throw 'Report neighbor changed'
    }
}
Write-Host 'VIRTUAL PASS rename, focus, selection mark, viewport, undo, redo, insertion and Unicode'
foreach($metric in 'VirtualReady','VirtualView'){
    foreach($side in 'Reload','Row'){
        $a=@($Rows|Where-Object {$_.operation -eq $metric -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 20){throw "Incomplete $metric $side"}
        Write-Host "VIRTUAL $metric $side n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    }
}
