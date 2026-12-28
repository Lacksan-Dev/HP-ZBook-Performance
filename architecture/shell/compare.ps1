$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Probe {
 [DllImport("catalog.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
 public static extern int catalog(string path, ulong n, [Out] char[] output, ulong capacity);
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
function Record($kind,$trial,$ms,$status="ok"){
 $script:rows+=[pscustomobject]@{method=$kind;trial=$trial;ms=$ms;status=$status}
}
function Fixture($name){
 $dir=Join-Path $root $name
 $null=New-Item -ItemType Directory $dir
 foreach($i in 1..128){[IO.File]::WriteAllText((Join-Path $dir ('item{0:D3}.txt' -f $i)),'')}
 return $dir
}
function Measure-Api($dir,$kind,$trial){
 $buf=New-Object char[] 32768
 $clock=[Diagnostics.Stopwatch]::StartNew()
 if($kind -eq 'RustCatalog'){
 $n=[Probe]::catalog($dir,[uint64]$dir.Length,$buf,[uint64]$buf.Length)
 if($n -lt 0){throw "Rust read failed $n"}
 $names=(-join $buf[0..($n-1)]).TrimEnd().Split([char]10)
 }else{
 $folder=$sh.NameSpace($dir)
 $names=@(foreach($item in $folder.Items()){[IO.Path]::GetFileName($item.Path)})
 }
 $clock.Stop()
 if(($names.Count -ne 128) -or (($names|Sort-Object) -join ',') -ne $expected){throw "Parity failed $kind"}
 Record $kind $trial $clock.Elapsed.TotalMilliseconds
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
 $lb=[Probe]::FindWindowEx($h,[intptr]::Zero,'ListBox',$null)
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
 foreach($trial in 0..10){
 $pair=@('WindowsShellCOM','RustCatalog')
 if($trial%2){[array]::Reverse($pair)}
 foreach($kind in $pair){Measure-Api $dir $kind $trial}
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
 # Retain all raw observations but report only completed pairs, excluding warm-up.
 $paired=foreach($methods in @('WindowsShellCOM,RustCatalog','ExplorerControl,RustWindow','ExplorerWindow,RustStandalone')){
 $names=$methods.Split(',')
 $subset=@($rows|Where-Object { $_.trial -gt 0 -and $_.status -eq 'ok' -and $_.method -in $names })
 foreach($group in ($subset|Group-Object trial)){
 if($group.Count -eq 2 -and $group.Group[0].method -ne $group.Group[1].method){$group.Group}
 }
 }
 foreach($g in ($paired|Group-Object method)){
 $a=@($g.Group.ms|Sort-Object)
 $m=($a[[math]::Floor(($a.Count-1)/2)]+$a[[math]::Floor($a.Count/2)])/2
 Write-Host "RESULT $($g.Name) n=$($a.Count) median_ms=$m p95_ms=$($a[[int][math]::Ceiling(0.95*$a.Count)-1])"
 }
 Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
