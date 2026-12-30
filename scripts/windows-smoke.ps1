param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DesktopTest {
  [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,IntPtr title);
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
  [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern bool SetWindowText(IntPtr hwnd,string text);
  [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr hwnd,int msg,IntPtr wp,string text);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,int msg,IntPtr wp,IntPtr lp);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr hwnd,int x,int y,int w,int h,bool repaint);
  [StructLayout(LayoutKind.Sequential)] public struct Rect {public int L,T,R,B;}
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd,out Rect r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd,out Rect r);
  [DllImport("user32.dll")] public static extern int MapWindowPoints(IntPtr f,IntPtr t,ref Rect r,int count);
  public static void Verify(IntPtr hwnd,int id) {
    Rect c,b;
    if(!GetClientRect(hwnd,out c)||!GetWindowRect(GetDlgItem(hwnd,id),out b))throw new Exception("Missing control "+id);
    MapWindowPoints(IntPtr.Zero,hwnd,ref b,2);
    if(b.L<0||b.T<0||b.R>c.R||b.B>c.B||b.R<=b.L||b.B<=b.T)throw new Exception("Clipped control "+id);
  }
}
'@
function Wait-WindowClass($cls) {
    for ($i=0; $i -lt 100; $i++) {
        $h = [DesktopTest]::FindWindow($cls,0)
        if ($h -ne 0) {return $h}
        Start-Sleep -Milliseconds 100
    }
    throw "Window did not open $cls"
}
$old = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path $env:RUNNER_TEMP ([guid]::NewGuid().ToString())
$proc = Start-Process -FilePath $Exe -PassThru
try {
    $window = Wait-WindowClass 'SupraLANSyncMainWnd'
    Start-Sleep -Milliseconds 800
    foreach ($size in @(@(754,508),@(900,690),@(1280,720))) {
        [void][DesktopTest]::MoveWindow($window,0,0,$size[0],$size[1],$true)
        foreach($id in @(1000,1100,1101,1102,1110,1111,1112,1120) + (1010..1018)) {
            [DesktopTest]::Verify($window,$id)
        }
        Write-Host "Layout passed $size"
        if ($size[0] -eq 900 -and $env:GITHUB_ACTIONS -eq 'true') {
            # Capture the clean, isolated dashboard before creating a group. Never capture codes.
            Add-Type -AssemblyName System.Drawing
            $bitmap = [System.Drawing.Bitmap]::new(900,690)
            $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
            $dc = $graphics.GetHdc()
            try { $ok = [DesktopTest]::PrintWindow($window,$dc,2) }
            finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
            if ($ok) { $bitmap.Save((Join-Path $pwd 'dashboard.png'),[System.Drawing.Imaging.ImageFormat]::Png) }
            $bitmap.Dispose()
        }
    }
    [void][DesktopTest]::PostMessage([DesktopTest]::GetDlgItem($window,1010),0xf5,0,0)
    $form = Wait-WindowClass 'SupraLANSyncFormWnd'
    Start-Sleep -Milliseconds 250
    foreach($id in 1,2,100) {[DesktopTest]::Verify($form,$id)}
    $name = '  Nhóm Hưng Yên 1291  '
    if (![DesktopTest]::SendMessage([DesktopTest]::GetDlgItem($form,100),12,0,$name).ToInt64()) {throw 'Text entry failed'}
    [void][DesktopTest]::PostMessage([DesktopTest]::GetDlgItem($form,1),0xf5,0,0)
    $file = Join-Path $env:LOCALAPPDATA 'SupraLANSync/config.json'
    for ($i=0; $i -lt 100; $i++) {
        if ((Test-Path $file) -and (Get-Content $file -Raw | ConvertFrom-Json).group.name -ceq $name.Trim()) {
            Write-Host 'PASS Win32 group creation and config persistence'
            return
        }
        Start-Sleep -Milliseconds 150
    }
    throw 'Group name not persisted'
} finally {
    if (!$proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
    $env:LOCALAPPDATA = $old
}
