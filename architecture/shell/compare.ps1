$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Probe {
 [DllImport("catalog.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
 public static extern int catalog(string path, ulong n, [Out] char[] output, ulong capacity);
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern IntPtr FindWindowEx(IntPtr parent,IntPtr after,string cls,string title);
 [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
'@
$env:PATH="$PSScriptRoot;$env:PATH"
$root=Join-Path $env:TEMP ('ShellLab-'+[guid]::NewGuid())
$null=New-Item -ItemType Directory $root
$sh=New-Object -ComObject Shell.Application
$rows=@()
function Record($kind,$trial,$ms,$status="ok",$first=$null,$second=$null,$position=$null){
 $script:rows+=[pscustomobject]@{
    method=$kind;trial=$trial;ms=$ms;status=$status
    first_ms=$first;second_ms=$second;position=$position
 }
}
function Fixture($name){
 $dir=Join-Path $root $name
 $null=New-Item -ItemType Directory $dir
 foreach($i in 1..128){[IO.File]::WriteAllText((Join-Path $dir ('item{0:D3}.txt' -f $i)),'')}
 return $dir
}
function Measure-Api($dir,$kind,$trial,$position){
 $buf=New-Object char[] 32768
 $first=$null
 $status='failed'
 $clock=[Diagnostics.Stopwatch]::StartNew()
 try {
    if($kind -eq 'WindowsShellCOM'){
        $folder=$sh.NameSpace($dir)
        $first=$clock.Elapsed.TotalMilliseconds
        $names=@(foreach($item in $folder.Items()){[IO.Path]::GetFileName($item.Path)})
    }else{
        $n=[Probe]::catalog($dir,[uint64]$dir.Length,$buf,[uint64]$buf.Length)
        $first=$clock.Elapsed.TotalMilliseconds
        if($n -le 0 -or $n -gt $buf.Length -or $buf[$n-1] -ne [char]10){throw 'Invalid Rust catalog buffer'}
        if($kind -eq 'RustCatalogBuffer'){
            # Copy the populated UTF-16 slice directly, excluding its final LF.
            $names=[string]::new($buf,0,($n-1)).Split([char]10)
        }else{
            $names=(-join $buf[0..($n-1)]).TrimEnd().Split([char]10)
        }
    }
    $clock.Stop()
    if(($names.Count -ne 128) -or (($names|Sort-Object) -join ',') -cne $expected){
        $status='parity-failed'
        throw "Parity failed $kind"
    }
    $status='ok'
 }finally{
    $clock.Stop()
    $total=$clock.Elapsed.TotalMilliseconds
    $second=if($null -ne $first){$total-$first}else{$null}
    Record $kind $trial $total $status $first $second $position
 }
}
function Measure-Ui($dir,$kind,$trial){
 $p=$null
 $window=$null
 $clock=[Diagnostics.Stopwatch]::StartNew()
 try{
 if($kind -eq 'ExplorerControl'){
 $p=Start-Process -FilePath "$PSScriptRoot\explorer-view.exe" -ArgumentList ('"'+$dir+'"') -PassThru
 }elseif($kind -like 'Rust*'){
 $p=Start-Process -FilePath "$PSScriptRoot\desktop.exe" -ArgumentList ('"'+$dir+'"') -PassThru
 }else{
 Start-Process -FilePath "$env:WINDIR\explorer.exe" -ArgumentList ('/separate,"'+$dir+'"')
 }
 do{
 if($p){
 $p.Refresh()
 if($p.HasExited){throw "$kind exited early with $($p.ExitCode)"}
 $h=$p.MainWindowHandle
 if($h -ne [intptr]::Zero -and $p.MainWindowTitle -eq "Explorer control | $dir" -and [Probe]::IsWindowVisible($h)){break}
 if($h -ne [intptr]::Zero -and $p.MainWindowTitle -eq "Lacksan | $dir" -and [Probe]::IsWindowVisible($h)){
 $lb=[Probe]::GetDlgItem($h,15)
 if($lb -ne [intptr]::Zero -and [Probe]::SendMessage($lb,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 128){break}
 }
 }else{
 foreach($w in $sh.Windows()){
 try{if($w.Document.Folder.Self.Path -eq $dir){$window=$w;break}}catch{}
 }
 if($window -and [Probe]::IsWindowVisible([intptr]$window.HWND) -and $window.Document.Folder.Items().Count -eq 128){break}
 }
 if($clock.Elapsed.TotalSeconds -gt 12){
  if($kind -eq 'ExplorerWindow'){
   # Only report availability signals from the disposable desktop.
   $cabinet=[Probe]::FindWindowEx([intptr]::Zero,[intptr]::Zero,'CabinetWClass',$null)
   $visible=($cabinet -ne [intptr]::Zero -and [Probe]::IsWindowVisible($cabinet))
   Write-Host "Standalone Explorer diagnostic: cabinet_present=$($cabinet -ne [intptr]::Zero) first_visible=$visible matched_fixture=$($null -ne $window)"
  }
  throw "Timed out $kind"
 }
 Start-Sleep -Milliseconds 10
 }while($true)
 $clock.Stop()
 Record $kind $trial $clock.Elapsed.TotalMilliseconds
 }catch{
 $status=if($_.Exception.Message -like 'Timed out *'){'timeout'}else{'failed'}
 Record $kind $trial $null $status
 throw
 }finally{
 if($p -and !$p.HasExited){$null=$p.CloseMainWindow();if(!$p.WaitForExit(2000)){$p.Kill()}}
 if($window){$window.Quit()}
 }
}
try{
 $expected=(1..128|ForEach-Object {'item{0:D3}.txt' -f $_}) -join ','
 $dir=Fixture 'catalog'
 # Warm up once, then run every ordering seven times. The two Rust methods
 # call the same DLL. Only conversion to a PowerShell array differs.
 $methods=@('WindowsShellCOM','RustCatalog','RustCatalogBuffer')
 foreach($trial in 0..42){
    $order=@($methods)
    if($trial%2){[array]::Reverse($order)}
    foreach($position in 0..2){
        Measure-Api $dir $order[($position+$trial)%3] $trial $position
    }
 }
 foreach($trial in 0..10){
 $pair=@('RustWindow','ExplorerControl')
 if($trial%2){[array]::Reverse($pair)}
 foreach($kind in $pair){Measure-Ui (Fixture "$kind-$trial") $kind $trial}
 }
 foreach($trial in 0..6){
 $pair=@('RustStandalone','ExplorerWindow')
 if($trial%2){[array]::Reverse($pair)}
 foreach($kind in $pair){
 try{Measure-Ui (Fixture "$kind-$trial") $kind $trial}
 catch{if($kind -like "Rust*"){throw};Write-Host "Explorer UI needs evidence: $($_.Exception.Message)";break}
 }
 if(@($rows|Where-Object { $_.method -eq 'ExplorerWindow' -and $_.status -eq 'ok' }).Count -le $trial){break}
 }
}finally{
 $rows|Export-Csv "$PSScriptRoot/comparison.csv" -NoTypeInformation
 # Retain failed rows and warm-up. Report only complete, distinct rounds.
 $paired=foreach($methods in @('WindowsShellCOM,RustCatalog,RustCatalogBuffer','ExplorerControl,RustWindow','ExplorerWindow,RustStandalone')){
    $names=$methods.Split(',')
    $subset=@($rows|Where-Object { $_.trial -gt 0 -and $_.status -eq 'ok' -and $_.method -in $names })
    foreach($group in ($subset|Group-Object trial)){
        if($group.Count -eq $names.Count -and @($group.Group.method | Sort-Object -Unique).Count -eq $names.Count){$group.Group}
    }
 }
 foreach($g in ($paired|Group-Object method)){
    $metrics=@('ms')
    if($null -ne $g.Group[0].first_ms){$metrics+=@('first_ms','second_ms')}
    foreach($metric in $metrics){
        $a=@($g.Group|ForEach-Object {$_.$metric}|Sort-Object)
        $m=($a[[math]::Floor(($a.Count-1)/2)]+$a[[math]::Floor($a.Count/2)])/2
        $p95=$a[[int][math]::Ceiling(0.95*$a.Count)-1]
        if($metric -eq 'ms'){
            Write-Host "RESULT $($g.Name) n=$($a.Count) median_ms=$m p95_ms=$p95"
        }else{
            Write-Host "API_STAGE $($g.Name) $metric median_ms=$m p95_ms=$p95"
        }
    }
    if($metrics.Count -gt 1){
        $slow=$g.Group | Sort-Object ms -Descending | Select-Object -First 1
        Write-Host "API_STAGE $($g.Name) max_ms=$($slow.ms) trial=$($slow.trial) first_ms=$($slow.first_ms) second_ms=$($slow.second_ms)"
    }
 }
 Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
