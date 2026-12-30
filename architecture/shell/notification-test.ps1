# Called by navigation.ps1 with its native UI helpers and disposable fixture.
param($Root,$Rows)
$ErrorActionPreference='Stop'
function Wait-AlertState($name,[scriptblock]$condition) {
    $deadline=[Diagnostics.Stopwatch]::StartNew()
    do {
        if($app.HasExited){throw "NOTIFY exited during $name"}
        if(& $condition){return}
        [Threading.Thread]::Sleep(2)
    }while($deadline.ElapsedMilliseconds -lt 8000)
    throw "NOTIFY timeout during $name"
}
function Read-Label($handle){
    $buf=[Text.StringBuilder]::new(512)
    $null=[Nav]::ReadText($handle,13,[intptr]512,$buf)
    $buf.ToString()
}
function Read-List($handle,$message){
    [Nav]::List($handle,$message,[intptr]::Zero,[intptr]::Zero).ToInt32()
}
$fixture=Join-Path $Root 'AlertFixture'
$app=Start-Process "$PSScriptRoot\desktop.exe" -ArgumentList ('"'+$fixture+'"') -PassThru
try {
    Wait-AlertState 'unavailable folder' { $app.Refresh(); $app.MainWindowTitle -eq "Lacksan | $fixture (unavailable)" }
    $frame=$app.MainWindowHandle
    $summary=[Nav]::GetDlgItem($frame,36)
    Wait-AlertState 'folder unavailable status' {[Nav]::RowName($summary,0) -ceq 'Folder unavailable'}
    $toggle=[Nav]::GetDlgItem($frame,25)
    $heading=[Nav]::GetDlgItem($frame,26)
    $inbox=[Nav]::GetDlgItem($frame,27)
    $clear=[Nav]::GetDlgItem($frame,29)
    $list=[Nav]::GetDlgItem($frame,15)
    $address=[Nav]::GetDlgItem($frame,12)
    if((Read-Label $toggle) -ne 'Alerts (1)' -or [Nav]::IsWindowVisible($inbox)){throw 'Initial alert badge'}
    # BM_CLICK uses the native button command path.
    $null=[Nav]::List($toggle,0xf5,[intptr]::Zero,[intptr]::Zero)
    Wait-AlertState 'open via button' {
        [Nav]::IsWindowVisible($inbox) -and (Read-List $inbox 0x18b) -eq 1 -and (Read-Label $toggle) -eq 'Alerts (0)'
    }
    if([Nav]::RowName($inbox,1) -cne 'Folder unavailable. Use Back or Desktop.'){throw 'Alert accessible name'}
    $null=[IO.Directory]::CreateDirectory($fixture)
    [IO.File]::WriteAllText((Join-Path $fixture 'sample.txt'),'')
    Wait-AlertState 'live recovery with retained selection' {
        [Nav]::Ready($frame,$list,"Lacksan | $fixture",1) -and
        (Read-List $inbox 0x18b) -eq 2 -and (Read-List $inbox 0x188) -eq 1
    }
    Wait-AlertState 'recovered item count' {[Nav]::RowName($summary,0) -ceq '1 item'}
    if([Nav]::RowName($inbox,1) -cne 'Folder available again.'){throw 'Newest alert missing'}
    Send-Key $inbox 38
    Wait-AlertState 'arrow selection' {(Read-List $inbox 0x188) -eq 0}
    Send-Key $inbox 46
    Wait-AlertState 'dismiss' {(Read-List $inbox 0x18b) -eq 1}
    if([Nav]::RowName($inbox,1) -cne 'Folder unavailable. Use Back or Desktop.'){throw 'Wrong alert dismissed'}
    Send-Key $inbox 27
    Wait-AlertState 'escape' {![Nav]::IsWindowVisible($inbox)}
    [Nav]::SelectFile($list,[intptr]::Zero)
    $draft=Join-Path $fixture 'absent'
    foreach($attempt in 1,2){
        $null=[Nav]::SendMessage($address,12,[intptr]::Zero,$draft)
        Send-Key $address 13
        Wait-AlertState 'invalid destination' {
            [Nav]::Ready($frame,$list,"Lacksan | $fixture (destination unavailable)",1)
        }
        Wait-AlertState 'failed destination status' {[Nav]::RowName($summary,0) -ceq 'Destination unavailable'}
        if($attempt -eq 1){
            Send-Key $address 27
            Wait-AlertState 'reset draft' {[Nav]::Ready($frame,$list,"Lacksan | $fixture",1)}
        }
    }
    Write-Host 'STATUS PASS folder unavailable, recovered count and failed destination via MSAA'
    if((Read-Label $toggle) -ne 'Alerts (1)'){throw 'Retry badge mismatch'}
    foreach($round in 0..10){
        $status='failed'
        $watch=[Diagnostics.Stopwatch]::StartNew()
        try {
            Send-Key $list 0x78
            Wait-AlertState "drawer $round" {
                [Nav]::IsWindowVisible($inbox) -and (Read-List $inbox 0x18b) -eq 2 -and
                (Read-Label $heading) -eq 'Notifications (2)' -and (Read-Label $toggle) -eq 'Alerts (0)'
            }
            $watch.Stop()
            if([Nav]::RowName($inbox,1) -cne 'Destination unavailable. Check the address and try again. (x2)'){throw 'Retry history mismatch'}
            if((Read-Label $address) -ne $draft -or (Read-List $list 0x190) -ne 1 -or (Read-List $list 0x187) -ne 1){throw 'Folder state changed'}
            Send-Key $inbox 27
            Wait-AlertState 'drawer closed' {![Nav]::IsWindowVisible($inbox)}
            $status='ok'
        } finally {
            $Rows.Add([pscustomobject]@{operation='OpenAlerts';variant='Rust';trial=$round;ms=$watch.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    Send-Key $toggle 13
    Wait-AlertState 'reopen' {[Nav]::IsWindowVisible($inbox)}
    $null=[Nav]::List($clear,0xf5,[intptr]::Zero,[intptr]::Zero)
    Wait-AlertState 'clear' {
        (Read-List $inbox 0x18b) -eq 0 -and (Read-Label $heading) -eq 'No notifications' -and ![Nav]::IsWindowEnabled($clear)
    }
    # The native checkbox owns only the preview badge. Verify both input paths
    # using the same real failed address submissions as the history test.
    $quiet=[Nav]::GetDlgItem($frame,31)
    if(![Nav]::IsWindowVisible($quiet) -or (Read-List $quiet 0xf0) -ne 0 -or
        [Nav]::RowName($quiet,0) -cne 'Do Not Disturb'){throw 'QUIET default control state'}
    $null=[Nav]::List($quiet,0xf5,[intptr]::Zero,[intptr]::Zero)
    Wait-AlertState 'quiet via native button' {
        (Read-List $quiet 0xf0) -eq 1 -and (Read-Label $toggle) -eq 'Quiet (F9)'
    }
    Send-Key $quiet 27
    Wait-AlertState 'close while quiet' {![Nav]::IsWindowVisible($inbox)}
    foreach($attempt in 1,2,3){
        Send-Key $address 27
        Wait-AlertState 'reset before retry' {[Nav]::Ready($frame,$list,"Lacksan | $fixture",1)}
        $null=[Nav]::SendMessage($address,12,[intptr]::Zero,$draft)
        Send-Key $address 13
        Wait-AlertState 'inline error remains available' {
            [Nav]::Ready($frame,$list,"Lacksan | $fixture (destination unavailable)",1)
        }
        if($attempt -eq 3){
            if((Read-Label $toggle) -ne 'Alerts (1)'){throw 'QUIET badge failed to resume'}
            break
        }
        if((Read-Label $toggle) -ne 'Quiet (F9)' -or [Nav]::IsWindowVisible($inbox)){
            throw 'QUIET interrupted the folder view'
        }
        if($attempt -eq 2){
            Send-Key $list 0x78
            Wait-AlertState 'quiet history' {
                [Nav]::IsWindowVisible($inbox) -and (Read-List $inbox 0x18b) -eq 1
            }
            if([Nav]::RowName($inbox,1) -cne 'Destination unavailable. Check the address and try again. (x2)'){
                throw 'QUIET lost repeated messages'
            }
            Send-Key $clear 13
            Wait-AlertState 'clear preserves quiet' {
                (Read-List $inbox 0x18b) -eq 0 -and (Read-List $quiet 0xf0) -eq 1 -and
                    (Read-Label $toggle) -eq 'Quiet (F9)'
            }
            Send-Key $inbox 9
            Send-Key $quiet 13
            Wait-AlertState 'resume via Enter' {
                (Read-List $quiet 0xf0) -eq 0 -and (Read-Label $toggle) -eq 'Alerts (0)'
            }
            Send-Key $quiet 27
            Wait-AlertState 'close after resume' {![Nav]::IsWindowVisible($inbox)}
        }
    }
    Write-Host 'QUIET PASS native checkbox, accessible label, silent retries, retained history, clear and resumed badge'
    $a=@($Rows | Where-Object {$_.operation -eq 'OpenAlerts' -and $_.trial -gt 0 -and $_.status -eq 'ok'} | ForEach-Object {$_.ms} | Sort-Object)
    if($a.Count -ne 10){throw 'Missing alert timings'}
    Write-Host "NOTIFY PASS recovery, accessible names, selection, dismissal, draft, repeated failures, clear. n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
} finally {
    Close-Host $app
}
