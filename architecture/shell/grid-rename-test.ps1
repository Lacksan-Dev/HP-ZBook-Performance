# Hosted preview only. Keep the merged public source outside the shelf.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
$base=Join-Path $Fixture 'GridRefresh'
$dir=Join-Path $base 'Personal'
$shared=Join-Path $base 'Public'
$old=Join-Path $dir 'Alpha'
$next=Join-Path $dir 'Zulu.v2'
$null=[IO.Directory]::CreateDirectory($old)
$null=[IO.Directory]::CreateDirectory($shared)
[IO.File]::WriteAllText((Join-Path $old 'leaf'),'personal')
foreach($i in 1..127){
    [IO.File]::WriteAllText((Join-Path $shared ('Middle-{0:D4}' -f $i)),"public-$i")
}

function Assert-Icon([int]$index,$name){
    $zero=[intptr]::Zero
    if([Nav]::RowName($grid,($index+1)) -cne $name -or
       [Nav]::List($grid,0x1032,$zero,$zero).ToInt32() -ne 1 -or
       [Nav]::List($grid,0x100c,[intptr](-1),[intptr]1).ToInt32() -ne $index -or
       [Nav]::List($grid,0x1042,$zero,$zero).ToInt32() -ne $index){
        throw "Wrong accessible icon, selection, focus or anchor at $index"
    }
    if([IO.File]::ReadAllText((Join-Path (Join-Path $dir $name) 'leaf')) -cne 'personal'){
        throw 'Renamed folder lost its child'
    }
}
function Edit-Icon($name,[int]$policy){
    Send-Key $grid 0x71
    Wait-Status 'Enter to rename'
    Assert-Address 'Alpha'
    Set-AddressText $name
    Set-RefreshPolicy $policy
}
function Replay-Icon($key,$notice,$index,$name,$count,$expectedMode){
    Set-RefreshPolicy 2
    Send-HistoryKey $key $grid
    Wait-Status $notice
    $null=Read-Refresh $expectedMode
    Await-View Rust $dir $count
    Wait-Selection $grid $index
    Assert-Icon $index $name
}

$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$base+'" --fixture-grid') -PassThru
try{
    $apps=@{Rust=$app}
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Threading.Thread]::Sleep(10)
        $app.Refresh()
        if($app.HasExited -or $limit.ElapsedMilliseconds -gt 8000){throw 'Grid lab unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $address=Await-Control $frames.Rust 12
    $lists=@{Rust=[Nav]::GetDlgItem($frames.Rust,15)}
    $grid=Await-Control $frames.Rust 14
    Await-View Rust $dir 128
    Send-Key $grid 35
    Wait-Selection $grid 127
    Send-Key $grid 0x71
    Wait-Status 'Rename unavailable'
    Assert-Address $dir
    Send-Key $grid 36
    Wait-Selection $grid 0
    foreach($trial in 0..20){
        $order=if($trial%2){'Icon','Reload'}else{'Reload','Icon'}
        foreach($side in $order){
            $policy=if($side -eq 'Reload'){1}else{2}
            $status='failed'
            $viewMs=$null
            $timer=[Diagnostics.Stopwatch]::new()
            try{
                [Threading.Thread]::Sleep(60)
                Edit-Icon 'Zulu.v2' $policy
                $timer.Start()
                Send-Key $address 13
                Wait-Selection $grid 127
                Await-View Rust $dir 128
                Assert-Address $dir
                $timer.Stop()
                $viewMs=Read-Refresh $policy
                Assert-Icon 127 'Zulu.v2'
                if([IO.Directory]::Exists($old) -or [Nav]::RowName($grid,1) -cne 'Middle-0001'){
                    throw 'Grid forward order'
                }
                Replay-Icon $undo 'Rename undone' 0 'Alpha' 128 2
                if([IO.Directory]::Exists($next) -or [Nav]::RowName($grid,128) -cne 'Middle-0127'){
                    throw 'Grid reverse order'
                }
                $status='ok'
            }finally{
                $timer.Stop()
                $Rows.Add([pscustomobject]@{operation='GridReady';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
                $Rows.Add([pscustomobject]@{operation='GridView';variant=$side;trial=$trial;ms=$viewMs;status=$status})
            }
        }
    }
    Replay-Icon $redo 'Rename redone' 127 'Zulu.v2' 128 2
    Replay-Icon $undo 'Rename undone' 0 'Alpha' 128 2

    # A personal folder hides a differently cased public file. Rebuild in
    # both directions even with incremental updates enabled.
    Edit-Icon 'middle-0001' 2
    Send-Key $address 13
    $null=Read-Refresh 1
    Await-View Rust $dir 127
    Wait-Selection $grid 126
    Assert-Icon 126 'middle-0001'
    if([Nav]::RowName($grid,1) -cne 'Middle-0002'){throw 'Public alias remained visible'}
    Replay-Icon $undo 'Rename undone' 0 'Alpha' 128 1
    if([Nav]::RowName($grid,2) -cne 'Middle-0001'){throw 'Public alias failed to return'}
    foreach($i in 1..127){
        if([IO.File]::ReadAllText((Join-Path $shared ('Middle-{0:D4}' -f $i))) -cne "public-$i"){
            throw 'Public payload changed'
        }
    }
    Write-Host 'GRID PASS personal F2, public refusal, focus, anchor, undo, redo, shadow and reveal'
}finally{Close-Host $app}
foreach($metric in 'GridReady','GridView'){
    foreach($side in 'Reload','Icon'){
        $a=@($Rows|Where-Object {$_.operation -eq $metric -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 20){throw "Incomplete $metric $side"}
        Write-Host "GRID $metric $side n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    }
}
